//! Auto-fix application for fixable diagnostics.
//!
//! Reads a SKILL.md file, applies fixes for diagnostics that have
//! suggestions, and writes the result back. Currently supports fixing
//! frontmatter fields only (name and description).
//!
//! A fix is computed from the parsed value and written with
//! [`crate::frontmatter::replace_field`], which changes that value only and
//! checks its own result. A field that cannot be edited that way is an error.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::Value;
use unicode_normalization::UnicodeNormalization;

use crate::diagnostics::{Diagnostic, E002, E003, E006, E012};
use crate::errors::Result;
use crate::frontmatter::replace_field;
use crate::parser::{find_skill_md, parse_frontmatter, read_file_checked};

/// Longest name the specification allows, in characters.
const MAX_NAME_CHARS: usize = 64;

/// Regex for matching XML/HTML tags.
static TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<[a-zA-Z/][^>]*>").expect("tag regex must compile"));

/// Apply automatic fixes to a SKILL.md file based on diagnostics.
///
/// Only fixes diagnostics that have a suggestion and are in the fixable
/// set (E002, E003, E006, E012). Returns the number of fixes applied.
/// The file is replaced as a whole, through a temporary file, and only if it
/// still holds the text that was read.
///
/// # Errors
///
/// Returns `AigentError::Io` if the file cannot be read or written.
/// Returns `AigentError::Parse` if the file cannot be parsed, or if a field to
/// fix is written in a form that cannot be edited safely; nothing is written then.
pub fn apply_fixes(dir: &Path, diagnostics: &[Diagnostic]) -> Result<usize> {
    let path = find_skill_md(dir).ok_or_else(|| crate::errors::AigentError::Parse {
        message: "SKILL.md not found".to_string(),
    })?;

    let content = read_file_checked(&path)?;
    let (modified, fix_count) = fix_content(&content, diagnostics)?;

    if fix_count > 0 && modified != content {
        crate::fs_util::rewrite_regular_file(&path, &content, &modified)?;
    }

    Ok(fix_count)
}

/// Apply automatic fixes to `SKILL.md` text, without touching any file.
///
/// The text form of [`apply_fixes`]. Returns the new text and the number of
/// fixes applied. The new text differs from the old one in the values of
/// `name` and `description` only.
///
/// # Errors
///
/// Returns an error if there is something to fix and the frontmatter cannot be
/// parsed, or the field is written in a form that cannot be edited safely (an
/// anchor, a tag, a flow mapping).
pub fn fix_content(content: &str, diagnostics: &[Diagnostic]) -> Result<(String, usize)> {
    let fixable = |code: &str| {
        diagnostics
            .iter()
            .any(|d| d.code == code && d.suggestion.is_some())
    };
    let lowercase = diagnostics.iter().any(|d| {
        d.code == E003
            && d.suggestion
                .as_deref()
                .is_some_and(|s| s.starts_with("Use lowercase:"))
    });
    let (truncate, collapse, strip_tags) = (fixable(E002), fixable(E006), fixable(E012));
    if !(lowercase || truncate || collapse || strip_tags) {
        return Ok((content.to_string(), 0));
    }

    let (map, _) = parse_frontmatter(content)?;
    let mut modified = content.to_string();
    let mut fix_count = 0;

    // The name is computed once, from the parsed value, with every fix in an
    // order in which none undoes another, and written once.
    if let Some(Value::String(name)) = map.get("name") {
        let mut fixed: String = name.nfkc().collect();
        let mut steps = 0;
        let mut step = |fixed: &mut String, new: String| {
            if new != *fixed {
                *fixed = new;
                steps += 1;
            }
        };
        if lowercase {
            let lowered = fixed.to_lowercase();
            step(&mut fixed, lowered);
        }
        if collapse {
            let collapsed = collapse_hyphens(&fixed);
            step(&mut fixed, collapsed);
        }
        if truncate {
            let truncated = truncate_name(&fixed);
            step(&mut fixed, truncated);
        }
        if steps > 0 && !fixed.is_empty() {
            modified = replace_field(&modified, "name", &fixed)?;
            fix_count += steps;
        }
    }

    if strip_tags {
        if let Some(Value::String(description)) = map.get("description") {
            let cleaned = strip_tags_from(description);
            if cleaned != *description && !cleaned.is_empty() {
                modified = replace_field(&modified, "description", &cleaned)?;
                fix_count += 1;
            }
        }
    }

    Ok((modified, fix_count))
}

/// Replace each run of hyphens with one hyphen.
fn collapse_hyphens(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c != '-' || !out.ends_with('-') {
            out.push(c);
        }
    }
    out
}

/// Cut a name to the allowed length, at a hyphen if it has one to cut at.
fn truncate_name(name: &str) -> String {
    if name.chars().count() <= MAX_NAME_CHARS {
        return name.to_string();
    }
    let cut: String = name.chars().take(MAX_NAME_CHARS).collect();
    match cut.rfind('-') {
        // A hyphen at the start is no place to cut: nothing would be left.
        Some(pos) if pos > 0 => cut[..pos].to_string(),
        _ => cut,
    }
}

/// Remove XML/HTML tags, also those that only appear once others are gone.
fn strip_tags_from(description: &str) -> String {
    let mut text = description.to_string();
    loop {
        let cleaned = TAG_RE.replace_all(&text, "").into_owned();
        if cleaned == text {
            return text.trim().to_string();
        }
        text = cleaned;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Severity;
    use std::fs;
    use tempfile::tempdir;

    /// Create a skill dir with content, return (TempDir, PathBuf).
    fn make_skill_dir(name: &str, content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let parent = tempdir().unwrap();
        let dir = parent.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), content).unwrap();
        (parent, dir)
    }

    fn diag(code: &'static str, suggestion: &str) -> Diagnostic {
        Diagnostic::new(Severity::Error, code, "message").with_suggestion(suggestion)
    }

    /// Every fixable diagnostic, as the validator gives them for a bad name.
    fn name_diags() -> Vec<Diagnostic> {
        vec![
            diag(E002, "Truncate to: 'x'"),
            diag(E003, "Use lowercase: 'x'"),
            diag(E006, "Remove consecutive hyphens: 'x'"),
        ]
    }

    fn fixed_name(content: &str) -> (String, usize) {
        let (fixed, count) = fix_content(content, &name_diags()).unwrap();
        let (map, _) = parse_frontmatter(&fixed).unwrap();
        (map["name"].as_str().unwrap().to_string(), count)
    }

    #[test]
    fn name_fixes_do_not_undo_each_other() {
        let content = "---\nname: My--Skill\ndescription: d\n---\n";
        let (fixed, count) =
            fix_content(content, &[name_diags().remove(1), name_diags().remove(2)]).unwrap();
        assert_eq!(fixed, "---\nname: my-skill\ndescription: d\n---\n");
        assert_eq!(count, 2);

        // Truncation is the last step: collapsing hyphens cannot undo it.
        let long = format!(
            "---\nname: Abc--{}-tail\ndescription: d\n---\n",
            "b".repeat(62)
        );
        let (name, count) = fixed_name(&long);
        assert_eq!(name, "abc");
        assert_eq!(count, 3);
    }

    #[test]
    fn truncation_never_leaves_an_empty_name() {
        let content = format!("---\nname: -{}\ndescription: d\n---\n", "a".repeat(70));
        let (name, _) = fixed_name(&content);
        assert_eq!(name, format!("-{}", "a".repeat(63)));
    }

    #[test]
    fn name_text_is_not_expanded_as_a_pattern() {
        let content = "---\nname: pay--$name-x\ndescription: d\n---\n";
        assert_eq!(fixed_name(content).0, "pay-$name-x");
    }

    #[test]
    fn only_the_value_changes() {
        let content = "---\r\nname: My--Skill   # Owner: Jane DOE\r\ndescription: d\r\n---\r\nname: Jane DOE wrote this\r\n";
        let (fixed, _) = fix_content(content, &name_diags()).unwrap();
        assert_eq!(fixed, content.replace("My--Skill", "my-skill"));
    }

    #[test]
    fn fixes_the_frontmatter_however_the_key_is_written() {
        for key in ["\"name\":", "name :", "'name':"] {
            let content =
                format!("---\n{key} Jane-DOE\ndescription: d\n---\nname: Jane DOE wrote this\n");
            let (fixed, count) = fix_content(&content, &name_diags()).unwrap();
            assert_eq!(fixed, content.replace("Jane-DOE", "jane-doe"), "{key}");
            assert_eq!(count, 1);
        }
    }

    #[test]
    fn tag_fix_leaves_the_body_and_valid_yaml() {
        let tags = [diag(E012, "Remove XML tags from description")];
        for (description, expected) in [
            ("<command> [args] runs a command", "[args] runs a command"),
            ("<tool> - does things with <files>", "- does things with"),
            ("A <b>bold</b> skill, <i>yes</i>", "A bold skill, yes"),
            ("\"quoted <b>text</b>\"", "quoted text"),
            (">-\n  folded <b>text</b>\n  goes on", "folded text goes on"),
            ("a <<b>b>c", "a c"),
        ] {
            let content = format!(
                "---\n\"description\": {description}\nname: a\n---\ndescription: <div class=x>\n"
            );
            let (fixed, count) = fix_content(&content, &tags).unwrap();
            assert_eq!(count, 1, "{description}");
            let (map, body) = parse_frontmatter(&fixed).unwrap();
            assert_eq!(map["description"].as_str(), Some(expected));
            assert_eq!(map["name"].as_str(), Some("a"));
            assert_eq!(body, "description: <div class=x>\n");
        }
    }

    #[test]
    fn a_description_of_tags_only_is_left_alone() {
        let content = "---\nname: a\ndescription: <b></b>\n---\n";
        let tags = [diag(E012, "Remove XML tags from description")];
        assert_eq!(
            fix_content(content, &tags).unwrap(),
            (content.to_string(), 0)
        );
    }

    #[test]
    fn a_field_that_cannot_be_edited_is_an_error() {
        for content in [
            "---\n{name: My-Skill, description: d}\n---\n",
            "---\nname: &n My-Skill\ndescription: d\n---\n",
        ] {
            assert!(fix_content(content, &name_diags()).is_err(), "{content}");
        }
        // Nothing to fix: the text is not even parsed.
        assert_eq!(fix_content("not a skill", &[]).unwrap().1, 0);
    }

    #[test]
    fn apply_fixes_writes_nothing_when_a_fix_is_refused() {
        let content = "---\n{name: My-Skill, description: d}\n---\n";
        let (_parent, dir) = make_skill_dir("my-skill", content);
        assert!(apply_fixes(&dir, &name_diags()).is_err());
        assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), content);
    }

    #[test]
    fn apply_fixes_e003_uppercase() {
        let (_parent, dir) = make_skill_dir(
            "myskill",
            "---\nname: MySkill\ndescription: A valid skill\n---\n",
        );
        let diags =
            vec![
                Diagnostic::new(Severity::Error, E003, "name contains uppercase characters")
                    .with_field("name")
                    .with_suggestion("Use lowercase: 'myskill'"),
            ];

        let count = apply_fixes(&dir, &diags).unwrap();
        assert_eq!(count, 1);

        let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(
            content.contains("name: myskill"),
            "name should be lowercased: {content}"
        );
    }

    #[test]
    fn apply_fixes_e002_truncate_name() {
        // Create a name longer than 64 characters with hyphens for truncation.
        let long_name = format!("a-{}-z", "b".repeat(62));
        let content = format!("---\nname: {long_name}\ndescription: A valid skill\n---\n");
        let (_parent, dir) = make_skill_dir("truncated", &content);
        let diags = vec![
            Diagnostic::new(Severity::Error, E002, "name exceeds 64 characters")
                .with_field("name")
                .with_suggestion("Truncate to: 'a'"),
        ];

        let count = apply_fixes(&dir, &diags).unwrap();
        assert_eq!(count, 1);

        let result = fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(
            result.contains("name: a"),
            "name should be truncated: {result}"
        );
    }

    #[test]
    fn apply_fixes_e006_consecutive_hyphens() {
        let (_parent, dir) =
            make_skill_dir("my-skill", "---\nname: my--skill\ndescription: desc\n---\n");
        let diags =
            vec![
                Diagnostic::new(Severity::Error, E006, "name contains consecutive hyphens")
                    .with_field("name")
                    .with_suggestion("Remove consecutive hyphens: 'my-skill'"),
            ];

        let count = apply_fixes(&dir, &diags).unwrap();
        assert_eq!(count, 1);

        let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(
            content.contains("name: my-skill"),
            "hyphens should be collapsed: {content}"
        );
    }

    #[test]
    fn apply_fixes_e012_xml_tags() {
        let (_parent, dir) = make_skill_dir(
            "test",
            "---\nname: test\ndescription: A <b>bold</b> skill\n---\n",
        );
        let diags =
            vec![
                Diagnostic::new(Severity::Error, E012, "description contains XML/HTML tags")
                    .with_field("description")
                    .with_suggestion("Remove XML tags from description"),
            ];

        let count = apply_fixes(&dir, &diags).unwrap();
        assert_eq!(count, 1);

        let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(
            content.contains("description: A bold skill"),
            "XML tags should be removed: {content}"
        );
    }

    #[test]
    fn apply_fixes_no_fixable_diagnostics() {
        let (_parent, dir) = make_skill_dir("test", "---\nname: test\ndescription: desc\n---\n");
        let diags = vec![
            Diagnostic::new(Severity::Error, E002, "name exceeds 64 characters").with_field("name"),
        ];
        // No suggestion → not fixable.
        let count = apply_fixes(&dir, &diags).unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn apply_fixes_returns_zero_for_empty_diags() {
        let (_parent, dir) = make_skill_dir("test", "---\nname: test\ndescription: desc\n---\n");
        let count = apply_fixes(&dir, &[]).unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn apply_fixes_missing_skill_md_returns_error() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("no-skill");
        fs::create_dir(&dir).unwrap();
        let result = apply_fixes(&dir, &[]);
        assert!(result.is_err(), "should fail if SKILL.md not found");
    }

    #[test]
    fn apply_fixes_duplicate_e003_counts_one() {
        // Defensive test: if two E003 diagnostics are provided for the same
        // field, the fixer should only count one actual change.
        let (_parent, dir) = make_skill_dir(
            "myskill",
            "---\nname: MySkill\ndescription: A valid skill\n---\n",
        );
        let diags = vec![
            Diagnostic::new(Severity::Error, E003, "name contains uppercase characters")
                .with_field("name")
                .with_suggestion("Use lowercase: 'myskill'"),
            Diagnostic::new(Severity::Error, E003, "name contains uppercase characters")
                .with_field("name")
                .with_suggestion("Use lowercase: 'myskill'"),
        ];

        let count = apply_fixes(&dir, &diags).unwrap();
        assert_eq!(count, 1, "only one actual change should be counted");

        let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(
            content.contains("name: myskill"),
            "name should be lowercased: {content}"
        );
    }
}
