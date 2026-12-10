//! Trigger eval sets: the JSON query lists used by skill-creator's
//! `run_eval.py` and `run_loop.py`.
//!
//! An eval set is a JSON array of `{"query": string, "should_trigger": boolean}`
//! objects. It can be run directly with [`run_eval_set`], merged into a skill's
//! `tests.yml` with [`import_eval_set`], or written from one with
//! [`export_eval_set`]. Both formats are read into the same query type, so the
//! runner does not know which file a query came from.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

use crate::errors::{AigentError, Result};
use crate::fs_util::is_regular_file;
use crate::parser::{exceeds_size_limit, read_file_checked, read_properties};
use crate::test_runner::{
    fixture_path, parse_queries, read_queries, render_fixture, run_queries, MatchStrength,
    TestSuiteResult, TriggerQuery,
};

/// One entry of a skill-creator trigger eval set.
///
/// Keys other than these two are ignored, as skill-creator's scripts do.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct EvalSetEntry {
    /// The user prompt.
    query: String,
    /// Whether the prompt should make the model use the skill.
    should_trigger: bool,
}

impl From<EvalSetEntry> for TriggerQuery {
    fn from(entry: EvalSetEntry) -> Self {
        TriggerQuery {
            input: entry.query,
            should_match: entry.should_trigger,
            min_score: None,
            strength: None,
        }
    }
}

/// Outcome of merging an eval set into `tests.yml`.
#[derive(Debug)]
pub struct ImportResult {
    /// Path of the `tests.yml` file.
    pub path: PathBuf,
    /// Whether `tests.yml` did not exist and was created.
    pub created: bool,
    /// Number of queries added.
    pub added: usize,
    /// Number of queries skipped because `tests.yml` already has the same text
    /// with the same expectation.
    pub already_present: usize,
    /// Queries skipped because `tests.yml` has the same text with the opposite
    /// expectation. The existing entry is kept.
    pub conflicts: Vec<ImportConflict>,
    /// Whether `tests.yml` had to be rewritten as a whole, which loses its
    /// comments and formatting. False when the new queries were added as text.
    pub rewritten: bool,
}

/// A query whose expectation in the eval set differs from the one kept in
/// `tests.yml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportConflict {
    /// The query text.
    pub input: String,
    /// The expectation that was kept. The eval set has the opposite one.
    pub kept_should_match: bool,
}

/// Outcome of writing `tests.yml` out as an eval set.
#[derive(Debug)]
pub struct ExportResult {
    /// Number of queries written.
    pub exported: usize,
    /// Queries whose score constraints have no equivalent in an eval set and
    /// were dropped.
    pub dropped: Vec<DroppedConstraint>,
}

/// Score constraints of one query that an eval set cannot hold.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedConstraint {
    /// The query text.
    pub input: String,
    /// The dropped `min_score`, if the query had one.
    pub min_score: Option<f64>,
    /// The dropped `strength`, if the query had one.
    pub strength: Option<MatchStrength>,
}

/// Run a skill-creator trigger eval set against a skill.
///
/// The queries run through the same lexical probe as `tests.yml` queries;
/// `tests.yml` is neither read nor needed.
///
/// # Errors
///
/// Returns an error if the eval set cannot be read or parsed, or if the skill
/// directory is invalid.
pub fn run_eval_set(skill_dir: &Path, eval_set: &Path) -> Result<TestSuiteResult> {
    run_queries(skill_dir, &read_eval_set(eval_set)?)
}

/// Merge a skill-creator trigger eval set into a skill's `tests.yml`.
///
/// Creates `tests.yml` if it is missing. A query already present (same text) is
/// not added again; if its expectation differs, the existing entry is kept and
/// the query is reported in [`ImportResult::conflicts`].
///
/// New queries are added as text after the existing ones, so comments, key
/// order and quoting stay as they were. Where that is not possible (for
/// example, `queries` is written in flow style), the file is rewritten: every
/// value is kept, comments and formatting are not, and
/// [`ImportResult::rewritten`] is set. Nothing is written if there is nothing
/// to add.
///
/// # Errors
///
/// Returns an error if the eval set, `SKILL.md` or an existing `tests.yml`
/// cannot be read or parsed, or if `tests.yml` is not a regular file or cannot
/// be written. Also returns an error, and leaves `tests.yml` as it was, if the
/// result would be one that aigent refuses to read, such as a file over 1 MiB.
pub fn import_eval_set(skill_dir: &Path, eval_set: &Path) -> Result<ImportResult> {
    let imported = read_eval_set(eval_set)?;
    let props = read_properties(skill_dir)?;

    let path = fixture_path(skill_dir);
    let content = if path.symlink_metadata().is_ok() {
        if !is_regular_file(&path) {
            return Err(AigentError::Parse {
                message: format!("not a regular file: {}", path.display()),
            });
        }
        Some(read_file_checked(&path)?)
    } else {
        None
    };
    let existing = content.as_deref().map(parse_queries).transpose()?;

    let mut result = ImportResult {
        path,
        created: false,
        added: 0,
        already_present: 0,
        conflicts: Vec::new(),
        rewritten: false,
    };
    let new = merge(&existing.unwrap_or_default(), imported, &mut result);
    if new.is_empty() {
        return Ok(result);
    }
    result.added = new.len();

    match content {
        Some(content) => {
            let (updated, rewritten) = append_queries(&content, &new)?;
            check_readable(&result.path, &updated)?;
            parse_queries(&updated)?;
            std::fs::write(&result.path, updated)?;
            result.rewritten = rewritten;
        }
        None => {
            let fixture = render_fixture(&props.name, &new)?;
            check_readable(&result.path, &fixture)?;
            parse_queries(&fixture)?;
            write_new(&result.path, &fixture)?;
            result.created = true;
        }
    }
    Ok(result)
}

/// Write a skill's `tests.yml` out as a skill-creator trigger eval set.
///
/// `min_score` and `strength` have no equivalent in an eval set; the queries
/// that lose them are listed in [`ExportResult::dropped`].
///
/// # Errors
///
/// Returns [`AigentError::AlreadyExists`] if `eval_set` exists and `overwrite`
/// is false, and other errors if `tests.yml` cannot be read or parsed, the eval
/// set cannot be written, or it would be over the 1 MiB that aigent reads. An
/// existing file is left as it was in all these cases but a failed write.
pub fn export_eval_set(skill_dir: &Path, eval_set: &Path, overwrite: bool) -> Result<ExportResult> {
    let queries = read_queries(skill_dir)?;

    let mut dropped = Vec::new();
    let mut entries = Vec::with_capacity(queries.len());
    for query in queries {
        if query.min_score.is_some() || query.strength.is_some() {
            dropped.push(DroppedConstraint {
                input: query.input.clone(),
                min_score: query.min_score,
                strength: query.strength,
            });
        }
        entries.push(EvalSetEntry {
            query: query.input,
            should_trigger: query.should_match,
        });
    }

    let mut json = serde_json::to_string_pretty(&entries).map_err(|e| AigentError::Parse {
        message: format!("failed to write eval set: {e}"),
    })?;
    json.push('\n');
    check_readable(eval_set, &json)?;

    if overwrite {
        std::fs::write(eval_set, json)?;
    } else {
        write_new(eval_set, &json)?;
    }
    Ok(ExportResult {
        exported: entries.len(),
        dropped,
    })
}

/// Read a trigger eval set file.
pub(crate) fn read_eval_set(path: &Path) -> Result<Vec<TriggerQuery>> {
    let content = read_file_checked(path)?;
    let entries: Vec<EvalSetEntry> =
        serde_json::from_str(&content).map_err(|e| AigentError::Parse {
            message: format!(
                "invalid eval set {}: {e}; expected a JSON array of \
                 {{\"query\": string, \"should_trigger\": boolean}} objects",
                path.display()
            ),
        })?;
    Ok(entries.into_iter().map(TriggerQuery::from).collect())
}

/// Return the imported queries that are not in `existing`, counting duplicates
/// and recording conflicts in `result`.
///
/// Repeats inside the imported set are treated the same way: the first one wins.
fn merge(
    existing: &[TriggerQuery],
    imported: Vec<TriggerQuery>,
    result: &mut ImportResult,
) -> Vec<TriggerQuery> {
    let mut new: Vec<TriggerQuery> = Vec::new();
    for query in imported {
        match existing.iter().chain(&new).find(|q| q.input == query.input) {
            None => new.push(query),
            Some(kept) if kept.should_match == query.should_match => result.already_present += 1,
            Some(kept) => result.conflicts.push(ImportConflict {
                kept_should_match: kept.should_match,
                input: query.input,
            }),
        }
    }
    new
}

/// Refuse content that [`read_file_checked`] would not read back.
fn check_readable(path: &Path, content: &str) -> Result<()> {
    if exceeds_size_limit(content.len() as u64) {
        return Err(AigentError::Parse {
            message: format!(
                "not written, because it would exceed the 1 MiB size limit: {}",
                path.display()
            ),
        });
    }
    Ok(())
}

/// Create a file, failing with `AlreadyExists` if the path is taken.
fn write_new(path: &Path, content: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => AigentError::AlreadyExists {
                path: path.to_path_buf(),
            },
            _ => AigentError::Io(e),
        })?;
    file.write_all(content.as_bytes())?;
    Ok(())
}

/// Add queries to the content of a `tests.yml` file.
///
/// Returns the new content and whether the file was rewritten as a whole. The
/// text edit is used only if it parses to exactly the old document plus the new
/// queries, so an unusual layout costs comments, never data.
fn append_queries(content: &str, new: &[TriggerQuery]) -> Result<(String, bool)> {
    let mut expected: Value = serde_yaml_ng::from_str(content)?;
    let items = serde_yaml_ng::to_value(new)?;
    match (expected.get_mut("queries"), items) {
        (Some(Value::Sequence(queries)), Value::Sequence(items)) => queries.extend(items),
        _ => {
            return Err(AigentError::Parse {
                message: "invalid tests.yml: queries is not a plain list".to_string(),
            })
        }
    }

    if let Some(text) = append_text(content, new)? {
        if serde_yaml_ng::from_str::<Value>(&text).is_ok_and(|value| value == expected) {
            return Ok((text, false));
        }
    }
    Ok((serde_yaml_ng::to_string(&expected)?, true))
}

/// Insert queries as text at the end of the top-level `queries` block list,
/// matching its indentation and line endings.
///
/// Returns `None` if there is no such block list to extend.
fn append_text(content: &str, new: &[TriggerQuery]) -> Result<Option<String>> {
    let mut in_block = false;
    let mut indent = None;
    let mut insert_at = 0;
    let mut offset = 0;
    for line in content.split_inclusive('\n') {
        offset += line.len();
        if !in_block {
            in_block = line.starts_with("queries:");
            continue;
        }
        // Blank lines and comments at the margin do not end the list, but new
        // queries go before them if nothing else of the list follows.
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with([' ', '-']) {
            break;
        }
        if indent.is_none() && line.trim_start().starts_with('-') {
            indent = Some(&line[..line.len() - line.trim_start().len()]);
        }
        insert_at = offset;
    }
    let Some(indent) = indent else {
        return Ok(None);
    };

    let newline = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (before, after) = content.split_at(insert_at);
    let mut text = before.to_string();
    if !text.ends_with('\n') {
        text.push_str(newline);
    }
    for line in serde_yaml_ng::to_string(new)?.lines() {
        if !line.is_empty() {
            text.push_str(indent);
            text.push_str(line);
        }
        text.push_str(newline);
    }
    text.push_str(after);
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    const SKILL: &str = "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n";

    fn make_skill(tests_yml: Option<&str>) -> (tempfile::TempDir, PathBuf) {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("my-skill");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), SKILL).unwrap();
        if let Some(content) = tests_yml {
            fs::write(dir.join("tests.yml"), content).unwrap();
        }
        (parent, dir)
    }

    fn write_set(dir: &Path, json: &str) -> PathBuf {
        let path = dir.join("set.json");
        fs::write(&path, json).unwrap();
        path
    }

    fn query(input: &str, should_match: bool) -> TriggerQuery {
        TriggerQuery {
            input: input.to_string(),
            should_match,
            min_score: None,
            strength: None,
        }
    }

    // ── reading ──────────────────────────────────────────────────────

    #[test]
    fn read_ignores_extra_keys() {
        let dir = tempdir().unwrap();
        let path = write_set(
            dir.path(),
            r#"[{"query": "a", "should_trigger": true, "note": "x"}]"#,
        );
        assert_eq!(read_eval_set(&path).unwrap(), vec![query("a", true)]);
    }

    #[test]
    fn read_rejects_other_shapes() {
        let dir = tempdir().unwrap();
        for json in [
            r#"{"results": []}"#,
            r#"[{"query": "a"}]"#,
            r#"[{"query": "a", "should_trigger": "yes"}]"#,
            "not json",
        ] {
            let path = write_set(dir.path(), json);
            let message = read_eval_set(&path).unwrap_err().to_string();
            assert!(
                message.contains("invalid eval set") && message.contains("should_trigger"),
                "{json}: {message}"
            );
        }
    }

    // ── run ──────────────────────────────────────────────────────────

    #[test]
    fn run_eval_set_needs_no_tests_yml() {
        let (parent, dir) = make_skill(None);
        let set = write_set(
            parent.path(),
            r#"[{"query": "process PDF files", "should_trigger": true},
                {"query": "deploy kubernetes", "should_trigger": false}]"#,
        );
        let result = run_eval_set(&dir, &set).unwrap();
        assert_eq!((result.passed, result.failed), (2, 0));
        assert!(!dir.join("tests.yml").exists());
    }

    // ── import ───────────────────────────────────────────────────────

    #[test]
    fn import_creates_missing_tests_yml() {
        let (parent, dir) = make_skill(None);
        let set = write_set(
            parent.path(),
            r#"[{"query": "process PDF files", "should_trigger": true}]"#,
        );
        let result = import_eval_set(&dir, &set).unwrap();
        assert!(result.created);
        assert_eq!(result.added, 1);
        assert_eq!(
            read_queries(&dir).unwrap(),
            vec![query("process PDF files", true)]
        );
    }

    #[test]
    fn import_skips_duplicates_and_keeps_existing_on_conflict() {
        let original =
            "queries:\n- input: same\n  should_match: true\n- input: differs\n  should_match: true\n  min_score: 0.5\n";
        let (parent, dir) = make_skill(Some(original));
        let set = write_set(
            parent.path(),
            r#"[{"query": "same", "should_trigger": true},
                {"query": "differs", "should_trigger": false},
                {"query": "new", "should_trigger": false},
                {"query": "new", "should_trigger": false}]"#,
        );
        let result = import_eval_set(&dir, &set).unwrap();
        assert_eq!(result.added, 1);
        assert_eq!(result.already_present, 2);
        assert_eq!(
            result.conflicts,
            vec![ImportConflict {
                input: "differs".into(),
                kept_should_match: true,
            }]
        );
        assert_eq!(
            fs::read_to_string(dir.join("tests.yml")).unwrap(),
            format!("{original}- input: new\n  should_match: false\n")
        );
    }

    #[test]
    fn import_does_not_touch_the_file_when_nothing_is_new() {
        let original = "queries: [{input: same, should_match: true}] # flow\n";
        let (parent, dir) = make_skill(Some(original));
        let set = write_set(
            parent.path(),
            r#"[{"query": "same", "should_trigger": true}]"#,
        );
        let result = import_eval_set(&dir, &set).unwrap();
        assert_eq!((result.added, result.rewritten), (0, false));
        assert_eq!(fs::read_to_string(dir.join("tests.yml")).unwrap(), original);
    }

    #[test]
    fn import_rejects_invalid_tests_yml_without_writing() {
        let original = "queries: 3\n";
        let (parent, dir) = make_skill(Some(original));
        let set = write_set(parent.path(), r#"[{"query": "a", "should_trigger": true}]"#);
        assert!(import_eval_set(&dir, &set).is_err());
        assert_eq!(fs::read_to_string(dir.join("tests.yml")).unwrap(), original);
    }

    #[test]
    fn import_needs_a_skill() {
        let dir = tempdir().unwrap();
        let set = write_set(dir.path(), r#"[{"query": "a", "should_trigger": true}]"#);
        assert!(import_eval_set(dir.path(), &set).is_err());
        assert!(!dir.path().join("tests.yml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn import_refuses_symlinked_tests_yml() {
        let (parent, dir) = make_skill(None);
        let target = parent.path().join("elsewhere.yml");
        fs::write(&target, "queries: []\n").unwrap();
        std::os::unix::fs::symlink(&target, dir.join("tests.yml")).unwrap();
        let set = write_set(parent.path(), r#"[{"query": "a", "should_trigger": true}]"#);
        assert!(import_eval_set(&dir, &set).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "queries: []\n");
    }

    /// An eval set that is below the limit, with queries of 100 bytes.
    fn large_set(dir: &Path, prefix: &str) -> PathBuf {
        let entries: Vec<EvalSetEntry> = (0..7000)
            .map(|i| EvalSetEntry {
                query: format!("{prefix}{i:0>99}"),
                should_trigger: true,
            })
            .collect();
        write_set(dir, &serde_json::to_string(&entries).unwrap())
    }

    #[test]
    fn import_does_not_write_a_file_too_large_to_read() {
        let (parent, dir) = make_skill(None);
        let path = dir.join("tests.yml");
        import_eval_set(&dir, &large_set(parent.path(), "a")).unwrap();
        let before = fs::read(&path).unwrap();

        let error = import_eval_set(&dir, &large_set(parent.path(), "b")).unwrap_err();
        assert!(error.to_string().contains("1 MiB"), "{error}");
        assert!(fs::read(&path).unwrap() == before, "the file was changed");
        assert_eq!(read_queries(&dir).unwrap().len(), 7000);
    }

    #[test]
    fn import_does_not_create_a_file_too_large_to_read() {
        let (parent, dir) = make_skill(None);
        // YAML indents each line of a text.
        let lines = r"x\n".repeat(250_000);
        let json = format!(r#"[{{"query": "{lines}", "should_trigger": true}}]"#);
        let set = write_set(parent.path(), &json);
        assert!(!exceeds_size_limit(fs::metadata(&set).unwrap().len()));
        let error = import_eval_set(&dir, &set).unwrap_err();
        assert!(error.to_string().contains("1 MiB"), "{error}");
        assert!(!dir.join("tests.yml").exists());
    }

    // ── appending to tests.yml ───────────────────────────────────────

    #[test]
    fn append_keeps_comments_indentation_and_later_keys() {
        let content = "# header\nqueries:\n  # positives\n  - should_match: true # why\n    input: 'a'\n\n# about owner\nowner: me\n";
        let (text, rewritten) = append_queries(content, &[query("b: c", false)]).unwrap();
        assert!(!rewritten);
        assert_eq!(
            text,
            "# header\nqueries:\n  # positives\n  - should_match: true # why\n    input: 'a'\n  - input: 'b: c'\n    should_match: false\n\n# about owner\nowner: me\n"
        );
    }

    #[test]
    fn append_handles_missing_final_newline() {
        let content = "queries:\n- input: a\n  should_match: true";
        let (text, rewritten) = append_queries(content, &[query("b", true)]).unwrap();
        assert!(!rewritten);
        assert_eq!(
            text,
            format!("{content}\n- input: b\n  should_match: true\n")
        );
    }

    #[test]
    fn append_keeps_crlf_line_endings() {
        let content = "queries:\r\n  - input: a\r\n    should_match: true\r\n";
        let (text, rewritten) = append_queries(content, &[query("b\n\nc", true)]).unwrap();
        assert!(!rewritten);
        assert!(text.starts_with(content));
        assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
        assert_eq!(parse_queries(&text).unwrap()[1].input, "b\n\nc");
    }

    #[test]
    fn append_rewrites_flow_style_without_losing_values() {
        let content =
            "owner: me\nqueries: [{input: a, should_match: true, min_score: 0.5, note: keep}]\n";
        let (text, rewritten) = append_queries(content, &[query("b", false)]).unwrap();
        assert!(rewritten);
        assert!(text.contains("owner: me"));
        assert!(text.contains("note: keep"));
        let queries = parse_queries(&text).unwrap();
        assert_eq!(queries.len(), 2);
        assert_eq!(queries[0].min_score, Some(0.5));
        assert_eq!(queries[1], query("b", false));
    }

    #[test]
    fn append_round_trips_awkward_strings() {
        let new: Vec<_> = [
            "",
            " padded ",
            "true",
            "007",
            "# not a comment",
            "- dash",
            "a: b",
            "it's \"quoted\"",
            "line one\nline two\n",
            "\n  indented\n\nlast",
            "tab\there",
            "zażółć — ✓",
            "@at `tick`",
            "---",
        ]
        .iter()
        .map(|s| query(s, true))
        .collect();
        for content in [
            "queries:\n  - input: x\n    should_match: true\n",
            "queries:\n- input: x\n  should_match: true\nowner: me\n",
            "queries: []\n",
        ] {
            let (text, _) = append_queries(content, &new).unwrap();
            let queries = parse_queries(&text).unwrap();
            assert_eq!(queries[queries.len() - new.len()..], new[..], "{text}");
        }
    }

    #[test]
    fn append_rejects_a_list_it_cannot_extend() {
        let content = "queries: !custom\n- input: a\n  should_match: true\n";
        assert!(append_queries(content, &[query("b", true)]).is_err());
    }

    // ── export ───────────────────────────────────────────────────────

    #[test]
    fn export_writes_the_skill_creator_shape_and_lists_dropped_constraints() {
        let (parent, dir) = make_skill(Some(
            "queries:\n- input: a\n  should_match: true\n  strength: weak\n- input: b\n  should_match: false\n- input: c\n  should_match: true\n  min_score: 0.5\n",
        ));
        let path = parent.path().join("out.json");
        let result = export_eval_set(&dir, &path, false).unwrap();
        assert_eq!(result.exported, 3);
        assert_eq!(
            result.dropped,
            vec![
                DroppedConstraint {
                    input: "a".into(),
                    min_score: None,
                    strength: Some(MatchStrength::Weak),
                },
                DroppedConstraint {
                    input: "c".into(),
                    min_score: Some(0.5),
                    strength: None,
                },
            ]
        );
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                {"query": "a", "should_trigger": true},
                {"query": "b", "should_trigger": false},
                {"query": "c", "should_trigger": true},
            ])
        );
    }

    #[test]
    fn export_does_not_write_a_file_too_large_to_read() {
        // Pretty JSON takes more room than YAML.
        let item = "- input: a\n  should_match: true\n";
        let (parent, dir) = make_skill(Some(&format!("queries:\n{}", item.repeat(20_000))));
        let existing = write_set(parent.path(), "keep");
        let missing = parent.path().join("missing.json");
        for (path, overwrite) in [(&existing, true), (&missing, false)] {
            let error = export_eval_set(&dir, path, overwrite).unwrap_err();
            assert!(error.to_string().contains("1 MiB"), "{error}");
        }
        assert_eq!(fs::read_to_string(&existing).unwrap(), "keep");
        assert!(!missing.exists());
    }

    #[test]
    fn export_overwrites_only_when_told_to() {
        let (parent, dir) = make_skill(Some("queries:\n- input: a\n  should_match: true\n"));
        let path = write_set(parent.path(), "keep");
        assert!(matches!(
            export_eval_set(&dir, &path, false),
            Err(AigentError::AlreadyExists { .. })
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
        export_eval_set(&dir, &path, true).unwrap();
        assert_eq!(read_eval_set(&path).unwrap(), vec![query("a", true)]);
    }
}
