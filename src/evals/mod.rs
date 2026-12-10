//! Validation of eval case folders, the test cases that `claude plugin eval` runs.
//!
//! A case is a folder under `evals/` that holds a `prompt.md`, a `case.yaml` or
//! both, with graders in `graders/*.md`. The format is documented at
//! <https://code.claude.com/docs/en/plugin-evals.md>; skill-creator writes the same
//! layout and adds a few conventions of its own (folder names, an `Input files:`
//! line).
//!
//! The diagnostics use codes T001 to T022. Their severity follows what
//! `claude plugin eval` (checked against Claude Code 2.1.332) does with the case:
//!
//! - **Error**: the case does not load, never runs, or can only score 0. This includes
//!   a missing scaffold script, which the CLI needs only with `--scaffold`, and a
//!   grader that always fails, such as a `baseline` one without its file;
//! - **Warning**: the case loads, but something in it is ignored or changed;
//! - **Info**: no effect on the CLI.
//!
//! Validation only reads files; [`fix_cases`] also writes some of them. Nothing from a
//! case is ever executed, and symlinks are not followed.

mod fix;
mod graders;
mod js_regex;
mod legacy;
mod parse;
mod rules;

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde_yaml_ng::{Mapping, Value};

use crate::diagnostics::{Diagnostic, Severity, T002, T015, T021, T022};
use crate::errors::{AigentError, Result};
use crate::fs_util::{is_regular_dir, is_symlink};
use crate::plugin::layout;

pub use fix::{fix_cases, CaseFixes};
pub use parse::{CaseFile, CaseHeader};

/// The folder that holds a suite, unless a plugin's manifest names another.
const EVALS_DIR: &str = "evals";

/// Levels of group folders searched for cases, as deep as skill discovery goes.
const MAX_DEPTH: usize = 10;

/// An eval case, as read from its folder. It may be faulty: see [`validate_case`].
#[derive(Debug, Clone)]
pub struct EvalCase {
    /// The case folder.
    pub dir: PathBuf,
    /// How messages name the folder, such as `evals/totals-orders`.
    pub label: String,
    /// `prompt.md`, if there is one.
    pub prompt: Option<CaseFile>,
    /// `case.yaml`, if there is one.
    pub config: Option<CaseFile>,
    /// The grader files, `graders/*.md`, by name.
    pub graders: Vec<CaseFile>,
    /// Whether the case has input files in `files/`.
    pub has_files: bool,
    graders_dir: GradersDir,
    /// Files and folders that look like part of a case but are never read, with the
    /// reason.
    ignored: Vec<(String, &'static str)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GradersDir {
    Absent,
    Folder,
    NotAFolder,
    Symlink,
}

impl EvalCase {
    /// The folder's own name.
    #[must_use]
    pub fn folder_name(&self) -> String {
        self.dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The case's name: the `name` setting if it is text, otherwise the folder name.
    #[must_use]
    pub fn name(&self) -> String {
        self.setting("name")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| self.folder_name())
    }

    /// The value of a setting as the CLI resolves it: `prompt.md` first, then
    /// `case.yaml`, where run settings such as `max_turns` are under `execution:`.
    #[must_use]
    pub fn setting(&self, key: &str) -> Option<&Value> {
        self.prompt_setting(key)
            .or_else(|| self.config_setting(key))
    }

    /// A setting under `context:` in `case.yaml`, such as `scaffold_script`.
    #[must_use]
    pub fn context(&self, key: &str) -> Option<&Value> {
        self.config_section("context")?.get(key)
    }

    /// The prompt: the body of `prompt.md`, or `execution.prompt` in `case.yaml`
    /// when there is no body. `None` when both are missing or blank.
    #[must_use]
    pub fn prompt_text(&self) -> Option<&str> {
        let body = self.prompt.as_ref().map(|p| p.body.as_str());
        let inline = self
            .config_section("execution")
            .and_then(|e| e.get("prompt"))
            .and_then(Value::as_str)
            .map(parse::trim);
        [body, inline]
            .into_iter()
            .flatten()
            .find(|text| !text.is_empty())
    }

    /// True if something in the case belongs to the format of `claude plugin eval`.
    fn is_marked(&self) -> bool {
        self.config.is_some()
            || self.graders_dir != GradersDir::Absent
            || self.prompt.as_ref().is_some_and(rules::has_settings_block)
            || !self.ignored.is_empty()
    }

    fn has_prompt_body(&self) -> bool {
        self.prompt.as_ref().is_some_and(|p| !p.body.is_empty())
    }

    fn prompt_setting(&self, key: &str) -> Option<&Value> {
        self.prompt.as_ref()?.fields()?.get(key)
    }

    fn config_setting(&self, key: &str) -> Option<&Value> {
        if rules::is_run_setting(key) {
            self.config_section("execution")?.get(key)
        } else {
            self.config.as_ref()?.fields()?.get(key)
        }
    }

    fn config_section(&self, key: &str) -> Option<&Mapping> {
        self.config.as_ref()?.fields()?.get(key)?.as_mapping()
    }
}

/// Reads the eval case in `dir`.
///
/// A faulty file does not fail the call: it is recorded in the case, and
/// [`validate_case`] reports it.
///
/// # Errors
///
/// `AigentError::Parse` if `dir` is not a folder, or holds neither a `prompt.md`
/// nor a `case.yaml`.
pub fn parse_case(dir: &Path) -> Result<EvalCase> {
    // The path from the last `evals` folder on, or just the folder name.
    let parts: Vec<String> = dir
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let start = parts
        .iter()
        .rposition(|p| p == EVALS_DIR)
        .unwrap_or_else(|| parts.len().saturating_sub(1));
    read_case(dir, parts[start..].join("/"))
}

fn read_case(dir: &Path, label: String) -> Result<EvalCase> {
    let listing = Listing::read(dir);
    if !is_regular_dir(dir) || !listing.is_case() {
        return Err(AigentError::Parse {
            message: format!(
                "not an eval case: no prompt.md or case.yaml in {}",
                dir.display()
            ),
        });
    }
    let mut case = EvalCase {
        dir: dir.to_path_buf(),
        label,
        prompt: listing
            .has("prompt.md")
            .then(|| CaseFile::read_markdown(&dir.join("prompt.md"))),
        config: listing
            .has("case.yaml")
            .then(|| CaseFile::read_yaml(&dir.join("case.yaml"))),
        graders: Vec::new(),
        has_files: has_visible_entry(&dir.join("files")),
        graders_dir: GradersDir::Absent,
        ignored: misnamed(&listing),
    };
    if listing.has("graders") {
        read_graders(&dir.join("graders"), &mut case);
    }
    for name in &listing.dirs {
        if !matches!(
            name.as_str(),
            ".claude" | ".git" | "files" | "graders" | "mocks" | "node_modules" | "results"
        ) {
            find_nested(&dir.join(name), name, 1, &mut case.ignored);
        }
    }
    Ok(case)
}

fn read_graders(dir: &Path, case: &mut EvalCase) {
    case.graders_dir = if is_symlink(dir) {
        GradersDir::Symlink
    } else if is_regular_dir(dir) {
        GradersDir::Folder
    } else {
        GradersDir::NotAFolder
    };
    if case.graders_dir != GradersDir::Folder {
        return;
    }
    let listing = Listing::read(dir);
    for name in &listing.files {
        let path = dir.join(name);
        if name.ends_with(".md") {
            case.graders.push(CaseFile::read_markdown(&path));
        } else if looks_like_grader(&path) {
            case.ignored.push((
                format!("graders/{name}"),
                "only files named graders/*.md are read as graders",
            ));
        }
    }
    for sub in &listing.dirs {
        for name in Listing::read(&dir.join(sub)).files {
            if looks_like_grader(&dir.join(sub).join(&name)) {
                case.ignored.push((
                    format!("graders/{sub}/{name}"),
                    "graders in a subfolder of graders/ are not read",
                ));
            }
        }
    }
}

/// True for a file with a header block that gives a grader type.
fn looks_like_grader(path: &Path) -> bool {
    graders::has_known_type(&CaseFile::read_markdown(path))
}

/// Looks for cases inside a case. Only a folder that could load as a case counts,
/// so that a fixture which happens to have a `prompt.md` does not.
fn find_nested(dir: &Path, label: &str, depth: usize, out: &mut Vec<(String, &'static str)>) {
    if depth > MAX_DEPTH {
        return;
    }
    let listing = Listing::read(dir);
    if listing.has("case.yaml") || (listing.has("prompt.md") && listing.has("graders")) {
        out.push((
            label.to_string(),
            "a case inside another case is never run; move it next to the outer one",
        ));
        return;
    }
    for name in &listing.dirs {
        find_nested(&dir.join(name), &format!("{label}/{name}"), depth + 1, out);
    }
}

/// Files whose name is almost, but not exactly, one that is read.
fn misnamed(listing: &Listing) -> Vec<(String, &'static str)> {
    listing
        .files
        .iter()
        .filter_map(|name| {
            let why = match name.to_lowercase().as_str() {
                "prompt.md" if name != "prompt.md" => "the file must be named prompt.md",
                "case.yaml" | "case.yml" if name != "case.yaml" => {
                    "the file must be named case.yaml"
                }
                _ => return None,
            };
            Some((name.clone(), why))
        })
        .collect()
}

fn has_visible_entry(dir: &Path) -> bool {
    let listing = Listing::read(dir);
    let mut names = listing.files.iter().chain(&listing.dirs);
    names.any(|n| !n.starts_with('.'))
}

/// The names in a folder, sorted. Symlinks count as files.
#[derive(Default)]
struct Listing {
    files: Vec<String>,
    dirs: Vec<String>,
    /// Why the folder could not be listed, or not in full.
    unreadable: Option<String>,
}

impl Listing {
    /// Lists `dir`; empty when it is not a folder, is a symlink or cannot be read.
    fn read(dir: &Path) -> Self {
        let mut listing = Self::default();
        if !is_regular_dir(dir) {
            return listing;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                listing.unreadable = Some(e.to_string());
                return listing;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    listing.unreadable = Some(e.to_string());
                    continue;
                }
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_regular_dir(&entry.path()) {
                listing.dirs.push(name);
            } else {
                listing.files.push(name);
            }
        }
        listing.files.sort();
        listing.dirs.sort();
        listing
    }

    /// Compares names exactly, also where the file system ignores case.
    fn has(&self, name: &str) -> bool {
        self.files.iter().chain(&self.dirs).any(|n| n == name)
    }

    fn is_case(&self) -> bool {
        self.files
            .iter()
            .any(|n| n == "prompt.md" || n == "case.yaml")
    }
}

/// The cases and the discovery faults of one suite.
#[derive(Default)]
struct Suite {
    cases: Vec<(PathBuf, String)>,
    diags: Vec<Diagnostic>,
    /// Folders with a reserved name that hold a case, so that it never runs.
    reserved: Vec<PathBuf>,
}

impl Suite {
    fn scan(&mut self, dir: &Path, label: &str, depth: usize) {
        if depth > MAX_DEPTH {
            let why = format!("it lies deeper than {MAX_DEPTH} levels of subfolders");
            self.diags.push(not_searched(label, &why));
            return;
        }
        let listing = Listing::read(dir);
        if let Some(e) = &listing.unreadable {
            let why = format!("the folder cannot be read: {e}");
            self.diags.push(not_searched(label, &why));
        }
        let name = label.rsplit('/').next().unwrap_or(label);
        if depth > 0 {
            match name {
                ".claude" | ".git" => return,
                "results" | "node_modules" => {
                    if listing.is_case() {
                        self.reserved(dir, label, name, "the CLI skips it in silence");
                    }
                    return;
                }
                "mocks" => {
                    let holds_case = listing.is_case()
                        || listing
                            .dirs
                            .iter()
                            .any(|d| Listing::read(&dir.join(d)).has("case.yaml"));
                    if holds_case {
                        self.reserved(
                            dir,
                            label,
                            name,
                            "the case is not run, and its files are read as mock responders, \
                             which makes every other case score 0",
                        );
                    }
                    return;
                }
                // Input files of tests in the older evals.json format.
                "files" if depth == 1 && !listing.is_case() => return,
                _ => {}
            }
        }
        if listing.is_case() {
            self.cases.push((dir.to_path_buf(), label.to_string()));
            return;
        }

        let misnamed = misnamed(&listing);
        if misnamed.is_empty() && depth > 0 && listing.dirs.iter().any(|d| d == "graders") {
            self.diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    T015,
                    format!("{label}: has graders/ but no prompt.md or case.yaml, so it is not a case and never runs"),
                )
                .with_suggestion("Add a prompt.md"),
            );
        }
        for (file, why) in misnamed {
            self.diags.push(not_read(&format!("{label}/{file}"), why));
        }
        for file in &listing.files {
            let path = dir.join(file);
            if is_symlink(&path) && path.is_dir() {
                self.diags.push(not_followed(&format!("{label}/{file}")));
            }
        }
        for sub in &listing.dirs {
            self.scan(&dir.join(sub), &format!("{label}/{sub}"), depth + 1);
        }
    }

    /// The cases that can be read, one at a time: a case is parsed when the caller
    /// asks for it and dropped when the caller is done with it. Each file of a
    /// case may expand to the whole YAML budget, so a suite is never held in
    /// memory as a whole.
    fn read_cases(&self) -> impl Iterator<Item = EvalCase> + '_ {
        self.cases
            .iter()
            .filter_map(|(dir, label)| read_case(dir, label.clone()).ok())
    }

    /// True if there are prompts here, but nothing that shows they were written for
    /// `claude plugin eval`.
    fn is_foreign(&self) -> bool {
        // Stops at the first case that is marked.
        let mut cases = self.read_cases().peekable();
        let no_cases = cases.peek().is_none();
        let any_marked = cases.any(|case| case.is_marked());
        // Cases in reserved folders are not among the cases.
        let marked = |dir: &PathBuf| {
            let listing = Listing::read(dir);
            !listing.has("prompt.md")
                || read_case(dir, String::new()).is_ok_and(|case| case.is_marked())
        };
        !(no_cases && self.reserved.is_empty())
            && !any_marked
            && !self.reserved.iter().any(marked)
            // A folder with graders but no prompt, or a misnamed case.yaml.
            && !self.diags.iter().any(|d| d.code == T015)
    }

    fn reserved(&mut self, dir: &Path, label: &str, name: &str, effect: &str) {
        self.reserved.push(dir.to_path_buf());
        self.diags.push(
            Diagnostic::new(
                Severity::Error,
                T002,
                format!("{label}: `{name}` is a reserved folder name: {effect}"),
            )
            .with_field("name")
            .with_suggestion("Rename the case folder"),
        );
    }
}

/// T015: something that looks like part of a case, but that the CLI never reads.
fn not_read(label: &str, why: &str) -> Diagnostic {
    Diagnostic::new(
        Severity::Warning,
        T015,
        format!("{label}: not read by the CLI: {why}"),
    )
}

/// T021: a folder that was not searched for cases, so that they are not checked.
fn not_searched(label: &str, why: &str) -> Diagnostic {
    Diagnostic::new(
        Severity::Warning,
        T021,
        format!("{label}: not checked, because {why}"),
    )
}

/// T021: a symlink, which the CLI follows and aigent does not.
fn not_followed(label: &str) -> Diagnostic {
    Diagnostic::new(
        Severity::Info,
        T021,
        format!("{label}: not checked, because it is a symlink"),
    )
}

/// Lists the eval case folders of a skill (or plugin root): every folder under its
/// `evals/`, at any depth, that holds a `prompt.md` or a `case.yaml`.
///
/// Skips `evals/files/`, and `results/`, `mocks/`, `node_modules/`, `.claude/` and
/// `.git/` at any depth.
/// A case is not searched for further cases.
#[must_use]
pub fn discover_cases(dir: &Path) -> Vec<PathBuf> {
    let mut suite = Suite::default();
    suite.scan(&dir.join(EVALS_DIR), EVALS_DIR, 0);
    suite.cases.into_iter().map(|(dir, _)| dir).collect()
}

/// Validates one eval case (T001 to T022, except the rules about the suite as a
/// whole).
#[must_use]
pub fn validate_case(case: &EvalCase) -> Vec<Diagnostic> {
    rules::check(case)
}

/// Validates every eval case under `<dir>/evals/`, where `dir` is a skill folder or
/// a plugin root. Returns nothing when there is no `evals/` folder.
///
/// This takes the suite to be one for `claude plugin eval`. Use [`check_cases`] when
/// that is not known.
#[must_use]
pub fn validate_cases(dir: &Path) -> Vec<Diagnostic> {
    validate_suite(dir, EVALS_DIR, Origin::Known)
}

/// Like [`validate_cases`], for callers that were not asked to check eval cases.
///
/// Other tools also keep `prompt.md` files in an `evals/` folder. When no case has a
/// settings block, a `graders/` folder or a `case.yaml`, the result is a single
/// [`T022`] (Info) instead of errors about a format that the suite does not use.
#[must_use]
pub fn check_cases(dir: &Path) -> Vec<Diagnostic> {
    validate_suite(dir, EVALS_DIR, Origin::Guessed)
}

/// Validates the eval cases of a plugin's own suite: `evals/`, or the folder that
/// `experimental.evals` in its manifest names. The suites of the plugin's
/// skills are separate; use [`check_cases`] for each skill.
///
/// A suite of another tool gives a single Info, as with [`check_cases`].
#[must_use]
pub fn validate_plugin_cases(plugin_dir: &Path) -> Vec<Diagnostic> {
    let plugin_dir = &layout::plugin_root(plugin_dir);
    let renamed = layout::read_manifest(plugin_dir).and_then(|json| {
        let value = json.get("experimental")?.get("evals")?;
        // Of a list, the CLI takes the first entry.
        value
            .as_str()
            .or_else(|| value.get(0)?.as_str())
            .and_then(suite_folder)
    });
    let evals = renamed.as_deref().unwrap_or(EVALS_DIR);
    validate_suite(plugin_dir, evals, Origin::Guessed)
}

/// The folder that a value of `experimental.evals` names, with `/` between its
/// parts. `None` for a value that the CLI ignores, so that it uses `evals/`.
fn suite_folder(value: &str) -> Option<String> {
    // Claude Code loads these as components of the plugin.
    const COMPONENTS: &[&str] = &[
        "agents",
        "bin",
        "commands",
        "hooks",
        "monitors",
        "output-styles",
        "skills",
        "themes",
        "workflows",
    ];
    // Discovery skips these.
    const SKIPPED: &[&str] = &["mocks", "node_modules", "results"];

    let value = value.trim().replace('\\', "/");
    if value.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    let is_plain = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_alphanumeric())
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-@+".contains(c))
    };
    let first = parts.first()?.to_lowercase();
    let usable = parts.iter().all(|part| is_plain(part))
        && !COMPONENTS.contains(&first.as_str())
        && !parts
            .iter()
            .any(|part| SKIPPED.contains(&part.to_lowercase().as_str()));
    usable.then(|| parts.join("/"))
}

/// Whether a suite is known to be one for `claude plugin eval`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The caller was asked to check it as such.
    Known,
    /// It is only in the place where such suites are.
    Guessed,
}

fn validate_suite(dir: &Path, evals: &str, origin: Origin) -> Vec<Diagnostic> {
    let mut evals_dir = dir.to_path_buf();
    for part in evals.split('/') {
        evals_dir.push(part);
        if is_symlink(&evals_dir) {
            return if evals_dir.is_dir() {
                vec![not_followed(evals)]
            } else {
                Vec::new()
            };
        }
    }
    if !is_regular_dir(&evals_dir) {
        return Vec::new();
    }
    let mut suite = Suite::default();
    suite.scan(&evals_dir, evals, 0);
    if origin == Origin::Guessed && suite.is_foreign() {
        return vec![Diagnostic::new(
            Severity::Info,
            T022,
            format!(
                "{evals}: not checked, because it does not look like a suite for \
                 `claude plugin eval`: no case has a settings block, a graders/ folder or a \
                 case.yaml"
            ),
        )
        .with_suggestion("Run `aigent validate --evals` to check it anyway")];
    }

    // One case at a time: only its name and its diagnostics are kept.
    let mut folders = BTreeSet::new();
    let mut case_diags = Vec::new();
    for case in suite.read_cases() {
        folders.insert(case.folder_name());
        case_diags.extend(validate_case(&case));
    }
    let mut diags = suite.diags;
    diags.extend(case_diags);
    diags.extend(legacy::check(dir, &evals_dir, evals, &folders));
    diags
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::{tempdir, TempDir};

    const PROMPT: &str = "---\nmax_turns: 5\n---\n\nAdd 10 and 20.\n";
    const GRADER: &str = "---\ntype: llm\n---\n\nThe reply says 30.\n";

    fn write(root: &TempDir, files: &[(&str, &str)]) {
        for (path, content) in files {
            let path = root.path().join("evals").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
    }

    fn codes(diags: &[Diagnostic]) -> Vec<String> {
        diags
            .iter()
            .map(|d| format!("{}{}", d.code, &format!("{:?}", d.severity)[..1]))
            .collect()
    }

    /// The codes of a suite with the given files under `evals/`, each followed by
    /// the first letter of its severity.
    fn suite(files: &[(&str, &str)]) -> Vec<String> {
        let root = tempdir().unwrap();
        write(&root, files);
        codes(&validate_cases(root.path()))
    }

    fn with_prompt(prompt: &str) -> Vec<String> {
        suite(&[("c/prompt.md", prompt), ("c/graders/a.md", GRADER)])
    }

    /// A case with this block in prompt.md.
    fn with_settings(yaml: &str) -> Vec<String> {
        with_prompt(&format!("---\n{yaml}\n---\nAdd 10 and 20.\n"))
    }

    /// A case with this after the version and name in case.yaml.
    fn with_config(yaml: &str) -> Vec<String> {
        suite(&[
            ("c/prompt.md", PROMPT),
            ("c/graders/a.md", GRADER),
            (
                "c/case.yaml",
                &format!("schema_version: \"1.1\"\nname: c\n{yaml}\n"),
            ),
        ])
    }

    fn with_grader(grader: &str) -> Vec<String> {
        suite(&[("c/prompt.md", PROMPT), ("c/graders/a.md", grader)])
    }

    const CLEAN: [&str; 0] = [];

    #[test]
    fn no_evals_folder() {
        let root = tempdir().unwrap();
        assert!(validate_cases(root.path()).is_empty());
        assert!(validate_cases(&root.path().join("missing")).is_empty());
        assert!(discover_cases(root.path()).is_empty());
    }

    #[test]
    fn guides_are_not_cases() {
        let files = [
            ("guide.md", "# How to write evals\n"),
            ("topics/grading.md", "---\ntype: llm\n---\nAbout graders\n"),
            ("report/template.html", "<p>"),
        ];
        assert_eq!(suite(&files), CLEAN);
    }

    #[test]
    fn mocks_hold_cases_only_with_a_case_file() {
        let mock = "---\nexpect:\n  a: string\n---\nok\n";
        // A mocked tool may be called `prompt`.
        assert_eq!(suite(&[("mocks/server/prompt.md", mock)]), CLEAN);
        assert_eq!(suite(&[("mocks/c/case.yaml", "name: c\n")]), ["T002E"]);
        assert_eq!(suite(&[("group/mocks/prompt.md", PROMPT)]), ["T002E"]);
        assert_eq!(suite(&[("node_modules/prompt.md", PROMPT)]), ["T002E"]);
    }

    #[test]
    fn legacy_input_files_are_skipped() {
        assert_eq!(suite(&[("files/1/prompt.md", "Input")]), CLEAN);
        let in_group = [("group/files/c/prompt.md", PROMPT)];
        assert_eq!(suite(&in_group), ["T007E"]);
    }

    #[test]
    fn folders_that_are_not_cases() {
        assert_eq!(suite(&[("c/graders/a.md", GRADER)]), ["T015W"]);
        assert_eq!(suite(&[("c/case.yml", "name: c\n")]), ["T015W"]);
        assert_eq!(
            suite(&[("c/PROMPT.md", PROMPT), ("c/graders/a.md", GRADER)]),
            ["T015W"]
        );
    }

    #[test]
    fn evals_folder_can_be_the_case() {
        // Then every other case is nested in it.
        let files = [
            ("prompt.md", PROMPT),
            ("graders/a.md", GRADER),
            ("c/prompt.md", PROMPT),
            ("c/graders/a.md", GRADER),
        ];
        assert_eq!(suite(&files), ["T015W"]);
    }

    #[test]
    fn a_prompt_file_among_fixtures_is_not_a_nested_case() {
        let base = [("c/prompt.md", PROMPT), ("c/graders/a.md", GRADER)];
        let with = |extra: &[(&'static str, &'static str)]| suite(&[&base, extra].concat());
        assert_eq!(with(&[("c/repo/prompt.md", "hi")]), CLEAN);
        assert_eq!(with(&[("c/mocks/s/prompt.md", "hi")]), CLEAN);
        assert_eq!(with(&[("c/x/y/case.yaml", "a: b")]), ["T015W"]);
    }

    #[test]
    fn prompt_can_be_in_case_yaml() {
        let config = "schema_version: '1.1'\nname: c\nexecution:\n  prompt: Add 10 and 20.\n";
        let case = |prompt: Option<&str>, config: &str| {
            let mut files = vec![("c/case.yaml", config), ("c/graders/a.md", GRADER)];
            files.extend(prompt.map(|p| ("c/prompt.md", p)));
            suite(&files)
        };
        assert_eq!(case(None, config), CLEAN);
        assert_eq!(case(Some("---\nmax_turns: 5\n---\n"), config), CLEAN);
        assert_eq!(case(Some("  \n"), config), CLEAN);
        assert_eq!(case(None, &config.replace("Add 10 and 20.", "")), ["T016E"]);
        assert_eq!(
            case(None, &config.replace("Add 10 and 20.", "''")),
            ["T003E"]
        );
        let blank = "'TODO: describe what the agent should do'";
        assert_eq!(
            case(None, &config.replace("Add 10 and 20.", blank)),
            ["T020E"]
        );
        // An unreadable case.yaml may well have a prompt.
        assert_eq!(case(None, "a: ["), ["T006E"]);
    }

    #[test]
    fn settings_in_case_yaml_replace_a_block() {
        let with_body = |config: &str| {
            suite(&[
                ("c/prompt.md", "Add 10 and 20.\n"),
                ("c/graders/a.md", GRADER),
                ("c/case.yaml", config),
            ])
        };
        let config = "schema_version: '1.1'\nname: c\n";
        assert_eq!(with_body(config), ["T003W"]);
        let config = format!("{config}execution:\n  max_turns: 5\n");
        assert_eq!(with_body(&config), CLEAN);
    }

    #[test]
    fn known_settings_pass() {
        assert_eq!(
            with_settings(
                "schema_version: '1.0'\nname: c\ndescription: d\ntags: [a]\nplugins: ['..']\n\
                 runs: 2\nexpected_outcome: e\nmodel: sonnet\nmax_turns: 200\n\
                 timeout_seconds: 3600\nallowed_tools: [Read]\ndisallowed_tools: [Agent]\n\
                 append_system_prompt: p\nenv: { EVAL_A1: '1' }\nartifact_publish: false\n\
                 growthbook_overrides: {}"
            ),
            CLEAN
        );
        assert_eq!(with_settings("# nothing"), CLEAN);
    }

    #[test]
    fn wrong_values() {
        for yaml in [
            "max_turns: 0",
            "max_turns: 1.5",
            "max_turns: '20'",
            "max_turns:",
            "runs: 51",
            "timeout_seconds: .nan",
            "tags: smoke",
            "tags: [1]",
            "allowed_tools: Read, Glob",
            "model: 4",
            "env: [EVAL_A]",
            "env: { EVAL_a: '1' }",
            "env: { EVAL_A: 1 }",
            "disallowed_tools: ['Bash(rm:*)']",
            "name: ''",
        ] {
            assert_eq!(with_settings(yaml), ["T016E"], "{yaml}");
        }
        // Read differently by YAML parsers, or not at all certain.
        for yaml in ["max_turns: 010", "max_turns: 10.0", "description: !x 3"] {
            assert_eq!(with_settings(yaml), CLEAN, "{yaml}");
        }
        assert_eq!(with_settings("plugins: [../nowhere]"), ["T018E"]);
        assert_eq!(with_settings("42: a"), ["T004E"]);
        assert_eq!(with_settings("max_turns: 5\nmax_turns: 7"), ["T013W"]);
    }

    #[test]
    fn version_and_name() {
        for yaml in ["schema_version: 1.1", "schema_version: latest", "name: 42"] {
            assert_eq!(with_settings(yaml), ["T006E"], "{yaml}");
        }
        assert_eq!(with_settings("schema_version: '2.0'"), ["T006E"]);
        assert_eq!(with_settings("name: other"), ["T006W"]);
    }

    #[test]
    fn prompt_settings_win_over_case_yaml() {
        assert_eq!(with_config("execution:\n  max_turns: 999"), CLEAN);
        assert_eq!(
            with_config("execution:\n  timeout_seconds: 9999"),
            ["T016E"]
        );
        let files = [
            (
                "c/prompt.md",
                "---\nname: c\nschema_version: '1.1'\n---\nAdd.\n",
            ),
            ("c/graders/a.md", GRADER),
            ("c/case.yaml", "schema_version: 1.1\nname: 42\n"),
        ];
        assert_eq!(suite(&files), CLEAN);
    }

    #[test]
    fn case_yaml_shapes() {
        for yaml in ["", "# nothing\n"] {
            let files = [
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                ("c/case.yaml", yaml),
            ];
            assert_eq!(suite(&files), CLEAN, "{yaml:?}");
        }
        assert_eq!(with_config("colour: red"), ["T013W"]);
        assert_eq!(with_config("tags: [a]\ntags: [b]"), ["T013W"]);
        assert_eq!(with_config("execution:\n  max_turn: 3"), ["T013W"]);
        assert_eq!(with_config("execution: 3"), ["T013W"]);
        assert_eq!(with_config("graders: none"), ["T013W"]);
        assert_eq!(with_config("context:\n  scafold_script: x"), ["T013W"]);
        assert_eq!(with_config("context:"), ["T016E"]);
        assert_eq!(with_config("context:\n  add_dirs: x"), ["T016E"]);
        assert_eq!(with_config("context:\n  history_file: 3"), ["T016E"]);
    }

    #[test]
    fn suggests_where_a_key_belongs() {
        let root = tempdir().unwrap();
        write(
            &root,
            &[
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                (
                    "c/case.yaml",
                    "schema_version: '1.1'\nname: c\nmax_turns: 3\nexecution:\n  tags: [a]\n",
                ),
            ],
        );
        let diags = validate_cases(root.path());
        let suggestions: Vec<_> = diags
            .iter()
            .filter_map(|d| d.suggestion.as_deref())
            .collect();
        assert_eq!(
            suggestions,
            [
                "Move `max_turns` under `execution:`",
                "Move `tags` to the top level"
            ]
        );
    }

    #[test]
    fn paths_of_a_case() {
        for (yaml, expected) in [
            ("add_dirs: [sums]", None),
            ("add_dirs: [sums/../sums/.]", None),
            ("add_dirs: [.]", Some("T018E")),
            ("add_dirs: ['']", Some("T018E")),
            ("add_dirs: [sums/..]", Some("T018E")),
            ("add_dirs: [graders/]", Some("T018E")),
            ("add_dirs: [mocks]", Some("T018E")),
            ("add_dirs: [mocks/server]", Some("T018E")),
            ("add_dirs: [sums/a.csv]", Some("T018E")),
            ("add_dirs: [nope]", Some("T018E")),
            ("add_dirs: [../c]", Some("T018E")),
            ("history_file: /etc/hosts", Some("T018E")),
            ("scaffold_script: ../run.sh", Some("T018E")),
            ("scaffold_script: run.sh", Some("T010E")),
            ("scaffold_script: graders/a.md", None),
        ] {
            let config = format!("schema_version: '1.1'\nname: c\ncontext:\n  {yaml}\n");
            let found = suite(&[
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                ("c/case.yaml", &config),
                ("c/sums/a.csv", "1\n"),
                ("c/mocks/server/tool.md", "ok\n"),
            ]);
            assert_eq!(found, Vec::from_iter(expected), "{yaml}");
        }
    }

    #[test]
    fn add_dirs_must_cover_every_input_file() {
        for (dirs, covered) in [
            ("files", true),
            ("files/a, files/b", true),
            ("files/a", false),
            ("files/a, files/b/deep", false),
        ] {
            let config =
                format!("schema_version: '1.1'\nname: c\ncontext:\n  add_dirs: [{dirs}]\n");
            let found = suite(&[
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                ("c/case.yaml", &config),
                ("c/files/a/x.csv", "1\n"),
                ("c/files/b/y.csv", "1\n"),
                ("c/files/b/deep/z.csv", "1\n"),
            ]);
            assert_eq!(
                !found.contains(&"T010W".to_string()),
                covered,
                "{dirs}: {found:?}"
            );
        }
    }

    #[test]
    fn input_files() {
        let with_files = |config: &str| {
            suite(&[
                (
                    "c/prompt.md",
                    "---\nmax_turns: 5\n---\nAdd up.\n\nInput files: a.csv\n",
                ),
                ("c/graders/a.md", GRADER),
                ("c/files/a.csv", "1\n"),
                (
                    "c/case.yaml",
                    &format!("schema_version: '1.1'\nname: c\n{config}"),
                ),
            ])
        };
        assert_eq!(with_files(""), ["T010W"]);
        // Claude can read the files where they are.
        assert_eq!(with_files("context:\n  add_dirs: [files]\n"), CLEAN);
        assert_eq!(
            suite(&[
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                ("c/files/.gitkeep", ""),
            ]),
            CLEAN
        );
    }

    #[test]
    fn valid_graders() {
        for grader in [
            "---\ntype: llm\nname: x\nweight: .5\narm: both\nfocus: { source: file, path: a }\n---\nYes\n",
            "---\ntype: llm\ncriteria: Yes\n---\n",
            "---\ntype: regex\n---\n\\b30\\b\n",
            "---\ntype: regex\npattern: (?<=a)b\nflags: gi\nmatch: count:2\ntarget: trace\n---\n",
            "---\ntype: tool_used\ntool: Skill\ninput_match: x\nmin: 0\nmax: 0\n---\n",
            "---\ntype: tool_order\nbefore: Read\nafter: { tool: Write, input_match: x }\n---\n",
            "---\ntype: file_exists\npath: a\nexists: false\n---\n",
            "---\ntype: baseline\nbaseline_file: prompt.md\n---\nAs good\n",
        ] {
            assert_eq!(with_grader(grader), CLEAN, "{grader}");
        }
    }

    #[test]
    fn invalid_graders() {
        for (header, expected) in [
            ("type: LLM", "T008E"),
            ("weight: 1", "T008E"),
            ("type: 3", "T008E"),
            ("- type", "T008E"),
            ("type: llm\ntype: llm", "T013W"),
            ("type: llm\nfocuss: trace", "T017E"),
            ("type: llm\nfocus: { source: trace }", "T017E"),
            ("type: llm\nweight: 0", "T017E"),
            ("type: llm\narm: without", "T017E"),
            ("type: llm\nname: 3", "T017E"),
            ("type: regex\nflags: x", "T017E"),
            ("type: regex\nmatch: count:-1", "T017E"),
            ("type: tool_used", "T017E"),
            ("type: tool_used\ntool: a\nmin: -1", "T017E"),
            ("type: tool_order\nbefore: a", "T017E"),
            (
                "type: tool_order\nbefore: a\nafter: { input_match: x }",
                "T017E",
            ),
            ("type: file_exists\npath: a\nexists: 'no'", "T017E"),
            ("type: baseline", "T017E"),
            ("type: baseline\nbaseline_file: a.jsonl", "T018E"),
            ("type: baseline\nbaseline_file: ../a.jsonl", "T018E"),
            ("type: regex\npattern: '('", "T019E"),
            ("type: regex\npattern: a\nflags: gg", "T019E"),
            ("type: tool_used\ntool: a\ninput_match: '*'", "T019E"),
        ] {
            let found = with_grader(&format!("---\n{header}\n---\nThe reply says 30.\n"));
            assert_eq!(found, [expected], "{header}");
        }
        assert_eq!(with_grader("---\ntype: llm\n---\n"), ["T017E"]);
        assert_eq!(with_grader("---\ntype: llm\n"), ["T008E"]);
        assert_eq!(
            with_grader(
                "---\ntype: llm\n---\nTODO: describe what a successful response looks like"
            ),
            ["T020E"]
        );
    }

    #[test]
    fn template_line_counts_only_where_it_is_read() {
        let todo = "TODO: describe what a successful response looks like";
        for (header, expected) in [
            ("type: tool_used\ntool: Skill", None),
            ("type: tool_order\nbefore: a\nafter: b", None),
            ("type: file_exists\npath: a", None),
            ("type: regex\npattern: '30'", None),
            ("type: llm\ncriteria: The reply says 30.", None),
            ("type: regex", Some("T020E")),
            ("type: llm", Some("T020E")),
            ("type: baseline\nbaseline_file: prompt.md", Some("T020E")),
        ] {
            let found = with_grader(&format!("---\n{header}\n---\n{todo}\n"));
            assert_eq!(found, Vec::from_iter(expected), "{header}");
        }
    }

    #[test]
    fn name_in_a_grader_replaces_the_file_name() {
        let named = |names: &[(&str, &str)]| {
            let graders: Vec<(String, String)> = names
                .iter()
                .map(|(file, name)| {
                    let text = format!("---\ntype: llm\n{name}\n---\nYes\n");
                    (format!("c/graders/{file}.md"), text)
                })
                .collect();
            let mut files = vec![("c/prompt.md", PROMPT)];
            files.extend(graders.iter().map(|(f, t)| (f.as_str(), t.as_str())));
            suite(&files)
        };
        assert_eq!(
            named(&[("a", ""), ("b", "name: c"), ("c", "name: d")]),
            CLEAN
        );
        assert_eq!(named(&[("a", "name: x"), ("b", "name: x")]), ["T017E"]);
        assert_eq!(named(&[("a", ""), ("b", "name: a")]), ["T017E"]);
    }

    #[test]
    fn ignored_graders() {
        let with = |path: &str, text: &str| {
            suite(&[
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                (path, text),
            ])
        };
        assert_eq!(with("c/graders/b.md", &format!("\n{GRADER}")), ["T014W"]);
        assert_eq!(with("c/graders/b.txt", GRADER), ["T015W"]);
        assert_eq!(with("c/graders/sub/b.md", GRADER), ["T015W"]);
        assert_eq!(with("c/graders/ref.jsonl", "{}"), CLEAN);
        // The case does not load when nothing valid is left.
        assert_eq!(with_grader("Just text\n"), ["T008W", "T007E"]);
        assert_eq!(
            suite(&[("c/prompt.md", PROMPT), ("c/graders", "x")]),
            ["T007E"]
        );
    }

    #[test]
    fn graders_in_case_yaml() {
        let list = |entry: &str| with_config(&format!("graders:\n  - {entry}"));
        assert_eq!(list("{ name: b, type: llm, criteria: x }"), CLEAN);
        assert_eq!(list("{ type: llm, criteria: x }"), ["T017E"]);
        assert_eq!(list("{ name: b, type: llm }"), ["T017E"]);
        assert_eq!(list("{ name: a, type: llm, criteria: x }"), ["T017E"]);
        assert_eq!(list("{ name: b, type: judge }"), ["T008E"]);
        assert_eq!(list("text"), ["T017E"]);
        assert_eq!(with_config("graders: []"), CLEAN);
    }

    #[test]
    fn placeholder_without_an_expected_outcome() {
        let files = [
            ("c/prompt.md", PROMPT),
            ("c/graders/01-expected-output.md", GRADER),
        ];
        assert_eq!(suite(&files), ["T009I"]);
    }

    #[test]
    fn files_that_cannot_be_read() {
        let long = format!("{PROMPT}{}", "a".repeat(1_048_576));
        assert_eq!(with_prompt(&long), ["T003E"]);
        assert_eq!(with_grader(&long), ["T008E"]);
    }

    #[test]
    fn plugin_manifest_can_rename_the_folder() {
        let root = tempdir().unwrap();
        write(
            &root,
            &[
                ("c/case.yml", ""),
                ("../qa/d/case.yml", ""),
                ("../qa/sub/e/case.yml", ""),
                ("../skills/s/evals/f/case.yml", ""),
                ("../Results/g/case.yml", ""),
            ],
        );
        fs::create_dir(root.path().join(".claude-plugin")).unwrap();
        let suite = |value: &str| {
            let json = format!("{{\"experimental\": {{\"evals\": {value}}}}}");
            fs::write(root.path().join(".claude-plugin/plugin.json"), json).unwrap();
            let diags = validate_plugin_cases(root.path());
            diags
                .iter()
                .map(|d| d.message.split(": ").next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let qa = ["qa/d/case.yml", "qa/sub/e/case.yml"];
        for value in [
            r#""qa""#,
            r#"" ./qa/ ""#,
            r#""qa/./""#,
            r#""x/../qa""#,
            r#"["qa", "evals"]"#,
        ] {
            assert_eq!(suite(value), qa, "{value}");
        }
        for value in [r#""qa//sub""#, r#""qa\\sub""#] {
            assert_eq!(suite(value), ["qa/sub/e/case.yml"], "{value}");
        }
        // The CLI ignores these and uses evals/.
        for value in [
            r#""../qa""#,
            r#""/qa""#,
            r#""C:/qa""#,
            r#""""#,
            r#"".""#,
            r#"".hidden""#,
            r#""my qa""#,
            r#""skills/s/evals""#,
            r#""Results""#,
            r#""qa/mocks""#,
            "3",
            "[]",
        ] {
            assert_eq!(suite(value), ["evals/c/case.yml"], "{value}");
        }
        assert!(suite(r#""missing""#).is_empty());
    }

    #[test]
    fn suites_of_other_tools() {
        let check = |files: &[(&str, &str)]| {
            let root = tempdir().unwrap();
            write(&root, files);
            let checked = codes(&check_cases(root.path()));
            (checked, codes(&validate_cases(root.path())))
        };
        let prompt = "Summarize {{text}}\n";
        for path in ["a/prompt.md", "results/prompt.md"] {
            let files = [(path, prompt), ("a/data.csv", "1\n"), ("evals.json", "{}")];
            let (checked, validated) = check(&files);
            assert_eq!(checked, ["T022I"], "{path}");
            assert!(validated.iter().any(|c| c.ends_with('E')), "{path}");
        }
        // Any mark of the format, in any case, makes it a suite to check.
        for mark in [
            ("b/prompt.md", PROMPT),
            ("b/prompt.md", "---\nmax_turns: [\n---\nAdd.\n"),
            ("b/prompt.md", "\n---\nmax_turns: 5\n---\nAdd.\n"),
            ("b/case.yaml", "name: b\n"),
            ("b/case.yml", "name: b\n"),
            ("a/graders/a.md", GRADER),
            ("b/graders/a.md", GRADER),
            ("results/prompt.md", PROMPT),
        ] {
            let (checked, validated) = check(&[("a/prompt.md", prompt), mark]);
            assert_eq!(checked, validated, "{mark:?}");
            assert!(!checked.contains(&"T022I".to_string()), "{mark:?}");
        }
        assert_eq!(check(&[("evals.json", "{}")]).0, ["T012I"]);
        assert_eq!(check(&[("guide.md", "# Evals\n")]).0, CLEAN);
    }

    #[test]
    fn folders_of_other_programs_are_skipped() {
        for dir in [".claude", ".git", "group/.claude"] {
            assert_eq!(suite(&[(&format!("{dir}/c/prompt.md"), "x")]), CLEAN);
        }
        // The CLI does look into other dot-folders.
        assert_eq!(suite(&[(".qa/c/prompt.md", PROMPT)]), ["T007E"]);
    }

    #[test]
    fn plugins_under_test() {
        let plugins = |entry: &str, manifest: bool| {
            let root = tempdir().unwrap();
            let prompt = format!("---\nplugins: ['{entry}']\n---\nAdd.\n");
            write(
                &root,
                &[
                    ("../p/evals/c/prompt.md", &prompt),
                    ("../p/evals/c/graders/a.md", GRADER),
                    ("../other/a.txt", ""),
                ],
            );
            if manifest {
                fs::write(root.path().join("p").join("plugin.json"), "{}").unwrap();
            }
            codes(&validate_cases(&root.path().join("p")))
        };
        for entry in ["../..", "../../evals", "../../x/.."] {
            assert_eq!(plugins(entry, true), CLEAN, "{entry}");
        }
        for entry in ["../../x", "//server/x", r"\\server\x"] {
            assert_eq!(plugins(entry, true), ["T018E"], "{entry}");
            assert_eq!(plugins(entry, false), ["T018E"], "{entry}");
        }
        // Outside the plugin the answer does not depend on what is there.
        for entry in ["../../../other", "../../../missing"] {
            assert_eq!(plugins(entry, true), ["T018E"], "{entry}");
            assert_eq!(plugins(entry, false), CLEAN, "{entry}");
        }
        for entry in ["/", "/missing/x", "C:/missing", r"C:\missing"] {
            assert_eq!(plugins(entry, true), CLEAN, "{entry}");
        }
    }

    #[test]
    fn costly_yaml_is_not_parsed() {
        let deep = "[".repeat(300_000);
        assert_eq!(with_settings(&format!("tags: {deep}")), ["T003E"]);
        assert_eq!(with_config(&format!("tags: {deep}")), ["T006E"]);
        assert_eq!(
            with_grader(&format!("---\ntype: {deep}\n---\nYes\n")),
            ["T008E"]
        );
        let aliases = format!(
            "tags: &t [{}]\nrows: [{}]",
            "a,".repeat(5000),
            "*t,".repeat(5000)
        );
        assert_eq!(with_settings(&aliases), ["T003E"]);
        // A block that is not at the top is tried too.
        let late = format!("\n---\nmax_turns: {deep}\n---\nAdd.\n");
        assert_eq!(with_prompt(&late), ["T003W"]);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        use std::os::unix::fs::symlink;

        let root = tempdir().unwrap();
        write(
            &root,
            &[
                ("real/prompt.md", "---\nmax_turn: 5\n---\nAdd.\n"),
                ("real/graders/a.md", GRADER),
                ("c/graders/a.md", GRADER),
                ("d/prompt.md", PROMPT),
                ("e/prompt.md", PROMPT),
                ("f/prompt.md", PROMPT),
                ("f/graders/a.md", GRADER),
            ],
        );
        let evals = root.path().join("evals");
        symlink("../real/prompt.md", evals.join("c/prompt.md")).unwrap();
        symlink("../real/graders", evals.join("d/graders")).unwrap();
        fs::create_dir(evals.join("e/graders")).unwrap();
        symlink("../../real/graders/a.md", evals.join("e/graders/a.md")).unwrap();
        symlink("missing.yaml", evals.join("f/case.yaml")).unwrap();
        symlink("real", evals.join("g")).unwrap();

        let diags = validate_cases(root.path());
        // The fault in `real` is reported once; the links to it are only named.
        let messages: Vec<_> = diags
            .iter()
            .map(|d| (d.code, d.message.split(": ").next().unwrap()))
            .collect();
        assert_eq!(
            messages,
            [
                ("T021", "evals/g"),
                ("T021", "evals/c/prompt.md"),
                ("T021", "evals/d/graders"),
                ("T021", "evals/e/graders/a.md"),
                ("T021", "evals/f/case.yaml"),
                ("T004", "evals/real/prompt.md"),
            ]
        );

        let other = tempdir().unwrap();
        symlink(&evals, other.path().join("evals")).unwrap();
        // Wherever the link is on the way to the suite.
        let json = r#"{"experimental": {"evals": "evals/real"}}"#;
        fs::write(other.path().join("plugin.json"), json).unwrap();
        for diags in [
            validate_cases(other.path()),
            check_cases(other.path()),
            validate_plugin_cases(other.path()),
        ] {
            assert_eq!(codes(&diags), ["T021I"]);
        }
    }
    #[test]
    fn folders_below_the_depth_limit_are_named() {
        let deep = format!("{}c/prompt.md", "d/".repeat(MAX_DEPTH + 1));
        let root = tempdir().unwrap();
        write(&root, &[(&deep, PROMPT)]);
        let diags = validate_cases(root.path());
        assert_eq!(codes(&diags), ["T021W"]);
        assert!(diags[0].message.contains("deeper than 10 levels"));
        assert!(discover_cases(root.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_folders_are_named() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempdir().unwrap();
        write(
            &root,
            &[
                ("c/prompt.md", PROMPT),
                ("c/graders/a.md", GRADER),
                ("locked/prompt.md", PROMPT),
            ],
        );
        let locked = root.path().join("evals/locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let stopped = fs::read_dir(&locked).is_err();
        let diags = validate_cases(root.path());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if !stopped {
            return; // Run by a user whom permissions do not stop.
        }
        assert_eq!(codes(&diags), ["T021W"]);
        let message = &diags[0].message;
        assert!(message.starts_with("evals/locked: not checked, because the folder cannot be read"));
    }
}
