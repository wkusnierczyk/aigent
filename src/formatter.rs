//! SKILL.md formatting: canonical key ordering, consistent quoting, and markdown cleanup.
//!
//! The formatter normalizes SKILL.md files without changing their semantic content,
//! and checks that by parsing its own result: see [`format_content`].
//! It is idempotent — running it twice produces no further changes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use serde_yaml_ng::Value;

use crate::errors::{AigentError, Result};
use crate::frontmatter::frontmatter_range;
use crate::parser::{find_skill_md, parse_frontmatter, read_file_checked};

/// Result of formatting a single skill.
#[derive(Debug)]
pub struct FormatResult {
    /// Whether the formatted content differs from the original.
    pub changed: bool,
    /// The formatted content (full SKILL.md file).
    pub content: String,
    /// The original content before formatting.
    pub original: String,
}

/// Generate a unified diff between the original and formatted content.
///
/// Returns an empty string if the content has not changed.
/// The `path` argument is used as the filename in diff headers.
#[must_use]
pub fn diff_skill(result: &FormatResult, path: &str) -> String {
    if !result.changed {
        return String::new();
    }
    diff_text(&result.original, &result.content, path, "formatted")
}

/// Generate a unified diff between two versions of a file's text.
///
/// Returns an empty string if they are the same. `path` names the file in the
/// headers, and `label` says what the new version is, as in `path (label)`.
#[must_use]
pub fn diff_text(original: &str, updated: &str, path: &str, label: &str) -> String {
    if original == updated {
        return String::new();
    }
    similar::TextDiff::from_lines(original, updated)
        .unified_diff()
        .header(path, &format!("{path} ({label})"))
        .to_string()
}

/// Canonical key ordering for YAML frontmatter.
///
/// Keys are emitted in this order. Keys not in this list are appended
/// alphabetically after the known keys.
const KEY_ORDER: &[&str] = &[
    "name",
    "description",
    "instructions",
    "compatibility",
    "context",
    "allowed-tools",
    "license",
    "metadata",
];

/// Format a SKILL.md file in place.
///
/// Returns a [`FormatResult`] indicating whether the file was changed
/// and containing the formatted content. The caller decides whether to
/// write the result back to disk.
///
/// # Errors
///
/// Returns an error if the SKILL.md file cannot be found or read,
/// if the frontmatter is malformed (no `---` delimiters, YAML that does not
/// parse), or if the file cannot be formatted without changing its content.
pub fn format_skill(dir: &Path) -> Result<FormatResult> {
    let path = find_skill_md(dir).ok_or_else(|| AigentError::Parse {
        message: "no SKILL.md found".into(),
    })?;
    let original = read_file_checked(&path)?;

    let content = format_content(&original)?;
    let changed = content != original;

    Ok(FormatResult {
        changed,
        content,
        original,
    })
}

/// Format SKILL.md content (for testing without filesystem access).
///
/// The result is checked before it is returned: it must parse to the same
/// frontmatter as the original, hold every frontmatter line of the original, and
/// have the same body after the body cleanup. Where reordering the keys or
/// removing trailing whitespace would break that (a value that continues at
/// column 0, a block scalar with trailing spaces), that step is left out.
///
/// # Errors
///
/// Returns an error if the content lacks valid `---` frontmatter delimiters, if
/// the frontmatter does not parse (it cannot be checked then), or if no form of
/// the result passes the check.
pub fn format_content(original: &str) -> Result<String> {
    // Line endings become LF: part of the cleanup, for the whole file.
    let content = original.replace("\r\n", "\n");

    // The same delimiters as the parser, so that both see the same body.
    let front = frontmatter_range(&content)?;
    let (map, body) = parse_frontmatter(&content)?;
    let yaml = &content[front.clone()];
    let body_start = content[front.end..]
        .find('\n')
        .map_or(content.len(), |n| front.end + n + 1);
    let formatted_body = format_body(&content[body_start..]);
    let expected_body = format_body(&body);

    for (reorder, trim) in [(true, true), (true, false), (false, true), (false, false)] {
        let Some(header) = format_frontmatter(yaml, reorder, trim, &map) else {
            continue;
        };
        let candidate = format!("---\n{header}\n---\n{formatted_body}");
        let same_skill = matches!(
            parse_frontmatter(&candidate),
            Ok((m, b)) if m == map && format_body(&b) == expected_body
        );
        if same_skill && same_lines(yaml, &header) {
            return Ok(candidate);
        }
    }
    Err(AigentError::Parse {
        message: "cannot format the file safely: the result would not have the same content".into(),
    })
}

/// Whether two texts have the same lines, whatever their order, blank lines and
/// trailing whitespace.
fn same_lines(a: &str, b: &str) -> bool {
    let sorted = |text: &str| {
        let mut lines: Vec<String> = text
            .lines()
            .map(|l| l.trim_end().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        lines.sort_unstable();
        lines
    };
    sorted(a) == sorted(b)
}

/// Format YAML frontmatter, with canonical key ordering if `reorder` is set and
/// without trailing whitespace if `trim` is set.
///
/// Preserves values exactly as-is (including multiline blocks, quoting,
/// and comments). Only reorders top-level keys. Returns `None` if the keys are
/// to be reordered and the text cannot be split into exactly the keys of `map`.
fn format_frontmatter(
    yaml: &str,
    reorder: bool,
    trim: bool,
    map: &HashMap<String, Value>,
) -> Option<String> {
    let clean = |lines: Vec<&str>| {
        let lines: Vec<&str> = if trim {
            lines.into_iter().map(str::trim_end).collect()
        } else {
            lines
        };
        lines.join("\n")
    };
    if !reorder {
        return Some(clean(yaml.lines().collect()));
    }

    let blocks = parse_yaml_blocks(yaml)?;
    let mut found: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            YamlBlock::Key { name, .. } => Some(name.as_str()),
            YamlBlock::Comment(_) => None,
        })
        .collect();
    let mut expected: Vec<&str> = map.keys().map(String::as_str).collect();
    found.sort_unstable();
    expected.sort_unstable();
    if found != expected {
        return None;
    }

    // Separate into known-order keys, unknown keys, and comments.
    let mut ordered: Vec<(usize, &YamlBlock)> = Vec::new();
    let mut unknown: Vec<&YamlBlock> = Vec::new();
    let mut header_comments: Vec<&YamlBlock> = Vec::new();
    let mut interleaved_comments: Vec<&YamlBlock> = Vec::new();
    let mut seen_key = false;

    for block in &blocks {
        match block {
            YamlBlock::Comment(_) => {
                if !seen_key {
                    // Comments before any key are header comments.
                    header_comments.push(block);
                } else {
                    // Comments between keys stay anchored (not attached to any key).
                    interleaved_comments.push(block);
                }
            }
            YamlBlock::Key { name, .. } => {
                seen_key = true;
                if let Some(pos) = KEY_ORDER.iter().position(|k| k == name) {
                    ordered.push((pos, block));
                } else {
                    unknown.push(block);
                }
            }
        }
    }

    // Sort known keys by canonical position.
    ordered.sort_by_key(|(pos, _)| *pos);

    // Sort unknown keys alphabetically.
    unknown.sort_by(|a, b| {
        let name_a = match a {
            YamlBlock::Key { name, .. } => name.as_str(),
            YamlBlock::Comment(_) => "",
        };
        let name_b = match b {
            YamlBlock::Key { name, .. } => name.as_str(),
            YamlBlock::Comment(_) => "",
        };
        name_a.cmp(name_b)
    });

    // Header comments first, then the known keys, then the interleaved comments
    // in their original order, then the unknown keys.
    fn text(block: &YamlBlock) -> &str {
        match block {
            YamlBlock::Key { raw, .. } => raw,
            YamlBlock::Comment(text) => text,
        }
    }
    let ordered: Vec<&YamlBlock> = ordered.into_iter().map(|(_, block)| block).collect();
    let lines = header_comments
        .iter()
        .chain(&ordered)
        .chain(&interleaved_comments)
        .chain(&unknown)
        .flat_map(|block| text(block).lines())
        .collect();

    Some(clean(lines))
}

/// A parsed YAML block — either a top-level key (with its continuation lines)
/// or a standalone comment.
#[derive(Debug)]
enum YamlBlock {
    /// A top-level key with its full raw text (key line + continuation lines).
    Key {
        /// The key name (e.g., "name", "description").
        name: String,
        /// The full raw text including continuation lines.
        raw: String,
    },
    /// A standalone comment line.
    Comment(String),
}

/// The name of the top-level key that `line` starts, without its quotes.
fn key_name(line: &str) -> Option<String> {
    let (key, _) = line.split_once(':')?;
    let key = key.trim();
    let unquoted = ['"', '\'']
        .iter()
        .find_map(|q| key.strip_prefix(*q)?.strip_suffix(*q))
        .unwrap_or(key);
    Some(unquoted.to_string())
}

/// Parse YAML text into blocks of top-level keys and comments.
///
/// A top-level key starts at column 0 with `key:` syntax. Continuation
/// lines start with whitespace (indented values, multiline scalars) or are
/// list items at column 0. A comment at column 0 belongs to the key above it
/// when such a line follows, and stands alone otherwise.
///
/// Returns `None` for text that is not a list of keys at column 0 (a
/// frontmatter indented as a whole, a line without a colon).
fn parse_yaml_blocks(yaml: &str) -> Option<Vec<YamlBlock>> {
    fn flush_comments(blocks: &mut Vec<YamlBlock>, pending: &mut Vec<String>) {
        blocks.extend(
            pending
                .drain(..)
                .filter(|line| !line.is_empty())
                .map(YamlBlock::Comment),
        );
    }
    fn flush_key(blocks: &mut Vec<YamlBlock>, key: Option<(String, Vec<String>)>) {
        if let Some((name, lines)) = key {
            blocks.push(YamlBlock::Key {
                name,
                raw: lines.join("\n"),
            });
        }
    }

    let mut blocks = Vec::new();
    let mut current_key: Option<(String, Vec<String>)> = None;
    // Comments at column 0, and blank lines among them, that may still turn
    // out to sit inside the value of the current key.
    let mut pending: Vec<String> = Vec::new();

    for line in yaml.lines() {
        if line.is_empty() {
            if !pending.is_empty() {
                pending.push(String::new());
            } else if let Some((_, ref mut lines)) = current_key {
                // Blank lines are continuation of current block.
                lines.push(String::new());
            }
            continue;
        }

        if line.starts_with('#') {
            pending.push(line.to_string());
            continue;
        }

        let list_item = line == "-" || line.starts_with("- ");
        if line.starts_with([' ', '\t']) || list_item {
            // Continuation of the current key, with the comments before it.
            let (_, lines) = current_key.as_mut()?;
            lines.append(&mut pending);
            lines.push(line.to_string());
            continue;
        }

        // New top-level key.
        flush_key(&mut blocks, current_key.take());
        flush_comments(&mut blocks, &mut pending);
        current_key = Some((key_name(line)?, vec![line.to_string()]));
    }

    flush_key(&mut blocks, current_key);
    flush_comments(&mut blocks, &mut pending);
    Some(blocks)
}

/// The character and length of the code fence that `line` opens, if any.
fn fence_start(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.chars().take_while(|c| *c == mark).count();
    // A backtick fence cannot have a backtick in its info string.
    let info_ok = mark != '`' || !rest[len..].contains('`');
    (indent <= 3 && len >= 3 && info_ok).then_some((mark, len))
}

/// Whether `line` closes a code fence opened with `len` times `mark`.
fn fence_end(line: &str, mark: char, len: usize) -> bool {
    let rest = line.trim_start_matches(' ');
    let run = rest.chars().take_while(|c| *c == mark).count();
    line.len() - rest.len() <= 3 && run >= len && rest[run..].trim().is_empty()
}

/// Format the markdown body.
///
/// Normalizations, none of them inside a fenced code block:
/// - Remove trailing whitespace from each line, except that two or more
///   trailing spaces after text (a hard line break) become exactly two.
/// - Ensure file ends with exactly one newline.
/// - Collapse 3+ consecutive blank lines into 2.
fn format_body(body: &str) -> String {
    if body.is_empty() {
        return String::from("\n");
    }

    // Each line with whether it is kept as it is (a fenced code block).
    let mut result: Vec<(Cow<str>, bool)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut blank_count = 0;

    for line in body.lines() {
        if let Some((mark, len)) = fence {
            if fence_end(line, mark, len) {
                fence = None;
            }
            result.push((line.into(), true));
            continue;
        }
        fence = fence_start(line);
        if fence.is_some() {
            blank_count = 0;
            result.push((line.into(), true));
            continue;
        }

        let text = line.trim_end();
        if text.is_empty() {
            // Collapse consecutive blank lines (max 2).
            blank_count += 1;
            if blank_count <= 2 {
                result.push(("".into(), false));
            }
        } else {
            blank_count = 0;
            // Built from the text: what was trimmed may be other whitespace.
            let kept = if line.ends_with("  ") {
                format!("{text}  ").into()
            } else {
                text.into()
            };
            result.push((kept, false));
        }
    }

    // Remove trailing blank lines.
    while result.last().is_some_and(|(l, kept)| l.is_empty() && !kept) {
        result.pop();
    }

    // End with exactly one newline.
    let lines: Vec<Cow<str>> = result.into_iter().map(|(line, _)| line).collect();
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_reorders_keys_canonically() {
        let input = "---\nmetadata:\n  version: '1.0'\nname: my-skill\ndescription: Does things\n---\nBody.\n";
        let result = format_content(input).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        // name should come before metadata.
        let name_pos = lines.iter().position(|l| l.starts_with("name:")).unwrap();
        let meta_pos = lines
            .iter()
            .position(|l| l.starts_with("metadata:"))
            .unwrap();
        assert!(
            name_pos < meta_pos,
            "name (pos {name_pos}) should come before metadata (pos {meta_pos})"
        );
    }

    #[test]
    fn format_preserves_values() {
        let input = "---\nname: my-skill\ndescription: >-\n  A multiline description\n  that spans two lines\n---\nBody.\n";
        let result = format_content(input).unwrap();
        assert!(result.contains("description: >-"));
        assert!(result.contains("A multiline description"));
        assert!(result.contains("that spans two lines"));
    }

    #[test]
    fn format_is_idempotent() {
        let input = "---\nname: my-skill\ndescription: Does things\ncompatibility: claude-code\nmetadata:\n  version: '1.0'\n---\nBody text here.\n";
        let first = format_content(input).unwrap();
        let second = format_content(&first).unwrap();
        assert_eq!(first, second, "formatting should be idempotent");
    }

    #[test]
    fn format_removes_trailing_whitespace() {
        let input =
            "---\nname: my-skill   \ndescription: Does things  \n---  \nBody text. \nMore.\t\n \n";
        let result = format_content(input).unwrap();
        assert_eq!(
            result,
            "---\nname: my-skill\ndescription: Does things\n---\nBody text.\nMore.\n"
        );
    }

    #[test]
    fn format_ensures_single_trailing_newline() {
        let input = "---\nname: my-skill\ndescription: Does things\n---\nBody.\n\n\n";
        let result = format_content(input).unwrap();
        assert!(
            result.ends_with("Body.\n"),
            "should end with single newline"
        );
    }

    #[test]
    fn format_collapses_excessive_blank_lines() {
        let input = "---\nname: my-skill\ndescription: Does things\n---\nParagraph 1.\n\n\n\n\nParagraph 2.\n";
        let result = format_content(input).unwrap();
        assert!(
            !result.contains("\n\n\n\n"),
            "should collapse to max 2 blank lines"
        );
        assert!(result.contains("Paragraph 1.\n\n\nParagraph 2."));
    }

    #[test]
    fn format_unknown_keys_sorted_alphabetically() {
        let input =
            "---\nname: my-skill\ndescription: Does things\nzebra: yes\nalpha: no\n---\nBody.\n";
        let result = format_content(input).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        let alpha_pos = lines.iter().position(|l| l.starts_with("alpha:")).unwrap();
        let zebra_pos = lines.iter().position(|l| l.starts_with("zebra:")).unwrap();
        assert!(
            alpha_pos < zebra_pos,
            "alpha should come before zebra (alphabetical)"
        );
    }

    #[test]
    fn format_error_on_missing_delimiters() {
        let result = format_content("no frontmatter here");
        assert!(result.is_err());
    }

    #[test]
    fn format_error_on_missing_closing_delimiter() {
        let result = format_content("---\nname: my-skill\ndescription: Does things\n");
        assert!(result.is_err());
    }

    #[test]
    fn format_preserves_comments() {
        let input = "---\n# Header comment\nname: my-skill\ndescription: Does things\n---\nBody.\n";
        let result = format_content(input).unwrap();
        assert!(
            result.contains("# Header comment"),
            "comments should be preserved"
        );
    }

    #[test]
    fn format_empty_body_gets_newline() {
        let input = "---\nname: my-skill\ndescription: Does things\n---\n";
        let result = format_content(input).unwrap();
        assert!(result.ends_with("---\n\n"), "empty body should get newline");
    }

    #[test]
    fn format_empty_frontmatter_does_not_panic() {
        // Nothing to check the result against: refused.
        assert!(format_content("---\n---\nBody.\n").is_err());
    }

    #[test]
    fn format_crlf_produces_lf_output() {
        let crlf = "---\r\nname: my-skill\r\ndescription: A skill\r\n---\r\n\r\nBody text.\r\n";
        let result = format_content(crlf).unwrap();
        assert!(
            !result.contains("\r\n"),
            "output should not contain CRLF line endings"
        );
        assert!(result.contains("name: my-skill"));
        assert!(result.contains("description: A skill"));
        assert!(result.contains("Body text.\n"));
    }

    #[test]
    fn format_mixed_lf_crlf_normalizes_to_lf() {
        let mixed = "---\nname: my-skill\r\ndescription: A skill\n---\r\n\nBody text.\r\n";
        let result = format_content(mixed).unwrap();
        assert!(
            !result.contains("\r\n"),
            "output should not contain any CRLF after normalization"
        );
        assert!(result.contains("name: my-skill"));
        assert!(result.contains("description: A skill"));
    }

    #[test]
    fn format_lf_input_unchanged_by_normalization() {
        let lf = "---\nname: my-skill\ndescription: A skill\n---\nBody text.\n";
        let result = format_content(lf).unwrap();
        assert_eq!(result, lf, "LF-only input should produce identical output");
    }

    #[test]
    fn format_crlf_is_idempotent_after_normalization() {
        let crlf = "---\r\nname: my-skill\r\ndescription: A skill\r\n---\r\n\r\nBody text.\r\n";
        let first = format_content(crlf).unwrap();
        let second = format_content(&first).unwrap();
        assert_eq!(
            first, second,
            "formatting should be idempotent after CRLF normalization"
        );
    }

    // ── Comment handling tests ───────────────────────────────────────

    #[test]
    fn standalone_comment_between_keys_stays_in_position() {
        let input = "---\ndescription: Does things\n# About the name\nname: my-skill\n---\nBody.\n";
        let result = format_content(input).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        let name_pos = lines.iter().position(|l| l.starts_with("name:")).unwrap();
        let desc_pos = lines
            .iter()
            .position(|l| l.starts_with("description:"))
            .unwrap();
        let comment_pos = lines.iter().position(|l| *l == "# About the name").unwrap();
        assert!(
            name_pos < desc_pos,
            "name should come before description after reorder"
        );
        assert!(
            comment_pos > name_pos,
            "comment should appear after name (not attached to description)"
        );
    }

    #[test]
    fn inline_comment_stays_with_key() {
        let input =
            "---\nmetadata:\n  version: '1.0'\nname: my-skill  # the name\ndescription: Does things\n---\nBody.\n";
        let result = format_content(input).unwrap();
        assert!(
            result.contains("name: my-skill  # the name"),
            "inline comment should stay with its key value"
        );
    }

    #[test]
    fn multiple_consecutive_standalone_comments_preserved() {
        let input =
            "---\nname: my-skill\n# line 1\n# line 2\ndescription: Does things\n---\nBody.\n";
        let result = format_content(input).unwrap();
        assert!(
            result.contains("# line 1"),
            "first standalone comment should be preserved"
        );
        assert!(
            result.contains("# line 2"),
            "second standalone comment should be preserved"
        );
        let lines: Vec<&str> = result.lines().collect();
        let c1_pos = lines.iter().position(|l| *l == "# line 1").unwrap();
        let c2_pos = lines.iter().position(|l| *l == "# line 2").unwrap();
        assert_eq!(
            c2_pos,
            c1_pos + 1,
            "consecutive comments should remain adjacent"
        );
    }

    #[test]
    fn indented_comment_stays_with_preceding_key() {
        let input = "---\nname: my-skill\ndescription: |\n  A description.\n  # This is inside the block.\nmetadata:\n  version: '1.0'\n---\nBody.\n";
        let result = format_content(input).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        let desc_pos = lines
            .iter()
            .position(|l| l.starts_with("description:"))
            .unwrap();
        let indented_comment_pos = lines
            .iter()
            .position(|l| l.contains("# This is inside the block."))
            .unwrap();
        let meta_pos = lines
            .iter()
            .position(|l| l.starts_with("metadata:"))
            .unwrap();
        assert!(
            indented_comment_pos > desc_pos && indented_comment_pos < meta_pos,
            "indented comment should remain between description and metadata"
        );
    }

    #[test]
    fn header_comment_above_first_key_preserved() {
        let input = "---\n# This is a skill file\nname: my-skill\ndescription: Does things\nmetadata:\n  version: '1.0'\n---\nBody.\n";
        let result = format_content(input).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        let comment_pos = lines
            .iter()
            .position(|l| *l == "# This is a skill file")
            .unwrap();
        let name_pos = lines.iter().position(|l| l.starts_with("name:")).unwrap();
        assert!(
            comment_pos < name_pos,
            "header comment (pos {comment_pos}) should appear before name (pos {name_pos})"
        );
        assert_eq!(
            comment_pos, 1,
            "header comment should be on line 1 (after ---)"
        );
    }

    #[test]
    fn comment_handling_is_idempotent() {
        let input =
            "---\n# Header\nname: my-skill\n# Between\ndescription: Does things\n---\nBody.\n";
        let first = format_content(input).unwrap();
        let second = format_content(&first).unwrap();
        assert_eq!(
            first, second,
            "formatting with comments should be idempotent"
        );
    }

    // ── Content is never lost or moved ───────────────────────────────

    /// Format, and check what every result must hold: the same frontmatter, no
    /// further change on a second run.
    fn format_checked(input: &str) -> String {
        let result = format_content(input).unwrap();
        let before = parse_frontmatter(&input.replace("\r\n", "\n")).unwrap();
        let after = parse_frontmatter(&result).unwrap();
        assert_eq!(before.0, after.0, "the frontmatter changed: {result}");
        assert_eq!(format_content(&result).unwrap(), result, "not idempotent");
        result
    }

    #[test]
    fn comment_at_column_0_inside_a_value_keeps_the_lines_after_it() {
        let input = "---\nmetadata:\n  tools:\n    - Bash\n#    - Write\n    - Read\nname: a\ndescription: b\n---\nBody.\n";
        let result = format_checked(input);
        assert_eq!(
            result,
            "---\nname: a\ndescription: b\nmetadata:\n  tools:\n    - Bash\n#    - Write\n    - Read\n---\nBody.\n"
        );
    }

    #[test]
    fn comment_at_column_0_inside_a_mapping_keeps_the_keys_after_it() {
        let input = "---\nmetadata:\n  version: '1'\n# people\n\n  author: Jane\n  team: Core\nname: a\ndescription: b\n---\n";
        let result = format_checked(input);
        assert!(result.contains("  version: '1'\n# people\n\n  author: Jane\n  team: Core\n"));
    }

    #[test]
    fn frontmatter_indented_as_a_whole_is_kept() {
        let input = "---\n  license: MIT  \n  name: a\n  description: b\n---\nBody.\n";
        let result = format_checked(input);
        assert_eq!(
            result,
            "---\n  license: MIT\n  name: a\n  description: b\n---\nBody.\n"
        );
    }

    #[test]
    fn closing_delimiter_with_trailing_whitespace_ends_the_frontmatter() {
        let input = "---\nname: a\ndescription: b\n--- \n# Title\nzeta first\nalpha second\n    code line\n---\nmore\n";
        let result = format_checked(input);
        assert_eq!(
            result,
            "---\nname: a\ndescription: b\n---\n# Title\nzeta first\nalpha second\n    code line\n---\nmore\n"
        );
    }

    #[test]
    fn list_items_at_column_0_stay_with_their_key() {
        let input =
            "---\nallowed-tools:\n- Bash\n- Read\nlicense: MIT\nname: a\ndescription: b\n---\n";
        let result = format_checked(input);
        assert!(result.contains("allowed-tools:\n- Bash\n- Read\nlicense: MIT\n"));
        assert!(result.starts_with("---\nname: a\ndescription: b\n"));
    }

    #[test]
    fn value_that_continues_at_column_0_is_not_reordered() {
        // The second line of the description looks like a key; the header is
        // left in its order instead.
        for description in [
            "\"Zeta one\nalpha two\"",
            "\"Zeta\nname: x\"",
            "Zeta\nalpha",
        ] {
            let input =
                format!("---\nlicense: MIT   \ndescription: {description}\nname: a\n---\nBody.\n");
            let Ok(result) = format_content(&input) else {
                // Plain text at column 0 is not valid YAML: refused, not guessed.
                assert!(parse_frontmatter(&input).is_err());
                continue;
            };
            format_checked(&input);
            assert_eq!(
                result,
                format!("---\nlicense: MIT\ndescription: {description}\nname: a\n---\nBody.\n")
            );
        }
    }

    #[test]
    fn flow_style_and_aliases_are_left_in_place() {
        let flow = "---\n{name: a, description: b}\n---\nBody.\n";
        assert_eq!(format_checked(flow), flow);
        let alias = "---\nmetadata:\n  a: &x one\nlicense: *x\nname: a\ndescription: b\n---\n";
        // `license` may not move above the anchor it uses.
        assert!(format_checked(alias).starts_with("---\nmetadata:\n"));
    }

    #[test]
    fn quoted_keys_are_ordered_like_plain_ones() {
        let input = "---\n\"description\": b\n'name' : a\n---\n";
        assert_eq!(
            format_checked(input),
            "---\n'name' : a\n\"description\": b\n---\n\n"
        );
    }

    #[test]
    fn trailing_spaces_that_are_part_of_a_value_are_kept() {
        let input = "---\nname: a   \ndescription: |\n  one  \n  two\n---\nBody.\n";
        assert_eq!(format_checked(input), input);
    }

    #[test]
    fn frontmatter_that_does_not_parse_is_refused() {
        for input in [
            "---\nname: a\nname: b\ndescription: c\n---\n",
            "---\nname: [a\n---\n",
            "---\n- a\n- b\n---\n",
        ] {
            assert!(format_content(input).is_err(), "{input}");
        }
    }

    #[test]
    fn first_line_must_be_the_delimiter() {
        // Used to panic on a character boundary.
        assert!(format_content("---é\n---\nBody\n").is_err());
        assert!(format_content("---x\nname: a\n---\n").is_err());
    }

    #[test]
    fn hard_line_breaks_are_kept() {
        let input =
            "---\nname: a\ndescription: b\n---\nline one  \nline two    \nline three \n  \nend\n";
        assert_eq!(
            format_checked(input),
            "---\nname: a\ndescription: b\n---\nline one  \nline two  \nline three\n\nend\n"
        );
    }

    #[test]
    fn hard_line_break_after_other_whitespace() {
        let input = "---\nname: a\ndescription: b\n---\ntab\t  \nem\u{2003}  \nend\u{2003}\n";
        assert_eq!(
            format_checked(input),
            "---\nname: a\ndescription: b\n---\ntab  \nem  \nend\n"
        );
    }

    #[test]
    fn fenced_code_is_left_alone() {
        let code = "```text\na  \n\n\n\n\nb \n ```  \n\n\n\n\n~~~~\n```\n\n\n\n~~~\nx   \n~~~~\n";
        let input = format!("---\nname: a\ndescription: b\n---\nText.\n{code}End.   \n\n\n");
        let cleaned = "```text\na  \n\n\n\n\nb \n ```  \n\n\n~~~~\n```\n\n\n\n~~~\nx   \n~~~~\n";
        assert_eq!(
            format_checked(&input),
            format!("---\nname: a\ndescription: b\n---\nText.\n{cleaned}End.  \n")
        );
    }

    #[test]
    fn unclosed_fence_keeps_the_rest_of_the_body() {
        let input = "---\nname: a\ndescription: b\n---\n```\ncode   \n\n\n\n";
        assert_eq!(
            format_checked(input),
            "---\nname: a\ndescription: b\n---\n```\ncode   \n\n\n\n"
        );
    }

    // ── diff_skill tests ────────────────────────────────────────────

    #[test]
    fn diff_skill_no_changes_returns_empty() {
        let result = FormatResult {
            changed: false,
            content: "same".into(),
            original: "same".into(),
        };
        assert!(diff_skill(&result, "test/SKILL.md").is_empty());
    }

    #[test]
    fn diff_skill_shows_unified_diff() {
        let original =
            "---\nallowed-tools: Bash\nname: my-skill\ndescription: Does things\n---\nBody.\n";
        let content = format_content(original).unwrap();
        let result = FormatResult {
            changed: true,
            content,
            original: original.into(),
        };
        let diff = diff_skill(&result, "my-skill/SKILL.md");
        assert!(
            diff.contains("--- my-skill/SKILL.md"),
            "should have --- header"
        );
        assert!(
            diff.contains("+++ my-skill/SKILL.md (formatted)"),
            "should have +++ header"
        );
        assert!(diff.contains("@@"), "should have hunk markers");
        assert!(diff.contains("-allowed-tools"), "should show removed line");
        assert!(diff.contains("+allowed-tools"), "should show added line");
    }

    #[test]
    fn diff_skill_crlf_input_no_spurious_changes() {
        let lf = "---\nname: my-skill\ndescription: A skill\n---\nBody.\n";
        let crlf = "---\r\nname: my-skill\r\ndescription: A skill\r\n---\r\nBody.\r\n";
        let lf_result = format_content(lf).unwrap();
        let crlf_result = format_content(crlf).unwrap();
        assert_eq!(
            lf_result, crlf_result,
            "CRLF and LF should produce identical formatted output"
        );
    }
}
