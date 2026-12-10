/// Deterministic (zero-config) skill generation heuristics.
pub mod deterministic;
/// LLM-enhanced skill generation and provider trait.
pub mod llm;
/// LLM provider implementations; moved to [`crate::llm::providers`], re-exported here.
pub use crate::llm::providers;
/// Template generation for `init` command.
pub mod template;
mod util;

pub use llm::LlmProvider;
pub use template::SkillTemplate;

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use crate::diagnostics::ValidationTarget;
use crate::errors::{AigentError, Result};
use crate::fs_util::is_regular_dir;
use crate::models::SkillProperties;
use crate::validator::{validate, validate_content, validate_metadata_with_target};

use deterministic::{generate_body, generate_description};
use llm::{llm_derive_name, llm_generate_body, llm_generate_description};

/// The name used when none can be derived from the purpose.
const FALLBACK_NAME: &str = "my-skill";

/// One file to create under the output folder.
struct PlannedFile {
    /// Path relative to the output folder, with `/` between the parts.
    rel: String,
    /// Text of the file.
    content: String,
    /// Whether the file is created executable (Unix only).
    executable: bool,
}

/// What a call has created so far, so that a failed call can take it back.
#[derive(Default)]
struct Created {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Created {
    /// Remove the files and the (then empty) folders this call created; best effort.
    fn remove(&self) {
        for file in self.files.iter().rev() {
            let _ = std::fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            // `remove_dir` leaves a folder that holds anything else.
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Build an error with the given message.
fn build_error(message: String) -> AigentError {
    AigentError::Build { message }
}

/// Create a new file with the given content, failing if anything is at `path`.
///
/// Uses `create_new(true)`, which neither replaces a file nor follows a symlink.
/// A file that cannot be written in full is removed again.
/// Returns a descriptive error including the file path on failure.
fn write_exclusive(path: &Path, content: &[u8], executable: bool) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o777);
    }
    #[cfg(not(unix))]
    let _ = executable;
    let mut file = options.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            AigentError::AlreadyExists {
                path: path.to_path_buf(),
            }
        } else {
            build_error(format!("cannot create {}: {e}", path.display()))
        }
    })?;
    if let Err(e) = file.write_all(content) {
        // The file is this call's (it was created just now): do not leave a part of it.
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(build_error(format!("cannot write {}: {e}", path.display())));
    }
    Ok(())
}

/// The parts of a relative path that stays inside its folder, or `None`.
///
/// Absolute paths, `..`, `.` and empty paths are refused.
fn relative_parts(rel: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// Whether anything is at `path`, also a dangling symlink.
fn something_at(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(build_error(format!("cannot check {}: {e}", path.display()))),
    }
}

/// Check that every planned file can be created without touching what is there.
///
/// Nothing may be at the place of a file, and every existing folder on the way to it
/// (below `dir`) must be a real folder, not a symlink. Writes nothing.
fn check_targets(dir: &Path, files: &[PlannedFile]) -> Result<()> {
    if dir.exists() && !dir.is_dir() {
        return Err(build_error(format!("{} is not a directory", dir.display())));
    }
    let mut seen = HashSet::new();
    for file in files {
        let parts = relative_parts(&file.rel).ok_or_else(|| {
            build_error(format!(
                "file path must be relative without '..': {}",
                file.rel
            ))
        })?;
        if !seen.insert(parts.join("/").to_lowercase()) {
            return Err(build_error(format!(
                "more than one file for the path {}",
                file.rel
            )));
        }
        let mut path = dir.to_path_buf();
        for part in &parts[..parts.len() - 1] {
            path.push(part);
            if !something_at(&path)? {
                break;
            }
            if !is_regular_dir(&path) {
                return Err(build_error(format!(
                    "cannot create {}: {} is not a regular directory",
                    dir.join(&file.rel).display(),
                    path.display()
                )));
            }
        }
        let full = parts.iter().fold(dir.to_path_buf(), |p, part| p.join(part));
        if something_at(&full)? {
            return Err(AigentError::AlreadyExists { path: full });
        }
        // A skill has one `SKILL.md`, whatever its case.
        if file.rel == "SKILL.md" {
            let lower = dir.join("skill.md");
            if something_at(&lower)? {
                return Err(AigentError::AlreadyExists { path: lower });
            }
        }
    }
    Ok(())
}

/// Create `path` and its missing parents, recording each folder that is created.
fn create_dirs(path: &Path, created: &mut Created) -> Result<()> {
    let mut missing = Vec::new();
    let mut current = path;
    while !current.as_os_str().is_empty() && !current.exists() {
        missing.push(current);
        match current.parent() {
            Some(parent) => current = parent,
            None => break,
        }
    }
    for dir in missing.into_iter().rev() {
        match std::fs::create_dir(dir) {
            Ok(()) => created.dirs.push(dir.to_path_buf()),
            // Someone else created it in the meantime: use it, but it is not ours.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {}
            Err(e) => return Err(build_error(format!("cannot create {}: {e}", dir.display()))),
        }
    }
    Ok(())
}

/// Create the planned files, recording what is created.
fn create_files(dir: &Path, files: &[PlannedFile], created: &mut Created) -> Result<()> {
    create_dirs(dir, created)?;
    for file in files {
        let parts = relative_parts(&file.rel).ok_or_else(|| {
            build_error(format!(
                "file path must be relative without '..': {}",
                file.rel
            ))
        })?;
        let mut path = dir.to_path_buf();
        for part in &parts[..parts.len() - 1] {
            path.push(part);
            create_dirs(&path, created)?;
            // Checked again here: the folder may have been replaced since the check.
            if !is_regular_dir(&path) {
                return Err(build_error(format!(
                    "cannot create {}: {} is not a regular directory",
                    dir.join(&file.rel).display(),
                    path.display()
                )));
            }
        }
        path.push(&parts[parts.len() - 1]);
        write_exclusive(&path, file.content.as_bytes(), file.executable)?;
        created.files.push(path);
    }
    Ok(())
}

/// Create all planned files under `dir`, or none of them.
///
/// All targets are checked before the first write, every file is created exclusively,
/// and on failure only what this call created is removed again.
fn write_files(dir: &Path, files: &[PlannedFile]) -> Result<()> {
    check_targets(dir, files)?;
    let mut created = Created::default();
    let result = create_files(dir, files, &mut created);
    if result.is_err() {
        created.remove();
    }
    result
}

/// The `.gitkeep` files for `examples/` and `scripts/`.
///
/// A folder that exists already, or that gets a planned file, is left alone.
fn scaffold_files(dir: &Path, files: &[PlannedFile]) -> Result<Vec<PlannedFile>> {
    let mut scaffold = Vec::new();
    for subdir in ["examples", "scripts"] {
        let prefix = format!("{subdir}/");
        let planned = files
            .iter()
            .any(|f| f.rel == subdir || f.rel.starts_with(&prefix));
        if !planned && !something_at(&dir.join(subdir))? {
            scaffold.push(PlannedFile {
                rel: format!("{subdir}/.gitkeep"),
                content: String::new(),
                executable: false,
            });
        }
    }
    Ok(scaffold)
}

/// The files of a template, `SKILL.md` first and the rest in a fixed order.
fn template_plan(tmpl: SkillTemplate, name: &str) -> Vec<PlannedFile> {
    let mut files: Vec<PlannedFile> = template::template_files(tmpl, name)
        .into_iter()
        .map(|(rel, content)| PlannedFile {
            executable: Path::new(&rel)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("sh")),
            rel,
            content,
        })
        .collect();
    files.sort_by(|a, b| (a.rel != "SKILL.md", &a.rel).cmp(&(b.rel != "SKILL.md", &b.rel)));
    files
}

/// User input for skill generation.
#[derive(Debug, Clone, Default)]
pub struct SkillSpec {
    /// Natural language description of what the skill should do.
    pub purpose: String,
    /// Explicit skill name override. If `None`, the name of the `output_dir` folder is
    /// used when there is one, and otherwise a name derived from `purpose`.
    pub name: Option<String>,
    /// Allowed tools (e.g., `"Bash, Read"`).
    pub tools: Option<String>,
    /// Compatibility string (e.g., `"Claude 3.5 and above"`).
    pub compatibility: Option<String>,
    /// License identifier (e.g., `"MIT"`).
    pub license: Option<String>,
    /// Additional files to write alongside SKILL.md, keyed by relative path.
    ///
    /// A key must stay inside the output folder, and nothing may exist at its place:
    /// existing files are never replaced.
    pub extra_files: Option<HashMap<String, String>>,
    /// Output directory override. If `None`, derived from the skill name.
    pub output_dir: Option<PathBuf>,
    /// Force deterministic mode (no LLM) regardless of environment.
    pub no_llm: bool,
    /// Skip scaffolding of `examples/` and `scripts/` directories.
    pub minimal: bool,
    /// Template variant: its supporting files (for example `scripts/run.sh` of
    /// `CodeSkill`) are written next to the generated `SKILL.md`, unless `extra_files`
    /// has a file for the same path. The text of `SKILL.md` comes from `purpose`.
    pub template: SkillTemplate,
}

/// Result of skill generation.
#[derive(Debug)]
pub struct BuildResult {
    /// Parsed properties from the generated SKILL.md frontmatter.
    pub properties: SkillProperties,
    /// All files written, keyed by relative path (includes `SKILL.md`).
    pub files: HashMap<String, String>,
    /// Directory where the skill was created.
    pub output_dir: PathBuf,
    /// Warnings collected during generation (e.g., LLM fallback notices).
    ///
    /// These replace the previous `eprintln!` calls, giving library consumers
    /// structured access to non-fatal issues that occurred during the build.
    pub warnings: Vec<String>,
}

/// Clarity assessment result.
#[derive(Debug)]
pub struct ClarityAssessment {
    /// Whether the purpose description is clear enough for generation.
    pub clear: bool,
    /// Follow-up questions to ask if not clear (empty when `clear` is true).
    pub questions: Vec<String>,
}

/// The name a spec fixes before anything is derived: `name`, or the output folder's.
fn preset_name(spec: &SkillSpec) -> Option<String> {
    spec.name.clone().or_else(|| {
        spec.output_dir
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .map(str::to_string)
    })
}

/// The validator's errors for a name and a description, joined; `None` when there are none.
fn metadata_errors(name: &str, description: &str, dir: Option<&Path>) -> Option<String> {
    let metadata = HashMap::from([
        ("name".to_string(), serde_yaml_ng::Value::from(name)),
        (
            "description".to_string(),
            serde_yaml_ng::Value::from(description),
        ),
    ]);
    let errors: Vec<String> =
        validate_metadata_with_target(&metadata, dir, ValidationTarget::Permissive)
            .iter()
            .filter(|d| d.is_error())
            .map(ToString::to_string)
            .collect();
    (!errors.is_empty()).then(|| errors.join("; "))
}

/// A description that passes validation, used to check a name alone.
const PLACEHOLDER_DESCRIPTION: &str = "placeholder";

/// The deterministic name, with a warning when the purpose gives none.
fn deterministic_name(purpose: &str, warnings: &mut Vec<String>) -> String {
    deterministic::derive_name_checked(purpose).unwrap_or_else(|| {
        warnings.push(format!(
            "no name could be derived from the purpose, so the skill is called \
             '{FALLBACK_NAME}'; choose one with `--name` (`SkillSpec::name`)"
        ));
        FALLBACK_NAME.to_string()
    })
}

/// Build a complete skill from a specification.
///
/// Generates a SKILL.md with valid frontmatter and markdown body, validates it,
/// and then creates the output directory and writes the files. The output
/// directory is `spec.output_dir` (if provided) or a folder named after the skill.
/// Without `spec.name`, the skill is named after the `spec.output_dir` folder.
///
/// Nothing is written unless the whole skill can be: the targets are checked before
/// any model call and again before the first write, existing files are never
/// replaced, and a call that fails removes only what it created itself.
///
/// A model answer that the validator rejects is replaced by the deterministic
/// text, with an entry in [`BuildResult::warnings`].
///
/// # Errors
///
/// `AigentError::AlreadyExists` if a file to write is there already (`SKILL.md`,
/// an extra file, a template file); `AigentError::Build` if the generated skill
/// fails validation, a file path leaves the output folder, or a write fails.
pub fn build_skill(spec: &SkillSpec) -> Result<BuildResult> {
    let provider = crate::llm::resolve_provider(spec.no_llm);
    build_with_provider(spec, provider.as_deref())
}

/// [`build_skill`] with the given provider (`None`: deterministic).
fn build_with_provider(
    spec: &SkillSpec,
    provider: Option<&dyn LlmProvider>,
) -> Result<BuildResult> {
    let mut warnings = Vec::new();

    // 1. The name: given, the output folder's, or derived (LLM, else deterministic).
    let name = if let Some(preset) = preset_name(spec) {
        preset
    } else if let Some(prov) = provider {
        match llm_derive_name(prov, &spec.purpose) {
            Ok(n) => match metadata_errors(&n, PLACEHOLDER_DESCRIPTION, None) {
                None => n,
                Some(errors) => {
                    warnings.push(format!(
                        "LLM name '{n}' did not pass validation ({errors}), using deterministic"
                    ));
                    deterministic_name(&spec.purpose, &mut warnings)
                }
            },
            Err(e) => {
                warnings.push(format!(
                    "LLM name derivation failed ({e}), using deterministic"
                ));
                deterministic_name(&spec.purpose, &mut warnings)
            }
        }
    } else {
        deterministic_name(&spec.purpose, &mut warnings)
    };

    // 2. Determine output directory.
    let output_dir = spec
        .output_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(&name));

    // 3. Plan the files, and stop before any (further) model call and any write when
    //    the name or a target rules the skill out.
    if let Some(errors) = metadata_errors(&name, PLACEHOLDER_DESCRIPTION, Some(&output_dir)) {
        return Err(build_error(format!(
            "skill name failed validation:\n{errors}"
        )));
    }
    let mut planned = vec![PlannedFile {
        rel: "SKILL.md".to_string(),
        content: String::new(),
        executable: false,
    }];
    if let Some(ref extra) = spec.extra_files {
        let mut keys: Vec<&String> = extra.keys().collect();
        keys.sort();
        for rel in keys {
            if relative_parts(rel).is_none() {
                return Err(build_error(format!(
                    "extra file path must be relative without '..': {rel}"
                )));
            }
            planned.push(PlannedFile {
                rel: rel.clone(),
                content: extra[rel].clone(),
                executable: false,
            });
        }
    }
    for file in template_plan(spec.template, &name) {
        if !planned.iter().any(|p| p.rel == file.rel) {
            planned.push(file);
        }
    }
    // The scaffolding's placeholders come last; they are not part of the result.
    let listed = planned.len();
    if !spec.minimal {
        let scaffold = scaffold_files(&output_dir, &planned)?;
        planned.extend(scaffold);
    }
    check_targets(&output_dir, &planned)?;

    // 4. Generate description (LLM with fallback).
    let description = if let Some(prov) = provider {
        match llm_generate_description(prov, &spec.purpose, &name) {
            Ok(d) => match metadata_errors(&name, &d, None) {
                None => d,
                Some(errors) => {
                    warnings.push(format!(
                        "LLM description did not pass validation ({errors}), using deterministic"
                    ));
                    generate_description(&spec.purpose, &name)
                }
            },
            Err(e) => {
                warnings.push(format!(
                    "LLM description generation failed ({e}), using deterministic"
                ));
                generate_description(&spec.purpose, &name)
            }
        }
    } else {
        generate_description(&spec.purpose, &name)
    };

    // 5. Construct SkillProperties directly.
    let properties = SkillProperties {
        name: name.clone(),
        description,
        license: spec.license.clone(),
        compatibility: spec.compatibility.clone(),
        allowed_tools: spec.tools.clone(),
        metadata: None,
    };

    // 6. Generate body (LLM with fallback).
    let body = if let Some(prov) = provider {
        match llm_generate_body(
            prov,
            &spec.purpose,
            &properties.name,
            &properties.description,
        ) {
            Ok(b) => b,
            Err(e) => {
                warnings.push(format!(
                    "LLM body generation failed ({e}), using deterministic"
                ));
                generate_body(&spec.purpose, &properties.name, &properties.description)
            }
        }
    } else {
        generate_body(&spec.purpose, &properties.name, &properties.description)
    };

    // 7. Serialize SkillProperties to YAML frontmatter and assemble SKILL.md.
    let yaml = serde_yaml_ng::to_string(&properties)
        .map_err(|e| build_error(format!("failed to serialize frontmatter: {e}")))?;
    let content = format!("---\n{yaml}---\n{body}");

    // 8. Validate the text before anything is written. The size limit is the one
    //    that reading a skill applies: a larger file could not be loaded again.
    if content.len() as u64 > crate::parser::MAX_FILE_SIZE {
        return Err(build_error(format!(
            "generated skill failed validation:\nSKILL.md would exceed the 1 MiB size limit ({} bytes)",
            content.len()
        )));
    }
    let errors: Vec<String> = validate_content(&content, &output_dir, ValidationTarget::Standard)
        .iter()
        .filter(|d| d.is_error())
        .map(ToString::to_string)
        .collect();
    if !errors.is_empty() {
        return Err(build_error(format!(
            "generated skill failed validation:\n{}",
            errors.join("\n")
        )));
    }

    // 9. Write all files, or none.
    planned[0].content = content;
    write_files(&output_dir, &planned)?;

    // 10. Return BuildResult.
    let files = planned
        .into_iter()
        .take(listed)
        .map(|f| (f.rel, f.content))
        .collect();
    Ok(BuildResult {
        properties,
        files,
        output_dir,
        warnings,
    })
}

/// Derive a kebab-case skill name from a natural language description.
///
/// Uses deterministic heuristics: lowercase, remove filler words, apply
/// gerund form, kebab-case, sanitize, and truncate to 64 characters.
#[must_use]
pub fn derive_name(purpose: &str) -> String {
    deterministic::derive_name(purpose)
}

/// Evaluate if a purpose description is clear enough for autonomous generation.
///
/// Uses deterministic heuristics based on word count, question marks, and
/// purpose structure.
#[must_use]
pub fn assess_clarity(purpose: &str) -> ClarityAssessment {
    deterministic::assess_clarity(purpose)
}

/// Initialize a skill directory with a template SKILL.md.
///
/// Creates the directory if it doesn't exist. The `tmpl` parameter selects the
/// template variant; use `SkillTemplate::Minimal` for the default.
///
/// When `minimal` is false (default), also creates `examples/` and `scripts/`
/// subdirectories with `.gitkeep` files, unless they exist or the template populates
/// them.
///
/// Existing files are never replaced: all targets are checked before the first
/// write, every file is created exclusively (a symlink in the way is not followed),
/// and a call that fails removes only what it created itself.
///
/// The name in the template is the folder's name in kebab case. It can differ from
/// the folder name or be refused by the specification; run [`validate`] on the result.
///
/// # Errors
///
/// `AigentError::AlreadyExists` if a `SKILL.md` (or `skill.md`) or another file of
/// the template is there already; `AigentError::Build` if a file cannot be created.
pub fn init_skill(dir: &Path, tmpl: SkillTemplate, minimal: bool) -> Result<PathBuf> {
    // Derive directory name for the template.
    // Filter out "." and ".." which produce empty kebab-case names.
    let dir_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        .map(|name| name.to_string())
        .or_else(|| {
            // Fall back to the current working directory's basename.
            std::env::current_dir().ok().and_then(|cwd| {
                cwd.file_name()
                    .and_then(|n| n.to_str())
                    .filter(|name| !name.is_empty() && *name != "." && *name != "..")
                    .map(|name| name.to_string())
            })
        })
        .unwrap_or_else(|| FALLBACK_NAME.to_string());

    let mut files = template_plan(tmpl, &dir_name);
    if !minimal {
        let scaffold = scaffold_files(dir, &files)?;
        files.extend(scaffold);
    }
    write_files(dir, &files)?;

    Ok(dir.join("SKILL.md"))
}

/// Run an interactive build session, prompting for confirmation at each step.
///
/// Uses the provided `reader` for input (stdin in production, `Cursor` in
/// tests). Writes progress to stderr. Returns the same `BuildResult` as
/// [`build_skill`] on success.
///
/// **Note**: Interactive mode always uses deterministic (template-based)
/// generation regardless of the `no_llm` setting on the spec. This ensures
/// the user sees exactly what will be written before confirming. Every other
/// setting of the spec is passed on to [`build_skill`] unchanged.
///
/// The flow is:
/// 1. Assess clarity — if unclear, print questions and return error
/// 2. Derive name — print and confirm
/// 3. Generate description — print and confirm
/// 4. Generate body preview — print first 20 lines
/// 5. Confirm write
/// 6. Build, validate, and report
pub fn interactive_build(
    spec: &SkillSpec,
    reader: &mut dyn std::io::BufRead,
) -> Result<BuildResult> {
    // 1. Assess clarity.
    let assessment = assess_clarity(&spec.purpose);
    if !assessment.clear {
        eprintln!("Purpose needs clarification:");
        for q in &assessment.questions {
            eprintln!("  - {q}");
        }
        return Err(AigentError::Build {
            message: "purpose is not clear enough for generation".to_string(),
        });
    }

    // 2. Derive name.
    let name = preset_name(spec).unwrap_or_else(|| derive_name(&spec.purpose));
    eprintln!("Name: {name}");
    if !confirm("Continue?", reader)? {
        return Err(AigentError::Build {
            message: "cancelled by user".to_string(),
        });
    }

    // 3. Generate description.
    let description = deterministic::generate_description(&spec.purpose, &name);
    eprintln!("Description: {description}");
    if !confirm("Continue?", reader)? {
        return Err(AigentError::Build {
            message: "cancelled by user".to_string(),
        });
    }

    // 4. Preview body.
    let body = generate_body(&spec.purpose, &name, &description);
    eprintln!("Body preview:");
    for line in body.lines().take(20) {
        eprintln!("  {line}");
    }
    let total_lines = body.lines().count();
    if total_lines > 20 {
        eprintln!("  ... ({} more lines)", total_lines - 20);
    }

    // 5. Confirm write.
    if !confirm("Write skill?", reader)? {
        return Err(AigentError::Build {
            message: "cancelled by user".to_string(),
        });
    }

    // 6. Build (reuse standard build with forced deterministic mode); all other
    //    settings of the spec are kept.
    let build_spec = SkillSpec {
        name: Some(name),
        no_llm: true,
        ..spec.clone()
    };
    let result = build_skill(&build_spec)?;

    // 7. Report.
    let diags = validate(&result.output_dir);
    let error_count = diags.iter().filter(|d| d.is_error()).count();
    let warning_count = diags.iter().filter(|d| d.is_warning()).count();
    if error_count == 0 && warning_count == 0 {
        eprintln!("Validation: passed");
    } else {
        eprintln!("Validation: {error_count} error(s), {warning_count} warning(s)");
        for d in &diags {
            eprintln!("  {d}");
        }
    }

    Ok(result)
}

/// Read a yes/no confirmation from `reader`. Returns `true` for "y" or "yes".
fn confirm(prompt: &str, reader: &mut dyn std::io::BufRead) -> Result<bool> {
    eprint!("{prompt} [y/N] ");
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| AigentError::Build {
            message: format!("failed to read input: {e}"),
        })?;
    let answer = line.trim().to_lowercase();
    Ok(answer == "y" || answer == "yes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // ── init_skill tests (24-29) ──────────────────────────────────────

    #[test]
    fn init_creates_skill_md_in_empty_dir() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        let _ = init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        assert!(dir.join("SKILL.md").exists());
    }

    #[test]
    fn init_returns_path_to_created_file() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        let path = init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        assert_eq!(path, dir.join("SKILL.md"));
    }

    #[test]
    fn init_created_file_has_valid_frontmatter() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        // The file should be parseable.
        let result = crate::read_properties(&dir);
        assert!(
            result.is_ok(),
            "init output should be parseable: {result:?}"
        );
    }

    #[test]
    fn init_name_derived_from_directory() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("cool-tool");
        init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        let props = crate::read_properties(&dir).unwrap();
        assert_eq!(props.name, "cool-tool");
    }

    #[test]
    fn init_fails_if_skill_md_exists() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        let result = init_skill(&dir, SkillTemplate::Minimal, false);
        assert!(result.is_err(), "should fail if SKILL.md already exists");
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("already exists"),
            "error should mention 'already exists': {err}"
        );
    }

    #[test]
    fn init_creates_directory_if_missing() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("nonexistent-dir");
        assert!(!dir.exists());
        init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        assert!(dir.exists());
        assert!(dir.join("SKILL.md").exists());
    }

    #[test]
    #[cfg(unix)]
    fn init_code_skill_script_is_executable() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempdir().unwrap();
        let dir = parent.path().join("code-skill");
        init_skill(&dir, SkillTemplate::CodeSkill, false).unwrap();
        let script = dir.join("scripts/run.sh");
        assert!(script.exists(), "scripts/run.sh should exist");
        let perms = std::fs::metadata(&script).unwrap().permissions();
        assert!(
            perms.mode() & 0o111 != 0,
            "scripts/run.sh should be executable, mode: {:o}",
            perms.mode()
        );
    }

    // ── scaffolding tests ──────────────────────────────────────────────

    #[test]
    fn init_creates_scaffolding_dirs_by_default() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("scaffold-skill");
        init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        assert!(dir.join("examples").is_dir(), "examples/ should be created");
        assert!(
            dir.join("examples/.gitkeep").exists(),
            "examples/.gitkeep should exist"
        );
        assert!(dir.join("scripts").is_dir(), "scripts/ should be created");
        assert!(
            dir.join("scripts/.gitkeep").exists(),
            "scripts/.gitkeep should exist"
        );
    }

    #[test]
    fn init_minimal_skips_scaffolding() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("minimal-skill");
        init_skill(&dir, SkillTemplate::Minimal, true).unwrap();
        assert!(!dir.join("examples").exists(), "examples/ should not exist");
        assert!(!dir.join("scripts").exists(), "scripts/ should not exist");
    }

    #[test]
    fn init_does_not_overwrite_template_dirs() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("code-skill-scaffold");
        // CodeSkill template creates scripts/run.sh
        init_skill(&dir, SkillTemplate::CodeSkill, false).unwrap();
        // scripts/ should exist (from template), but no .gitkeep since dir already populated
        assert!(dir.join("scripts").is_dir());
        assert!(dir.join("scripts/run.sh").exists());
        // examples/ should be scaffolded since template didn't create it
        assert!(dir.join("examples").is_dir());
        assert!(dir.join("examples/.gitkeep").exists());
    }

    #[test]
    fn build_creates_scaffolding_dirs_by_default() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("build-scaffold");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("build-scaffold".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        build_skill(&spec).unwrap();
        assert!(dir.join("examples").is_dir());
        assert!(dir.join("scripts").is_dir());
    }

    #[test]
    fn build_minimal_skips_scaffolding() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("build-minimal");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("build-minimal".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            minimal: true,
            ..Default::default()
        };
        build_skill(&spec).unwrap();
        assert!(!dir.join("examples").exists());
        assert!(!dir.join("scripts").exists());
    }

    // ── build_skill tests (30-38) ─────────────────────────────────────

    #[test]
    fn build_deterministic_creates_valid_skill_md() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("processing-pdf-files");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert!(dir.join("SKILL.md").exists());
        assert_eq!(result.properties.name, "processing-pdf-files");
    }

    #[test]
    fn build_output_passes_validate() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("processing-pdf-files");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        build_skill(&spec).unwrap();
        let diags = crate::validate(&dir);
        let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
        assert!(
            errors.is_empty(),
            "validate should report no errors: {errors:?}"
        );
    }

    #[test]
    fn build_uses_name_override() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-custom-name");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("my-custom-name".to_string()),
            output_dir: Some(dir),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert_eq!(result.properties.name, "my-custom-name");
    }

    #[test]
    fn build_derives_name_from_purpose() {
        let parent = tempdir().unwrap();
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(parent.path().join("processing-pdf-files")),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert!(
            result.properties.name.starts_with("processing"),
            "name should be derived from purpose: {}",
            result.properties.name
        );
    }

    #[test]
    fn build_fails_if_skill_md_exists() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("existing-skill");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("existing-skill".to_string()),
            output_dir: Some(dir),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec);
        assert!(result.is_err(), "should fail if SKILL.md already exists");
    }

    #[test]
    fn build_creates_output_dir_if_missing() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("new-skill-dir");
        assert!(!dir.exists());
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("new-skill-dir".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        build_skill(&spec).unwrap();
        assert!(dir.exists());
    }

    #[test]
    fn build_result_contains_skill_md_key() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("processing-pdf-files");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(dir),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert!(
            result.files.contains_key("SKILL.md"),
            "files should contain 'SKILL.md' key"
        );
    }

    #[test]
    fn build_extra_files_written() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("extras-skill");
        let mut extra = HashMap::new();
        extra.insert(
            "examples/example.txt".to_string(),
            "example content".to_string(),
        );
        let spec = SkillSpec {
            purpose: "Process files".to_string(),
            name: Some("extras-skill".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            extra_files: Some(extra),
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert!(dir.join("examples/example.txt").exists());
        assert!(result.files.contains_key("examples/example.txt"));
    }

    #[test]
    fn build_spec_with_all_optional_fields() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("full-skill");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("full-skill".to_string()),
            tools: Some("Bash, Read".to_string()),
            compatibility: Some("Claude 3.5 and above".to_string()),
            license: Some("MIT".to_string()),
            output_dir: Some(dir),
            no_llm: true,
            minimal: false,
            extra_files: None,
            template: SkillTemplate::Minimal,
        };
        let result = build_skill(&spec).unwrap();
        assert_eq!(result.properties.name, "full-skill");
        assert_eq!(result.properties.license.as_deref(), Some("MIT"));
        assert_eq!(
            result.properties.compatibility.as_deref(),
            Some("Claude 3.5 and above")
        );
        assert_eq!(
            result.properties.allowed_tools.as_deref(),
            Some("Bash, Read")
        );
    }

    // ── interactive_build tests ──────────────────────────────────────

    #[test]
    fn interactive_build_with_yes_answers() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("processing-pdf-files");
        let spec = SkillSpec {
            purpose: "Process PDF files and extract text content".to_string(),
            name: Some("processing-pdf-files".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        // Simulate "y" for all three prompts (name, description, write).
        let mut input = std::io::Cursor::new(b"y\ny\ny\n".to_vec());
        let result = interactive_build(&spec, &mut input).unwrap();
        assert!(dir.join("SKILL.md").exists());
        assert!(!result.properties.name.is_empty());
    }

    #[test]
    fn interactive_build_cancel_at_name() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("interactive-cancel");
        let spec = SkillSpec {
            purpose: "Process PDF files and extract text content".to_string(),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        // Simulate "n" at the name confirmation.
        let mut input = std::io::Cursor::new(b"n\n".to_vec());
        let result = interactive_build(&spec, &mut input);
        assert!(result.is_err());
        assert!(!dir.exists(), "no files should be created on cancel");
    }

    #[test]
    fn interactive_build_unclear_purpose() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("unclear");
        let spec = SkillSpec {
            purpose: "do stuff".to_string(),
            output_dir: Some(dir),
            no_llm: true,
            ..Default::default()
        };
        let mut input = std::io::Cursor::new(b"".to_vec());
        let result = interactive_build(&spec, &mut input);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("not clear enough"));
    }

    #[test]
    fn non_interactive_build_unchanged() {
        // Verify that the standard build path is unaffected.
        let parent = tempdir().unwrap();
        let dir = parent.path().join("processing-pdf-files");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert!(dir.join("SKILL.md").exists());
        assert_eq!(result.properties.name, "processing-pdf-files");
    }

    // ── TOCTOU race fix tests ──────────────────────────────────────

    #[test]
    fn build_existing_skill_md_error_contains_path() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("toctou-build");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("toctou-build".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            matches!(err, AigentError::AlreadyExists { .. }),
            "expected AlreadyExists variant, got: {err}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains(&dir.join("SKILL.md").display().to_string()),
            "error should contain the file path: {msg}"
        );
    }

    #[test]
    fn init_existing_skill_md_error_contains_path() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("toctou-init");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
        let result = init_skill(&dir, SkillTemplate::Minimal, false);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            matches!(err, AigentError::AlreadyExists { .. }),
            "expected AlreadyExists variant, got: {err}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains(&dir.join("SKILL.md").display().to_string()),
            "error should contain the file path: {msg}"
        );
    }

    #[test]
    fn build_does_not_overwrite_existing_skill_md() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("no-overwrite-build");
        std::fs::create_dir_all(&dir).unwrap();
        let original = "---\nname: original\n---\nOriginal content\n";
        std::fs::write(dir.join("SKILL.md"), original).unwrap();
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("no-overwrite-build".to_string()),
            output_dir: Some(dir.clone()),
            no_llm: true,
            ..Default::default()
        };
        let _ = build_skill(&spec);
        let content = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert_eq!(
            content, original,
            "existing SKILL.md must not be overwritten"
        );
    }

    #[test]
    fn init_does_not_overwrite_existing_skill_md() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("no-overwrite-init");
        std::fs::create_dir_all(&dir).unwrap();
        let original = "---\nname: original\n---\nOriginal content\n";
        std::fs::write(dir.join("SKILL.md"), original).unwrap();
        let _ = init_skill(&dir, SkillTemplate::Minimal, false);
        let content = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert_eq!(
            content, original,
            "existing SKILL.md must not be overwritten"
        );
    }

    #[test]
    fn build_result_has_empty_warnings_on_deterministic() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("processing-pdf-files");
        let spec = SkillSpec {
            purpose: "Process PDF files".to_string(),
            name: Some("processing-pdf-files".to_string()),
            output_dir: Some(dir),
            no_llm: true,
            ..Default::default()
        };
        let result = build_skill(&spec).unwrap();
        assert!(
            result.warnings.is_empty(),
            "deterministic build should produce no warnings: {:?}",
            result.warnings
        );
    }

    // ── nothing is overwritten, nothing is left behind ────────────────

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A provider that answers by the kind of question, and counts the calls.
    struct ScriptedProvider {
        name: &'static str,
        description: &'static str,
        body: &'static str,
        calls: AtomicUsize,
    }

    impl ScriptedProvider {
        fn new(name: &'static str, description: &'static str, body: &'static str) -> Self {
            Self {
                name,
                description,
                body,
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl LlmProvider for ScriptedProvider {
        fn generate(&self, system: &str, _user: &str) -> Result<String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let answer = if system.contains("naming assistant") {
                self.name
            } else if system.contains("technical writer") {
                self.description
            } else {
                self.body
            };
            Ok(answer.to_string())
        }
    }

    /// Names of the entries directly in `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn spec_in(dir: &Path) -> SkillSpec {
        SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(dir.to_path_buf()),
            no_llm: true,
            ..Default::default()
        }
    }

    #[test]
    fn build_never_replaces_or_deletes_an_existing_extra_file() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "mine").unwrap();
        let spec = SkillSpec {
            extra_files: Some(HashMap::from([(
                "notes.md".to_string(),
                "theirs".to_string(),
            )])),
            ..spec_in(&dir)
        };
        let err = build_skill(&spec).unwrap_err();
        assert!(matches!(err, AigentError::AlreadyExists { .. }), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.md")).unwrap(),
            "mine"
        );
        assert_eq!(entries(&dir), ["notes.md"]);
    }

    #[test]
    fn build_checks_extra_file_paths_before_writing() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        for key in ["../x.md", "a/../../x.md", "./x.md", ""] {
            let spec = SkillSpec {
                extra_files: Some(HashMap::from([(key.to_string(), "x".to_string())])),
                ..spec_in(&dir)
            };
            let err = build_skill(&spec).unwrap_err().to_string();
            assert!(err.contains("extra file path"), "{key:?}: {err}");
            assert!(!dir.exists(), "{key:?}: nothing may be created");
        }
        assert!(!parent.path().join("x.md").exists());
        let absolute = parent.path().join("abs.md");
        let spec = SkillSpec {
            extra_files: Some(HashMap::from([(
                absolute.to_string_lossy().into_owned(),
                "x".to_string(),
            )])),
            ..spec_in(&dir)
        };
        assert!(build_skill(&spec).is_err());
        assert!(!absolute.exists());
        // The folder is still free for a correct call.
        let spec = SkillSpec {
            extra_files: Some(HashMap::from([("x.md".to_string(), "x".to_string())])),
            ..spec_in(&dir)
        };
        build_skill(&spec).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("x.md")).unwrap(), "x");
    }

    #[test]
    fn build_refuses_an_extra_file_named_skill_md() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        let spec = SkillSpec {
            extra_files: Some(HashMap::from([("SKILL.md".to_string(), "x".to_string())])),
            ..spec_in(&dir)
        };
        assert!(build_skill(&spec).is_err());
        assert!(!dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn build_does_not_write_through_a_symlinked_folder() {
        let parent = tempdir().unwrap();
        let outside = parent.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let dir = parent.path().join("pdf-tool");
        std::fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("ref")).unwrap();
        let spec = SkillSpec {
            extra_files: Some(HashMap::from([("ref/x.md".to_string(), "x".to_string())])),
            ..spec_in(&dir)
        };
        let err = build_skill(&spec).unwrap_err().to_string();
        assert!(err.contains("not a regular directory"), "{err}");
        assert!(!outside.join("x.md").exists());
        assert_eq!(entries(&dir), ["ref"]);
    }

    #[test]
    fn a_failed_write_removes_only_what_the_call_created() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("keep.txt"), "mine").unwrap();
        // `a` is created as a file, so `a/b.md` cannot be: the write fails half way.
        let spec = SkillSpec {
            extra_files: Some(HashMap::from([
                ("a".to_string(), "x".to_string()),
                ("a/b.md".to_string(), "y".to_string()),
            ])),
            ..spec_in(&dir)
        };
        assert!(build_skill(&spec).is_err());
        assert_eq!(entries(&dir), ["keep.txt"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("keep.txt")).unwrap(),
            "mine"
        );

        // A folder that the call created itself goes too.
        let fresh = parent.path().join("nested").join("pdf-tool");
        let spec = SkillSpec {
            output_dir: Some(fresh),
            ..spec
        };
        assert!(build_skill(&spec).is_err());
        assert!(!parent.path().join("nested").exists());
    }

    #[test]
    fn build_that_fails_validation_writes_nothing() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("some-folder");
        let spec = SkillSpec {
            name: Some("Bad_Name".to_string()),
            extra_files: Some(HashMap::from([("x.md".to_string(), "x".to_string())])),
            ..spec_in(&dir)
        };
        let err = build_skill(&spec).unwrap_err().to_string();
        assert!(err.contains("failed validation"), "{err}");
        assert!(!dir.exists());
    }

    #[test]
    fn build_refuses_a_skill_md_over_the_size_limit() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        let spec = SkillSpec {
            purpose: "Process PDF files ".repeat(70_000),
            ..spec_in(&dir)
        };
        let err = build_skill(&spec).unwrap_err().to_string();
        assert!(err.contains("size limit"), "{}", &err[..err.len().min(200)]);
        assert!(!dir.exists());
    }

    #[test]
    fn build_names_the_skill_after_the_output_folder() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf");
        let result = build_skill(&spec_in(&dir)).unwrap();
        assert_eq!(result.properties.name, "pdf");
        assert!(validate(&dir).iter().all(|d| !d.is_error()));
    }

    #[test]
    fn build_honours_the_template() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        let spec = SkillSpec {
            template: SkillTemplate::CodeSkill,
            ..spec_in(&dir)
        };
        let result = build_skill(&spec).unwrap();
        assert!(result.files.contains_key("scripts/run.sh"));
        let script = std::fs::read_to_string(dir.join("scripts/run.sh")).unwrap();
        assert!(script.contains("pdf-tool"));
        // The folder is the template's: no placeholder is added to it.
        assert!(!dir.join("scripts/.gitkeep").exists());
        assert!(dir.join("examples/.gitkeep").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("scripts/run.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_ne!(mode & 0o111, 0);
        }
    }

    #[test]
    fn build_prefers_an_extra_file_over_the_template_file() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        let spec = SkillSpec {
            template: SkillTemplate::ReferenceGuide,
            extra_files: Some(HashMap::from([(
                "REFERENCE.md".to_string(),
                "mine".to_string(),
            )])),
            ..spec_in(&dir)
        };
        build_skill(&spec).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("REFERENCE.md")).unwrap(),
            "mine"
        );
        assert!(dir.join("EXAMPLES.md").exists());
    }

    #[test]
    fn interactive_build_keeps_every_setting() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        let spec = SkillSpec {
            purpose: "Process PDF files and extract text from documents".to_string(),
            output_dir: Some(dir.clone()),
            minimal: true,
            license: Some("MIT".to_string()),
            tools: Some("Bash, Read".to_string()),
            compatibility: Some("Claude 3.5 and above".to_string()),
            extra_files: Some(HashMap::from([("x.md".to_string(), "x".to_string())])),
            ..Default::default()
        };
        let mut input = std::io::Cursor::new("y\ny\ny\n");
        let result = interactive_build(&spec, &mut input).unwrap();
        assert_eq!(result.properties.name, "pdf-tool");
        assert_eq!(result.properties.license.as_deref(), Some("MIT"));
        assert_eq!(
            result.properties.allowed_tools.as_deref(),
            Some("Bash, Read")
        );
        assert_eq!(
            result.properties.compatibility.as_deref(),
            Some("Claude 3.5 and above")
        );
        assert!(dir.join("x.md").exists());
        assert!(!dir.join("examples").exists());
        assert!(!dir.join("scripts").exists());
    }

    #[test]
    fn no_model_call_when_the_target_is_taken() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("taken");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "mine").unwrap();
        let provider = ScriptedProvider::new("pdf-tool", "Processes PDF files.", "# Body");
        // With the name known up front, no call is made at all.
        for name in [None, Some("taken".to_string())] {
            let spec = SkillSpec {
                name,
                ..spec_in(&dir)
            };
            let err = build_with_provider(&spec, Some(&provider)).unwrap_err();
            assert!(matches!(err, AigentError::AlreadyExists { .. }), "{err}");
        }
        assert_eq!(provider.calls(), 0);
        assert_eq!(
            std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn no_model_call_when_the_name_is_ruled_out() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("Bad_Name");
        let provider = ScriptedProvider::new("pdf-tool", "Processes PDF files.", "# Body");
        let err = build_with_provider(&spec_in(&dir), Some(&provider)).unwrap_err();
        assert!(err.to_string().contains("failed validation"), "{err}");
        assert_eq!(provider.calls(), 0);
        assert!(!dir.exists());
    }

    #[test]
    fn answers_that_break_the_specification_fall_back() {
        let parent = tempdir().unwrap();
        let provider = ScriptedProvider::new(
            "claude-pdf-tool",
            "Processes <b>PDF</b> files.",
            "# Body from the model",
        );
        // The name is the folder's, so the description and the body are asked for.
        // (The fallback for a name is covered by the CLI tests: it needs a run
        // without an output folder.)
        let dir = parent.path().join("pdf-tool");
        let with_dir = SkillSpec {
            purpose: "Process PDF files".to_string(),
            output_dir: Some(dir.clone()),
            minimal: true,
            ..Default::default()
        };
        let result = build_with_provider(&with_dir, Some(&provider)).unwrap();
        assert_eq!(provider.calls(), 2, "the name comes from the folder");
        assert!(!result.properties.description.contains('<'));
        assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
        assert!(result.warnings[0].contains("LLM description did not pass validation"));
        let content = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(content.ends_with("# Body from the model"));
    }

    #[test]
    fn a_good_model_answer_is_used_as_is() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("pdf-tool");
        let provider = ScriptedProvider::new("pdf-tool", "Processes PDF files.", "# Body");
        let result = build_with_provider(&spec_in(&dir), Some(&provider)).unwrap();
        assert_eq!(result.properties.description, "Processes PDF files.");
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    }

    // ── init_skill: all or nothing ────────────────────────────────────

    #[test]
    fn init_refuses_when_a_lowercase_skill_md_exists() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("skill.md"), "mine").unwrap();
        let err = init_skill(&dir, SkillTemplate::ReferenceGuide, false).unwrap_err();
        assert!(matches!(err, AigentError::AlreadyExists { .. }), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.join("skill.md")).unwrap(),
            "mine"
        );
        assert_eq!(entries(&dir).len(), 1);
    }

    #[test]
    fn init_keeps_an_existing_template_file_and_creates_nothing() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        std::fs::create_dir_all(dir.join("reference")).unwrap();
        std::fs::write(dir.join("reference/domain.md"), "mine").unwrap();
        let err = init_skill(&dir, SkillTemplate::DomainSpecific, false).unwrap_err();
        assert!(matches!(err, AigentError::AlreadyExists { .. }), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.join("reference/domain.md")).unwrap(),
            "mine"
        );
        assert_eq!(entries(&dir), ["reference"]);
    }

    #[test]
    fn init_leaves_existing_scaffolding_folders_alone() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        std::fs::create_dir_all(dir.join("examples")).unwrap();
        std::fs::write(dir.join("examples/one.md"), "mine").unwrap();
        init_skill(&dir, SkillTemplate::Minimal, false).unwrap();
        assert_eq!(entries(&dir.join("examples")), ["one.md"]);
        assert!(dir.join("scripts/.gitkeep").exists());
    }
}
