//! Skill-to-plugin assembly: packages skill directories into a Claude Code plugin.
//!
//! Takes one or more skill directories and generates a complete plugin directory
//! structure with a `.claude-plugin/plugin.json` manifest, `skills/` subdirectory containing
//! the skill files.
//!
//! Nothing is written before every requested skill has been read and its name checked. The
//! skills are then copied into a staging folder inside the output, validated there when asked
//! for, and only then moved into place, so a failed build leaves the output as it was.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_yaml_ng::Value;
use unicode_normalization::UnicodeNormalization;

use crate::diagnostics::ValidationTarget;
use crate::errors::{AigentError, Result};
use crate::fs_util::{is_regular_dir, is_regular_file, is_symlink};
use crate::parser::{find_skill_md, read_properties};
use crate::plugin::layout::MANIFEST_DIR;
use crate::probe::one_line;

/// Maximum recursion depth for directory operations.
pub(crate) const MAX_RECURSION_DEPTH: usize = 10;

/// Something the build did not do, or did differently, that the user should know about.
#[derive(Debug)]
pub struct AssembleWarning {
    /// The path the warning is about: a skill directory, an entry that was not copied, or a
    /// file or folder in the output.
    pub dir: PathBuf,
    /// A human-readable warning message.
    pub message: String,
}

/// Options for plugin assembly.
#[derive(Debug)]
pub struct AssembleOptions {
    /// Output directory for the assembled plugin.
    pub output_dir: PathBuf,
    /// Plugin name for a new manifest (default: the name of the first skill). Not applied to
    /// a manifest that already exists.
    pub name: Option<String>,
    /// Run validation on assembled skills.
    pub validate: bool,
}

/// Result of a successful plugin assembly.
#[derive(Debug)]
pub struct AssembleResult {
    /// Path to the assembled plugin directory.
    pub plugin_dir: PathBuf,
    /// Number of skills included.
    pub skills_count: usize,
    /// Non-fatal warnings encountered during assembly.
    pub warnings: Vec<AssembleWarning>,
}

/// A skill that was read and whose name is safe to use as a folder name.
#[derive(Debug)]
struct Skill {
    name: String,
    /// The directory as the caller gave it.
    dir: PathBuf,
    skill_md: PathBuf,
}

/// Assemble skills into a plugin directory.
///
/// Creates the output directory structure:
/// ```text
/// <output_dir>/
/// ├── .claude-plugin/
/// │   └── plugin.json
/// ├── skills/
/// │   ├── <skill-1>/
/// │   │   └── SKILL.md
/// │   └── <skill-2>/
/// │       └── SKILL.md
/// ```
///
/// Building into an existing plugin:
/// - an existing `.claude-plugin/plugin.json` is kept as it is, with a warning;
/// - each `skills/<name>/` that is built replaces the folder of that name as a whole;
/// - other entries of `skills/` are left in place, with a warning for each.
///
/// Entries of a skill that are not copied (symbolic links, hidden entries at the top of the
/// skill, anything that is neither a file nor a directory) are reported as warnings, except
/// `.git`, `.gitignore`, `.DS_Store` and a `target` directory at the top of the skill, which
/// are left out without one. A name that is safe but invalid by the specification gives a
/// warning for each diagnostic.
/// The output directory itself is skipped when it lies inside a skill.
///
/// # Errors
///
/// Returns an error, before anything is written, if:
/// - no skill directory is given;
/// - a directory has no `SKILL.md`, or it cannot be read;
/// - a skill name is not safe as a folder name (empty, control characters, a path separator,
///   `:`, a leading or trailing dot or space, a Windows device name);
/// - two skills have the same name, compared without case;
/// - a skill would be built onto itself, or lies inside a folder the build would replace.
///
/// Returns an error, with the output's skills and manifest unchanged, if:
/// - a skill cannot be copied, for example because it is nested too deeply;
/// - `validate` is set and a skill has validation errors (the message carries them).
///
/// An I/O error while the built skills are moved into place can leave some of them replaced.
pub fn assemble_plugin(skill_dirs: &[&Path], opts: &AssembleOptions) -> Result<AssembleResult> {
    if skill_dirs.is_empty() {
        return Err(build_error("no skill directories provided"));
    }

    let (skills, mut warnings) = collect_skills(skill_dirs)?;
    let out = &opts.output_dir;
    let skills_dir = out.join("skills");
    refuse_overlap(&skills, &skills_dir)?;

    std::fs::create_dir_all(&skills_dir).map_err(|e| io_error("create", &skills_dir, &e))?;
    let staging = create_staging_dir(&skills_dir)?;

    let built = stage_and_install(&skills, opts, &skills_dir, &staging, &mut warnings);
    // The staging folder is ours: remove it whether the build worked or not.
    let _ = std::fs::remove_dir_all(&staging);
    built?;

    // The manifest: keep the user's, write one only where there is none.
    let manifest = out.join(MANIFEST_DIR).join("plugin.json");
    if manifest.symlink_metadata().is_ok() {
        let mut message =
            String::from("existing manifest kept as it is; delete it to have one generated");
        if opts.name.is_some() {
            message.push_str(" (--name was not applied)");
        }
        warnings.push(AssembleWarning {
            dir: manifest,
            message,
        });
    } else {
        let plugin_name = opts.name.as_deref().unwrap_or(&skills[0].name);
        let plugin_json = generate_plugin_json(plugin_name, skills.len())?;
        if let Some(parent) = manifest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_error("create", parent, &e))?;
        }
        std::fs::write(&manifest, plugin_json).map_err(|e| io_error("write", &manifest, &e))?;
    }

    warn_about_leftovers(&skills, &skills_dir, &mut warnings);

    Ok(AssembleResult {
        plugin_dir: out.clone(),
        skills_count: skills.len(),
        warnings,
    })
}

/// Creates a staging folder in `skills/` that belongs to this call alone.
///
/// The folder is created exclusively, so builds into the same output, from other threads or
/// other processes, never share one, and a folder left by an earlier run is not touched.
fn create_staging_dir(skills_dir: &Path) -> Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let staging = skills_dir.join(format!(
            ".aigent-build-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&staging) {
            Ok(()) => return Ok(staging),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io_error("create", &staging, &e)),
        }
    }
}

/// A build error with the given message.
fn build_error(message: impl Into<String>) -> AigentError {
    AigentError::Build {
        message: message.into(),
    }
}

/// A build error for a failed file operation, naming the path.
fn io_error(action: &str, path: &Path, error: &std::io::Error) -> AigentError {
    build_error(format!("cannot {action} {}: {error}", path.display()))
}

/// Reads every requested skill. Any that cannot be built is an error that names all of them:
/// a plugin with a skill missing must not look like a success.
fn collect_skills(skill_dirs: &[&Path]) -> Result<(Vec<Skill>, Vec<AssembleWarning>)> {
    let mut skills: Vec<Skill> = Vec::new();
    let mut warnings: Vec<AssembleWarning> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    // Folder names are compared without case, as on macOS and Windows.
    let mut seen: HashMap<String, PathBuf> = HashMap::new();

    for dir in skill_dirs {
        let skill = match read_skill(dir) {
            Ok(skill) => skill,
            Err(reason) => {
                problems.push(format!("{}: {reason}", dir.display()));
                continue;
            }
        };
        let key: String = skill.name.nfkc().collect::<String>().to_lowercase();
        if let Some(first) = seen.get(&key) {
            problems.push(format!(
                "{}: has the same name ('{}') as {}; they would share one folder",
                dir.display(),
                skill.name,
                first.display()
            ));
            continue;
        }
        seen.insert(key, dir.to_path_buf());
        // A name that is only invalid by the specification still builds; say what is wrong.
        warnings.extend(
            name_diagnostics(&skill.name)
                .into_iter()
                .map(|message| AssembleWarning {
                    dir: dir.to_path_buf(),
                    message: one_line(&message),
                }),
        );
        skills.push(skill);
    }

    if problems.is_empty() {
        return Ok((skills, warnings));
    }
    let lines: Vec<String> = problems
        .iter()
        .map(|p| format!("  {}", one_line(p)))
        .collect();
    Err(build_error(format!(
        "{} of {} skill(s) cannot be built, nothing was written:\n{}",
        problems.len(),
        skill_dirs.len(),
        lines.join("\n")
    )))
}

/// Reads one skill, or says why it cannot be built.
fn read_skill(dir: &Path) -> std::result::Result<Skill, String> {
    let Some(skill_md) = find_skill_md(dir) else {
        return Err("no SKILL.md found".into());
    };
    let props = read_properties(dir).map_err(|e| e.to_string())?;
    if let Some(reason) = unsafe_name_reason(&props.name) {
        return Err(format!(
            "skill name '{}' cannot be used as a folder name: {reason}",
            props.name
        ));
    }
    Ok(Skill {
        name: props.name,
        dir: dir.to_path_buf(),
        skill_md,
    })
}

/// Why a skill name cannot be used as a folder name; `None` when it can.
///
/// This is about safety only, on every platform the plugin may be built or installed on: the
/// name must stay one folder inside `skills/`. Whether the name follows the specification is
/// a matter for the validator (see [`name_diagnostics`]).
fn unsafe_name_reason(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("it is empty");
    }
    if name.chars().any(char::is_control) {
        return Some("it contains control characters");
    }
    if name.contains(['/', '\\']) {
        return Some("it contains a path separator");
    }
    if name.contains(':') {
        return Some("it contains ':'");
    }
    if name == "." || name == ".." {
        return Some("it is a relative path, not a name");
    }
    if name.starts_with(['.', ' ']) || name.ends_with(['.', ' ']) {
        return Some("it starts or ends with a dot or a space");
    }
    if is_windows_device_name(name) {
        return Some("it is reserved for a device on Windows");
    }
    None
}

/// What the validator has against the name by the specification (uppercase letters, a
/// reserved word, the length and so on). These do not stop a build without `validate`.
fn name_diagnostics(name: &str) -> Vec<String> {
    let mut metadata = HashMap::new();
    metadata.insert("name".to_string(), Value::String(name.to_string()));
    crate::validator::validate_metadata(&metadata, None)
        .into_iter()
        .filter(|d| d.is_error() && d.field == Some("name"))
        .map(|d| d.message)
        .collect()
}

/// `con`, `prn`, `aux`, `nul`, `com1` to `com9` and `lpt1` to `lpt9`, in any case, also with
/// an extension (`nul.txt` is the device too).
fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let lower = stem.to_ascii_lowercase();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    lower.len() == 4
        && (lower.starts_with("com") || lower.starts_with("lpt"))
        && lower.ends_with(|c: char| ('1'..='9').contains(&c))
}

/// Refuses a build that would replace a folder which is, or holds, one of its own sources.
///
/// Each built `skills/<name>/` replaces what is there, so a source at or below such a folder
/// would be overwritten with itself or deleted.
fn refuse_overlap(skills: &[Skill], skills_dir: &Path) -> Result<()> {
    // Only destinations that exist can overlap anything; symlinks are resolved.
    let destinations: HashMap<PathBuf, PathBuf> = skills
        .iter()
        .filter_map(|skill| {
            let dest = skills_dir.join(&skill.name);
            dest.canonicalize().ok().map(|real| (real, dest))
        })
        .collect();
    if destinations.is_empty() {
        return Ok(());
    }
    for skill in skills {
        let source = skill
            .dir
            .canonicalize()
            .map_err(|e| io_error("resolve", &skill.dir, &e))?;
        for ancestor in source.ancestors() {
            let Some(dest) = destinations.get(ancestor) else {
                continue;
            };
            let message = if ancestor == source {
                format!(
                    "{}: the destination {} is its own source; choose another output directory",
                    skill.dir.display(),
                    dest.display()
                )
            } else {
                format!(
                    "{}: lies inside {}, which this build would replace; \
                     choose another output directory",
                    skill.dir.display(),
                    dest.display()
                )
            };
            return Err(build_error(one_line(&message)));
        }
    }
    Ok(())
}

/// Copies the skills into the staging folder, validates them there if asked to, and moves
/// each into `skills/<name>/`, replacing what was there.
fn stage_and_install(
    skills: &[Skill],
    opts: &AssembleOptions,
    skills_dir: &Path,
    staging: &Path,
    warnings: &mut Vec<AssembleWarning>,
) -> Result<()> {
    // Folders that are the output, not a part of any skill.
    let mut skip: HashSet<PathBuf> = HashSet::new();
    for path in [opts.output_dir.as_path(), skills_dir, staging] {
        let real = path
            .canonicalize()
            .map_err(|e| io_error("resolve", path, &e))?;
        skip.insert(real);
    }
    if let Ok(root) = skills_dir.canonicalize() {
        skip.extend(skills.iter().map(|skill| root.join(&skill.name)));
    }
    let mut copier = Copier {
        skip,
        warnings: Vec::new(),
    };

    for skill in skills {
        let staged = staging.join(&skill.name);
        std::fs::create_dir(&staged).map_err(|e| io_error("create", &staged, &e))?;
        let staged_md = staged.join("SKILL.md");
        std::fs::copy(&skill.skill_md, &staged_md)
            .map_err(|e| io_error("copy", &skill.skill_md, &e))?;
        copier.copy_skill_files(&skill.dir, &staged)?;
    }

    if opts.validate {
        let mut failed = 0;
        let mut lines: Vec<String> = Vec::new();
        for skill in skills {
            let diags = crate::validate_with_target(
                &staging.join(&skill.name),
                ValidationTarget::ClaudeCode,
            );
            if diags.iter().any(|d| d.is_error()) {
                failed += 1;
                lines.push(format!("  {} ({}):", skill.name, skill.dir.display()));
                lines.extend(
                    diags
                        .iter()
                        .map(|d| format!("    {}", one_line(&d.to_string()))),
                );
            }
        }
        if failed > 0 {
            return Err(build_error(format!(
                "{failed} of {} skill(s) have validation errors, no skill was replaced:\n{}",
                skills.len(),
                lines.join("\n")
            )));
        }
    }

    for skill in skills {
        let dest = skills_dir.join(&skill.name);
        remove_existing(&dest).map_err(|e| io_error("replace", &dest, &e))?;
        std::fs::rename(staging.join(&skill.name), &dest)
            .map_err(|e| io_error("create", &dest, &e))?;
    }
    warnings.append(&mut copier.warnings);
    Ok(())
}

/// Removes a file, a symbolic link (not its target) or a directory tree; nothing is fine too.
fn remove_existing(path: &Path) -> std::io::Result<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_dir() => std::fs::remove_dir_all(path),
        // A link to a directory is removed as a directory on Windows.
        Ok(_) => std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path)),
    }
}

/// Warns about entries of `skills/` that this build did not produce, for example a skill
/// that was renamed since an earlier build. They are not deleted: they may be the user's.
fn warn_about_leftovers(skills: &[Skill], skills_dir: &Path, warnings: &mut Vec<AssembleWarning>) {
    let built: HashSet<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
    let Ok(entries) = std::fs::read_dir(skills_dir) else {
        return;
    };
    let mut leftovers: Vec<PathBuf> = entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_none_or(|name| !built.contains(name))
        })
        .map(|entry| entry.path())
        .collect();
    leftovers.sort();
    warnings.extend(leftovers.into_iter().map(|dir| AssembleWarning {
        dir,
        message: "not part of this build; left in place, and it ships with the plugin".into(),
    }));
}

/// Copies the files of skills and records every entry it leaves out.
struct Copier {
    /// Resolved paths of directories that are never copied: the output and what is in it.
    skip: HashSet<PathBuf>,
    warnings: Vec<AssembleWarning>,
}

impl Copier {
    /// Copy non-SKILL.md files from source dir to destination dir.
    ///
    /// Copies reference files, scripts, etc. that the skill may depend on.
    /// Leaves out hidden entries (with a warning, but for the usual ones) and `target/`.
    fn copy_skill_files(&mut self, src: &Path, dest: &Path) -> Result<()> {
        for entry in std::fs::read_dir(src).map_err(|e| io_error("read", src, &e))? {
            let entry = entry.map_err(|e| io_error("read", src, &e))?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy();

            // SKILL.md is already copied.
            if name_str == "SKILL.md" || name_str == "skill.md" {
                continue;
            }
            let src_path = entry.path();
            if self.is_output(&src_path) {
                continue;
            }
            // Expected next to a skill and never a part of it: left out without a word.
            if matches!(name_str.as_ref(), ".git" | ".gitignore" | ".DS_Store")
                || (name_str == "target" && is_regular_dir(&src_path))
            {
                continue;
            }
            if name_str.starts_with('.') {
                self.not_copied(src_path, "hidden entry");
                continue;
            }
            self.copy_entry(&src_path, &dest.join(&name), 0)?;
        }
        Ok(())
    }

    /// Recursively copy a directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the recursion depth exceeds [`MAX_RECURSION_DEPTH`].
    fn copy_dir_recursive(&mut self, src: &Path, dest: &Path, depth: usize) -> Result<()> {
        if depth > MAX_RECURSION_DEPTH {
            return Err(build_error(format!(
                "exceeded maximum directory depth ({MAX_RECURSION_DEPTH}) at {}",
                one_line(&src.display().to_string())
            )));
        }
        std::fs::create_dir_all(dest).map_err(|e| io_error("create", dest, &e))?;
        for entry in std::fs::read_dir(src).map_err(|e| io_error("read", src, &e))? {
            let entry = entry.map_err(|e| io_error("read", src, &e))?;
            let src_path = entry.path();
            if self.is_output(&src_path) {
                continue;
            }
            self.copy_entry(&src_path, &dest.join(entry.file_name()), depth + 1)?;
        }
        Ok(())
    }

    /// Copies a file or a directory (at the given depth); anything else is left out.
    fn copy_entry(&mut self, src: &Path, dest: &Path, depth: usize) -> Result<()> {
        if is_regular_file(src) {
            std::fs::copy(src, dest).map_err(|e| io_error("copy", src, &e))?;
        } else if is_regular_dir(src) {
            self.copy_dir_recursive(src, dest, depth)?;
        } else if is_symlink(src) {
            self.not_copied(src.to_path_buf(), "symbolic link");
        } else {
            self.not_copied(src.to_path_buf(), "neither a file nor a directory");
        }
        Ok(())
    }

    /// Whether the path is a directory of the output, which is not a part of the skill.
    fn is_output(&self, path: &Path) -> bool {
        is_regular_dir(path)
            && path
                .canonicalize()
                .is_ok_and(|real| self.skip.contains(&real))
    }

    fn not_copied(&mut self, path: PathBuf, why: &str) {
        self.warnings.push(AssembleWarning {
            dir: path,
            message: format!("not copied ({why})"),
        });
    }
}

/// Generate plugin.json content for a plugin with the given number of skills.
///
/// Uses `serde_json` for proper escaping of all string values.
fn generate_plugin_json(name: &str, skills_count: usize) -> Result<String> {
    let json = serde_json::json!({
        "name": name,
        "description": format!("Plugin assembled from {skills_count} skill(s)"),
        "version": "0.1.0",
    });

    serde_json::to_string_pretty(&json)
        .map_err(|e| build_error(format!("failed to generate plugin.json: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn make_skill(parent: &Path, name: &str, content: &str) -> PathBuf {
        let dir = parent.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), content).unwrap();
        dir
    }

    #[test]
    fn assemble_single_skill_creates_plugin() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "my-skill",
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        let result = assemble_plugin(&[skill.as_path()], &opts).unwrap();
        assert_eq!(result.skills_count, 1);
        assert!(out.join(".claude-plugin/plugin.json").exists());
        assert!(!out.join("plugin.json").exists());
        assert!(out.join("skills/my-skill/SKILL.md").exists());
        assert!(!out.join("agents").exists());
        assert!(!out.join("hooks").exists());
    }

    #[test]
    fn assemble_multiple_skills() {
        let parent = tempdir().unwrap();
        let s1 = make_skill(
            parent.path(),
            "skill-one",
            "---\nname: skill-one\ndescription: First\n---\nBody.\n",
        );
        let s2 = make_skill(
            parent.path(),
            "skill-two",
            "---\nname: skill-two\ndescription: Second\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: Some("my-plugin".into()),
            validate: false,
        };
        let result = assemble_plugin(&[s1.as_path(), s2.as_path()], &opts).unwrap();
        assert_eq!(result.skills_count, 2);
        assert!(out.join("skills/skill-one/SKILL.md").exists());
        assert!(out.join("skills/skill-two/SKILL.md").exists());
    }

    #[test]
    fn assemble_plugin_json_has_correct_structure() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "my-skill",
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: Some("test-plugin".into()),
            validate: false,
        };
        assemble_plugin(&[skill.as_path()], &opts).unwrap();
        let json_str = fs::read_to_string(out.join(".claude-plugin/plugin.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(json["name"], "test-plugin");
        assert_eq!(json["version"], "0.1.0");
        assert!(json.get("skills").is_none());
    }

    #[test]
    fn assemble_no_skills_returns_error() {
        let parent = tempdir().unwrap();
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out,
            name: None,
            validate: false,
        };
        let result = assemble_plugin(&[], &opts);
        assert!(result.is_err());
    }

    #[test]
    fn assemble_copies_reference_files() {
        let parent = tempdir().unwrap();
        let skill_dir = parent.path().join("my-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        )
        .unwrap();
        fs::write(skill_dir.join("reference.md"), "Extra docs").unwrap();

        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        assemble_plugin(&[skill_dir.as_path()], &opts).unwrap();
        assert!(out.join("skills/my-skill/reference.md").exists());
    }

    #[test]
    fn assemble_with_validate_rejects_invalid_skill() {
        let parent = tempdir().unwrap();
        // Missing required 'name' field.
        let skill = make_skill(
            parent.path(),
            "bad-skill",
            "---\ndescription: Missing name\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out,
            name: None,
            validate: true,
        };
        let result = assemble_plugin(&[skill.as_path()], &opts);
        assert!(result.is_err());
    }

    #[test]
    fn assemble_name_defaults_to_first_skill() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "first-skill",
            "---\nname: first-skill\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        assemble_plugin(&[skill.as_path()], &opts).unwrap();
        let json_str = fs::read_to_string(out.join(".claude-plugin/plugin.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(json["name"], "first-skill");
    }

    #[test]
    fn assemble_rejects_path_traversal_name() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "evil-skill",
            "---\nname: ../../../etc/passwd\ndescription: Malicious\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out,
            name: None,
            validate: false,
        };
        // Should fail because the only skill has an unsafe name.
        let result = assemble_plugin(&[skill.as_path()], &opts);
        assert!(result.is_err());
    }

    #[test]
    fn assemble_fails_on_unsafe_name_and_writes_nothing() {
        let parent = tempdir().unwrap();
        let bad = make_skill(
            parent.path(),
            "bad",
            "---\nname: ../escape\ndescription: Malicious\n---\nBody.\n",
        );
        let good = make_skill(
            parent.path(),
            "good-skill",
            "---\nname: good-skill\ndescription: Legit\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        let err = assemble_plugin(&[bad.as_path(), good.as_path()], &opts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("1 of 2 skill(s) cannot be built"), "{err}");
        assert!(err.contains("bad"), "{err}");
        assert!(err.contains("cannot be used as a folder name"), "{err}");
        assert!(!out.exists());
        assert!(!parent.path().join("escape").exists());
    }

    #[test]
    fn assemble_removes_its_staging_folder() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "my-skill",
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: true,
        };
        let result = assemble_plugin(&[skill.as_path()], &opts).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let entries: Vec<_> = fs::read_dir(out.join("skills"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, ["my-skill"]);
    }

    #[test]
    fn staging_folders_are_never_shared() {
        let parent = tempdir().unwrap();
        let first = create_staging_dir(parent.path()).unwrap();
        fs::write(first.join("mine.md"), "mine").unwrap();
        let second = create_staging_dir(parent.path()).unwrap();
        assert_ne!(first, second);
        assert!(first.join("mine.md").is_file());
    }

    #[test]
    fn assemble_in_parallel_into_one_output() {
        let parent = tempdir().unwrap();
        let out = parent.path().join("output");
        let dirs: Vec<PathBuf> = (0..8)
            .map(|i| {
                let name = format!("skill-{i}");
                make_skill(
                    parent.path(),
                    &name,
                    &format!("---\nname: {name}\ndescription: Does things\n---\nBody.\n"),
                )
            })
            .collect();
        std::thread::scope(|scope| {
            for dir in &dirs {
                let out = out.clone();
                scope.spawn(move || {
                    let opts = AssembleOptions {
                        output_dir: out,
                        name: None,
                        validate: true,
                    };
                    assemble_plugin(&[dir.as_path()], &opts).unwrap();
                });
            }
        });
        for i in 0..8 {
            assert!(out.join(format!("skills/skill-{i}/SKILL.md")).is_file());
        }
    }

    #[test]
    fn assemble_refuses_a_source_inside_a_folder_it_would_replace() {
        let parent = tempdir().unwrap();
        let out = parent.path().join("output");
        // The source of `foo` lies inside `skills/foo`, which the build replaces.
        let inner = make_skill(
            &out.join("skills/foo"),
            "sub",
            "---\nname: foo\ndescription: Does things\n---\nBody.\n",
        );
        fs::write(out.join("skills/foo/other.md"), "keep me").unwrap();
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        let err = assemble_plugin(&[inner.as_path()], &opts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("lies inside"), "{err}");
        assert!(inner.join("SKILL.md").is_file());
        assert_eq!(
            fs::read_to_string(out.join("skills/foo/other.md")).unwrap(),
            "keep me"
        );
    }

    #[cfg(unix)]
    #[test]
    fn assemble_refuses_a_destination_linked_to_its_source() {
        let parent = tempdir().unwrap();
        let content = "---\nname: foo\ndescription: Does things\n---\nBody.\n";
        let skill = make_skill(parent.path(), "foo", content);
        let out = parent.path().join("output");
        fs::create_dir_all(out.join("skills")).unwrap();
        std::os::unix::fs::symlink(&skill, out.join("skills/foo")).unwrap();
        let opts = AssembleOptions {
            output_dir: out,
            name: None,
            validate: false,
        };
        let err = assemble_plugin(&[skill.as_path()], &opts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("its own source"), "{err}");
        assert_eq!(fs::read_to_string(skill.join("SKILL.md")).unwrap(), content);
    }

    #[cfg(unix)]
    #[test]
    fn assemble_replaces_a_linked_destination_without_touching_its_target() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "src",
            "---\nname: foo\ndescription: Does things\n---\nBody.\n",
        );
        let elsewhere = parent.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("mine.md"), "mine").unwrap();
        let out = parent.path().join("output");
        fs::create_dir_all(out.join("skills")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, out.join("skills/foo")).unwrap();
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        assemble_plugin(&[skill.as_path()], &opts).unwrap();
        assert!(is_regular_dir(&out.join("skills/foo")));
        assert!(out.join("skills/foo/SKILL.md").is_file());
        assert_eq!(
            fs::read_to_string(elsewhere.join("mine.md")).unwrap(),
            "mine"
        );
        assert!(!elsewhere.join("SKILL.md").exists());
    }

    #[test]
    fn assemble_name_does_not_replace_an_existing_manifest() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "my-skill",
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let manifest = out.join(".claude-plugin/plugin.json");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::write(&manifest, "{\"name\":\"precious\"}").unwrap();
        let opts = AssembleOptions {
            output_dir: out,
            name: Some("other".into()),
            validate: false,
        };
        let result = assemble_plugin(&[skill.as_path()], &opts).unwrap();
        assert_eq!(
            fs::read_to_string(&manifest).unwrap(),
            "{\"name\":\"precious\"}"
        );
        assert_eq!(result.warnings.len(), 1);
        assert_eq!(result.warnings[0].dir, manifest);
        assert!(result.warnings[0]
            .message
            .contains("--name was not applied"));
    }

    #[test]
    fn assembled_plugin_passes_validate_manifest() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "my-skill",
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: Some("test-plugin".into()),
            validate: false,
        };
        assemble_plugin(&[skill.as_path()], &opts).unwrap();
        let diags =
            crate::plugin::manifest::validate_manifest(&out.join(".claude-plugin/plugin.json"));
        let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
        assert!(
            errors.is_empty(),
            "validate_manifest should find no errors in assembled plugin.json: {errors:?}",
        );
    }

    #[test]
    fn generate_plugin_json_escapes_special_characters() {
        let json_str = generate_plugin_json("name-with-\"quotes\"", 1).unwrap();
        let json: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(json["name"], "name-with-\"quotes\"");
        assert!(json.get("skills").is_none());
    }

    #[test]
    fn unsafe_names_are_refused_as_folder_names() {
        for name in [
            "../etc/passwd",
            "foo/bar",
            "foo\\bar",
            "..",
            ".",
            "",
            "C:evil",
            "a\u{1b}[2Jb",
            "a\nb",
            ".hidden",
            "dot.",
            " space",
            "space ",
            "nul",
            "com1",
            "LPT9",
            "nul.txt",
        ] {
            assert!(unsafe_name_reason(name).is_some(), "{name:?} is unsafe");
        }
        for name in [
            "my-skill",
            "a",
            "com0",
            "comet",
            "console",
            "Foo",
            "a b",
            "claude-helper",
            "skill_with_underscores",
            "a..b",
        ] {
            assert!(unsafe_name_reason(name).is_none(), "{name:?} is safe");
        }
    }

    #[test]
    fn assemble_builds_a_name_that_is_only_invalid_by_the_specification() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "src",
            "---\nname: Claude_Helper\ndescription: Does things\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let mut opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        let result = assemble_plugin(&[skill.as_path()], &opts).unwrap();
        assert!(out.join("skills/Claude_Helper/SKILL.md").is_file());
        let messages: Vec<&str> = result.warnings.iter().map(|w| w.message.as_str()).collect();
        assert!(
            messages.iter().any(|m| m.contains("uppercase")),
            "{messages:?}"
        );
        assert!(result.warnings.iter().all(|w| w.dir == skill));

        // With validation the same skill fails, and the earlier build stays.
        opts.validate = true;
        let err = assemble_plugin(&[skill.as_path()], &opts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("uppercase"), "{err}");
        assert!(out.join("skills/Claude_Helper/SKILL.md").is_file());
    }

    #[test]
    fn assemble_refuses_names_that_differ_only_in_case() {
        let parent = tempdir().unwrap();
        let lower = make_skill(
            parent.path(),
            "one",
            "---\nname: helper\ndescription: Mine\n---\nBody.\n",
        );
        let upper = make_skill(
            parent.path(),
            "two",
            "---\nname: Helper\ndescription: Theirs\n---\nBody.\n",
        );
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        let err = assemble_plugin(&[lower.as_path(), upper.as_path()], &opts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("same name"), "{err}");
        assert!(!out.exists());
    }

    #[test]
    fn expected_entries_are_left_out_without_a_warning() {
        let parent = tempdir().unwrap();
        let skill = make_skill(
            parent.path(),
            "my-skill",
            "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
        );
        fs::create_dir(skill.join(".git")).unwrap();
        fs::write(skill.join(".git/HEAD"), "x").unwrap();
        fs::write(skill.join(".gitignore"), "x").unwrap();
        fs::write(skill.join(".DS_Store"), "x").unwrap();
        fs::create_dir(skill.join("target")).unwrap();
        fs::write(skill.join("target/out"), "x").unwrap();
        fs::write(skill.join(".env"), "x").unwrap();
        let out = parent.path().join("output");
        let opts = AssembleOptions {
            output_dir: out.clone(),
            name: None,
            validate: false,
        };
        let result = assemble_plugin(&[skill.as_path()], &opts).unwrap();
        let entries: Vec<_> = fs::read_dir(out.join("skills/my-skill"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, ["SKILL.md"]);
        assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
        assert_eq!(result.warnings[0].dir, skill.join(".env"));
    }

    fn copier() -> Copier {
        Copier {
            skip: HashSet::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn copy_dir_recursive_normal_depth() {
        let tmp = tempdir().unwrap();
        let src = tmp.path().join("src");
        let dest = tmp.path().join("dest");

        // Create a few levels of nesting (well under the limit).
        let mut current = src.clone();
        for i in 0..5 {
            current = current.join(format!("level-{i}"));
            fs::create_dir_all(&current).unwrap();
            fs::write(current.join("file.txt"), format!("level {i}")).unwrap();
        }

        copier().copy_dir_recursive(&src, &dest, 0).unwrap();

        // Verify deepest file was copied.
        let mut check = dest.clone();
        for i in 0..5 {
            check = check.join(format!("level-{i}"));
        }
        assert!(check.join("file.txt").exists());
    }

    #[test]
    fn copy_dir_recursive_exceeds_depth_limit() {
        let tmp = tempdir().unwrap();
        let src = tmp.path().join("src");
        let dest = tmp.path().join("dest");

        // Create nesting deeper than MAX_RECURSION_DEPTH.
        let mut current = src.clone();
        for i in 0..15 {
            current = current.join(format!("level-{i}"));
            fs::create_dir_all(&current).unwrap();
        }

        let result = copier().copy_dir_recursive(&src, &dest, 0);
        assert!(result.is_err());
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("exceeded maximum directory depth"),
            "expected depth error, got: {err_msg}"
        );
    }

    #[test]
    fn copy_dir_recursive_error_message_contains_limit() {
        let tmp = tempdir().unwrap();
        let src = tmp.path().join("src");
        let dest = tmp.path().join("dest");

        let mut current = src.clone();
        for i in 0..15 {
            current = current.join(format!("level-{i}"));
            fs::create_dir_all(&current).unwrap();
        }

        let result = copier().copy_dir_recursive(&src, &dest, 0);
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains(&MAX_RECURSION_DEPTH.to_string()),
            "error should contain the depth limit value, got: {err_msg}"
        );
    }
}
