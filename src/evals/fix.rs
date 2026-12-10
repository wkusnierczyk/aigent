//! Fixes for the eval case faults that have one right answer (`--apply-fixes`).
//!
//! Each fix is worked out on the parsed case and written only when the edited file
//! parses to the old data plus the intended change, so that the author's values,
//! comments and layout survive. Whatever is not certain is left alone, and its
//! diagnostic stays. Only regular files inside the case folder are written, and no
//! existing file is replaced by a generated one.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::{Mapping, Value};

use super::parse::{trim, CaseFile, CaseHeader};
use super::{graders, read_case, rules, validate_case, EvalCase, GradersDir, Listing, Suite};
use super::{Diagnostic, Severity, EVALS_DIR};
use crate::diagnostics::{T006, T007, T010};
use crate::errors::{AigentError, Result};
use crate::fs_util::{
    create_new_file, is_regular_dir, is_symlink, read_regular_file_lossy, rewrite_regular_file,
};

const SCRIPT_NAME: &str = "place-files.sh";

/// The CLI runs the scaffold script in the empty workspace of a run.
const SCRIPT: &str = "\
#!/bin/sh
# Copies the input files of this eval case into the workspace of a run.
# `claude plugin eval` runs this script only when it is given --scaffold.
set -eu
inputs=$(dirname \"$0\")/files
cp -R \"$inputs/.\" .
";

/// Named so that T009 recognises it also when the case has no expected outcome.
const PLACEHOLDER_NAME: &str = "graders/01-expected-output.md";

/// Most places in a file that are tried for an edit. Each one means parsing the file
/// again, and a file can be made of nothing but such places.
const MAX_PLACES: usize = 20;

/// A number given as the version, with the key in front of it.
static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bschema_version["']?\s*:\s*(\d+(?:\.\d+)*)"#)
        .expect("version regex must compile")
});

/// What [`fix_cases`] did. Each entry names the file, such as
/// `evals/totals-orders/case.yaml`, and then the change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaseFixes {
    /// The changes made.
    pub applied: Vec<String>,
    /// The changes that could not be written, with the reason.
    pub failed: Vec<String>,
    /// Why the whole suite was left alone, if it was.
    pub skipped: Option<String>,
}

/// A change to one file of a case.
struct Change {
    /// The path relative to the case folder, with `/`.
    file: String,
    /// What the change does, for the report.
    what: String,
    edit: Edit,
}

enum Edit {
    /// Writes a file that must not exist yet.
    Create { content: String, executable: bool },
    /// Rewrites a file that must still have the old text.
    Rewrite { old: String, new: String },
}

/// Fixes what can safely be fixed in the eval cases under `<dir>/evals/`:
///
/// - a settings or header block that starts after blank lines is moved to the top
///   (T014);
/// - an unquoted `schema_version` is quoted (T006);
/// - input files that no script copies get a `place-files.sh`, named in `case.yaml`
///   (T010);
/// - a case without any grader gets a placeholder grader (T007, then T009).
///
/// Everything else is left for the author. A suite in which nothing belongs to the
/// format of `claude plugin eval` is another tool's, and is never written to. Run [`validate_cases`](super::validate_cases)
/// afterwards to see what remains. A second call changes nothing.
#[must_use = "lists the changes that could not be written"]
pub fn fix_cases(dir: &Path) -> CaseFixes {
    let mut suite = Suite::default();
    suite.scan(&dir.join(EVALS_DIR), EVALS_DIR, 0);
    let mut fixes = CaseFixes::default();
    if suite.is_foreign(&suite.read_cases()) {
        fixes.skipped = Some(format!(
            "{EVALS_DIR}: left alone, because it does not look like a suite for \
             `claude plugin eval`: no case has a settings block, a graders/ folder or a case.yaml"
        ));
        return fixes;
    }
    for (case_dir, label) in suite.cases {
        // In this order, because a moved block can hold an unquoted version, and a
        // moved header can be the grader that the case seemed to lack.
        for fix in [raise_blocks, quote_version, stage_files, add_grader] {
            let Ok(case) = read_case(&case_dir, label.clone()) else {
                break;
            };
            for change in fix(&case) {
                let file = format!("{label}/{}", change.file);
                match change.write(&case_dir) {
                    Ok(()) => fixes.applied.push(format!("{file}: {}", change.what)),
                    Err(e) => {
                        fixes.failed.push(format!("{file}: {e}"));
                        // The changes after this one may need it.
                        break;
                    }
                }
            }
        }
    }
    fixes
}

impl Change {
    fn rewrite(file: impl Into<String>, what: &str, old: &CaseFile, new: CaseFile) -> Self {
        Self {
            file: file.into(),
            what: what.to_string(),
            edit: Edit::Rewrite {
                old: old.content.clone(),
                new: new.content,
            },
        }
    }

    fn create(file: &str, what: &str, content: String, executable: bool) -> Self {
        Self {
            file: file.to_string(),
            what: what.to_string(),
            edit: Edit::Create {
                content,
                executable,
            },
        }
    }

    /// Writes the change, after checking again that no folder on the way is, by now,
    /// a symlink that leads out of the case.
    fn write(&self, case_dir: &Path) -> Result<()> {
        check_dir(case_dir)?;
        let mut path = case_dir.to_path_buf();
        let mut parts = self.file.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() {
                let create = matches!(self.edit, Edit::Create { .. });
                if create && !is_symlink(&path) && !path.exists() {
                    std::fs::create_dir(&path)?;
                }
                check_dir(&path)?;
            }
        }
        match &self.edit {
            Edit::Create {
                content,
                executable,
            } => create_new_file(&path, content, *executable),
            Edit::Rewrite { old, new } => rewrite_regular_file(&path, old, new),
        }
    }
}

fn check_dir(dir: &Path) -> Result<()> {
    if is_regular_dir(dir) {
        return Ok(());
    }
    Err(AigentError::Io(std::io::Error::other(format!(
        "not a regular folder: {}",
        dir.display()
    ))))
}

/// True if `after` has an error that `before` does not have. An error that is gone
/// does not make up for a new one.
fn adds_error(before: &EvalCase, after: &EvalCase) -> bool {
    let errors = |case: &EvalCase| -> Vec<Diagnostic> {
        let mut diags = validate_case(case);
        diags.retain(Diagnostic::is_error);
        diags
    };
    let mut known = errors(before);
    errors(after).iter().any(|error| {
        // Each one counts once, as two faults can have the same message.
        let same = |d: &Diagnostic| d.code == error.code && d.message == error.message;
        known
            .iter()
            .position(same)
            .map(|i| known.swap_remove(i))
            .is_none()
    })
}

fn has_version_fault(case: &EvalCase) -> bool {
    has(
        &validate_case(case),
        Severity::Error,
        T006,
        "schema_version",
    )
}

fn lacks_grader(case: &EvalCase) -> bool {
    has(&validate_case(case), Severity::Error, T007, "graders")
}

fn has(diags: &[Diagnostic], severity: Severity, code: &str, field: &str) -> bool {
    diags
        .iter()
        .any(|d| d.severity == severity && d.code == code && d.field == Some(field))
}

/// T014: moves a block that starts after blank lines to the top of its file.
///
/// The block then takes effect, so this is done only for text that is certainly
/// meant as settings, and only when it gives the case no new error.
fn raise_blocks(case: &EvalCase) -> Vec<Change> {
    let mut case = case.clone();
    let mut changes = Vec::new();

    let raised = case.prompt.as_ref().and_then(CaseFile::with_block_on_top);
    let is_settings = |file: &CaseFile| {
        file.fields().is_some_and(|fields| {
            fields
                .keys()
                .filter_map(Value::as_str)
                .any(rules::is_case_only)
        })
    };
    if let (Some(old), Some(new)) = (case.prompt.clone(), raised.filter(is_settings)) {
        let mut after = case.clone();
        after.prompt = Some(new.clone());
        if !adds_error(&normalized(&case), &normalized(&after)) {
            let what = "moved the settings block to the top";
            changes.push(Change::rewrite("prompt.md", what, &old, new));
            case = after;
        }
    }

    for i in 0..case.graders.len() {
        let old = case.graders[i].clone();
        let Some(new) = old.with_block_on_top().filter(graders::has_known_type) else {
            continue;
        };
        let mut after = case.clone();
        after.graders[i] = new.clone();
        if !adds_error(&normalized(&case), &normalized(&after)) {
            let name = old.path.file_name().unwrap_or_default().to_string_lossy();
            let what = "moved the header block to the top";
            changes.push(Change::rewrite(format!("graders/{name}"), what, &old, new));
            case = after;
        }
    }
    changes
}

/// The case as it is once the next fix has quoted its version.
fn normalized(case: &EvalCase) -> EvalCase {
    with_quoted_version(case).map_or_else(|| case.clone(), |(case, _)| case)
}

/// T006: quotes a `schema_version` that is written as a number.
fn quote_version(case: &EvalCase) -> Vec<Change> {
    with_quoted_version(case)
        .map(|(_, change)| change)
        .into_iter()
        .collect()
}

/// The case with its version quoted, and the change to the file that has it. `None`
/// when the version needs no quotes or is wrong for another reason too.
fn with_quoted_version(case: &EvalCase) -> Option<(EvalCase, Change)> {
    if !has_version_fault(case) || !case.setting("schema_version")?.is_number() {
        return None;
    }
    let in_prompt = case.prompt_setting("schema_version").is_some();
    let old = if in_prompt {
        case.prompt.as_ref()?
    } else {
        case.config.as_ref()?
    };
    for captures in VERSION_RE.captures_iter(&old.content).take(MAX_PLACES) {
        let Some(number) = captures.get(1) else {
            continue;
        };
        let mut content = old.content.clone();
        content.replace_range(number.range(), &format!("\"{}\"", number.as_str()));
        let new = old.with_content(content);
        let mut expected = old.fields()?.clone();
        expected.insert("schema_version".into(), number.as_str().into());
        // Text that only looks like the setting, in a comment, a value or the
        // prompt, fails here.
        if !new.differs_only_in_fields(old, &expected) {
            continue;
        }
        let mut after = case.clone();
        let (slot, file) = if in_prompt {
            (&mut after.prompt, "prompt.md")
        } else {
            (&mut after.config, "case.yaml")
        };
        *slot = Some(new.clone());
        // Quotes do not help a version such as 2.0.
        if !has_version_fault(&after) && !adds_error(case, &after) {
            let change = Change::rewrite(file, "quoted `schema_version`", old, new);
            return Some((after, change));
        }
    }
    None
}

/// T010: writes `place-files.sh` and names it in `case.yaml`.
fn stage_files(case: &EvalCase) -> Vec<Change> {
    let diags = validate_case(case);
    if !has(&diags, Severity::Warning, T010, "scaffold_script") {
        return Vec::new();
    }
    // Claude can read some of the files where they are. The others may have been left
    // out on purpose, such as the expected results.
    if rules::names_input_folder(case) {
        return Vec::new();
    }
    // A script that is there but not named may be the one the author meant.
    let listing = Listing::read(&case.dir);
    let scripts: Vec<&String> = listing
        .files
        .iter()
        .filter(|name| name.to_lowercase().ends_with(".sh"))
        .collect();
    let script_exists = match scripts.as_slice() {
        [] => false,
        // Left by an earlier run that could not write case.yaml.
        [only] if *only == SCRIPT_NAME => {
            match read_regular_file_lossy(&case.dir.join(SCRIPT_NAME)) {
                Ok(content) if content == SCRIPT => true,
                _ => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    let config_change = match &case.config {
        Some(old) => with_scaffold_script(old, case).map(|new| {
            let what = "set `context.scaffold_script`";
            Change::rewrite("case.yaml", what, old, new)
        }),
        // The author may have a case.yaml under another name.
        None if super::misnamed(&listing)
            .iter()
            .any(|(name, _)| name.to_lowercase().starts_with("case.")) =>
        {
            None
        }
        None => {
            let empty = CaseFile::empty(&case.dir.join("case.yaml"));
            with_scaffold_script(&empty, case).map(|new| {
                let what = "added, to set `context.scaffold_script`";
                Change::create("case.yaml", what, new.content, false)
            })
        }
    };
    let Some(config_change) = config_change else {
        return Vec::new();
    };
    let mut changes = Vec::new();
    if !script_exists {
        let what = "added, to copy `files/` into the workspace (with --scaffold)";
        let content = SCRIPT.to_string();
        changes.push(Change::create(SCRIPT_NAME, what, content, true));
    }
    changes.push(config_change);
    changes
}

/// `case.yaml` with `context.scaffold_script` set, or `None` when its text cannot be
/// edited with certainty.
fn with_scaffold_script(old: &CaseFile, case: &EvalCase) -> Option<CaseFile> {
    let content = &old.content;
    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let setting = format!("scaffold_script: {SCRIPT_NAME}{eol}");
    let mut lines = String::new();
    let mut expected = match &old.header {
        CaseHeader::Fields(fields) => fields.clone(),
        CaseHeader::Missing => {
            // With nothing but comments the file counted as missing. Once it has
            // settings, these two are required.
            let name = Some(case.name()).filter(|name| !name.is_empty());
            let name = name.unwrap_or_else(|| case.folder_name());
            let quoted = serde_json::to_string(&name).ok()?;
            lines = format!("schema_version: \"1.1\"{eol}name: {quoted}{eol}");
            Mapping::from_iter([
                ("schema_version".into(), "1.1".into()),
                ("name".into(), name.into()),
            ])
        }
        CaseHeader::Invalid(_) | CaseHeader::Symlink => return None,
    };
    let mut context = match expected.get("context") {
        None | Some(Value::Null) => Mapping::new(),
        Some(Value::Mapping(context)) if !context.contains_key("scaffold_script") => {
            context.clone()
        }
        Some(_) => return None,
    };
    context.insert("scaffold_script".into(), SCRIPT_NAME.into());

    let candidates = if expected.contains_key("context") {
        insert_under_context(content, &setting, eol)
    } else {
        let end = if content.is_empty() || content.ends_with('\n') {
            ""
        } else {
            eol
        };
        vec![format!("{content}{end}{lines}context:{eol}  {setting}")]
    };
    expected.insert("context".into(), context.into());
    candidates
        .into_iter()
        .map(|candidate| old.with_content(candidate))
        .find(|new| new.differs_only_in_fields(old, &expected))
}

/// The text with `setting` as the first line under each line that reads `context:`.
fn insert_under_context(content: &str, setting: &str, eol: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut end = 0;
    for line in content.split_inclusive('\n') {
        end += line.len();
        let code = line.split('#').next().unwrap_or_default();
        if code.strip_prefix("context").map(str::trim) != Some(":") {
            continue;
        }
        let (before, after) = content.split_at(end);
        // Indented as the settings that are already there.
        let indent = after
            .lines()
            .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .map(|l| &l[..l.len() - l.trim_start().len()])
            .filter(|indent| !indent.is_empty())
            .unwrap_or("  ");
        let newline = if line.ends_with('\n') { "" } else { eol };
        candidates.push(format!("{before}{newline}{indent}{setting}{after}"));
        if candidates.len() == MAX_PLACES {
            break;
        }
    }
    candidates
}

/// T007: adds a placeholder grader to a case that has no grader at all.
fn add_grader(case: &EvalCase) -> Vec<Change> {
    let listed = case.config.as_ref().and_then(CaseFile::fields);
    let none_listed = match listed.and_then(|fields| fields.get("graders")) {
        None => true,
        Some(Value::Sequence(graders)) => graders.is_empty(),
        Some(_) => false,
    };
    // Graders that the CLI does not read are still the author's.
    let misplaced = case.ignored.iter().any(|(p, _)| p.starts_with("graders/"))
        || Listing::read(&case.dir)
            .dirs
            .iter()
            .any(|d| d != "graders" && d.eq_ignore_ascii_case("graders"));
    let is_empty = matches!(case.graders_dir, GradersDir::Absent | GradersDir::Folder)
        && case.graders.is_empty()
        && none_listed
        && !misplaced;
    if !is_empty || !lacks_grader(case) {
        return Vec::new();
    }

    let outcome = case
        .setting("expected_outcome")
        .and_then(Value::as_str)
        .map(trim)
        .filter(|text| !text.is_empty());
    let criteria = match outcome {
        Some(outcome) => format!("The result matches this expected outcome:\n\n{outcome}"),
        None => "The result does everything that the prompt asks for.".to_string(),
    };
    let content = format!(
        "---\n# PLACEHOLDER added by aigent. Replace it with graders that check specific facts.\n\
         type: llm\n---\n\n{criteria}\n"
    );

    let mut after = case.clone();
    let path = case.dir.join(PLACEHOLDER_NAME);
    after
        .graders
        .push(CaseFile::from_markdown(&path, content.clone()));
    if lacks_grader(&after) || adds_error(case, &after) {
        return Vec::new();
    }
    let what = "added a placeholder grader, to be replaced with specific ones";
    vec![Change::create(PLACEHOLDER_NAME, what, content, false)]
}
