//! Byte-preserving edits of `SKILL.md` frontmatter.
//!
//! The functions here change or add one field and leave every other byte alone:
//! the other fields, comments, blank lines, line endings and the body. Each edit
//! is checked by parsing the result again; an edit that cannot be made safely is
//! an error, never a best guess.

use std::ops::Range;

use serde_yaml_ng::Value;

use crate::errors::{AigentError, Result};
use crate::parser::parse_frontmatter;

/// Line width for a description written as a folded block (`>-`).
const FOLD_WIDTH: usize = 78;

/// Whether `line` starts with the top-level key `key`, plain or quoted, and its colon.
fn starts_with_key(line: &str, key: &str) -> bool {
    let after_key = ['"', '\'']
        .iter()
        .find_map(|quote| {
            line.strip_prefix(*quote)?
                .strip_prefix(key)?
                .strip_prefix(*quote)
        })
        .or_else(|| line.strip_prefix(key));
    after_key
        .and_then(|rest| rest.trim_start_matches([' ', '\t']).strip_prefix(':'))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n']))
}

/// Where a field's value sits in the text.
struct ValueSpan {
    /// The value, or for a block scalar its header (`>-`, `|`).
    token: Range<usize>,
    /// The content lines of a block scalar, from the end of the header line;
    /// empty for the other styles.
    block: Range<usize>,
    /// Indentation of a block scalar's content; `None` for the other styles.
    indent: Option<usize>,
}

/// Replace the value of the `description` field in `SKILL.md` text.
///
/// Every byte outside the value stays as it is, including a comment on the same
/// line. A description written as a block (`>`, `|`) becomes a folded block
/// again; any other style becomes one line, quoted when YAML needs it.
///
/// # Errors
///
/// Returns an error if the frontmatter cannot be parsed, if the field is written
/// in a form that cannot be edited safely (an anchor, a tag, a flow mapping), or
/// if parsing the result shows any change other than the new description.
pub fn replace_description(content: &str, description: &str) -> Result<String> {
    replace_field(content, "description", description)
}

/// Replace the string value of a top-level field in `SKILL.md` text.
///
/// The general form of [`replace_description`]: every byte outside the value
/// stays as it is, and the result is checked by parsing it again.
///
/// # Errors
///
/// As [`replace_description`]: an error if the frontmatter cannot be parsed, if
/// the field is missing or written in a form that cannot be edited safely, or if
/// the result would differ in anything but that field.
pub fn replace_field(content: &str, key: &str, value: &str) -> Result<String> {
    let description = value;
    let span = value_span(content, key)?;
    let eol = line_ending(content);

    let mut candidates: Vec<(String, String)> = Vec::new();
    if let Some(indent) = span.indent {
        candidates.push((">-".to_string(), folded(description, indent, eol)));
    }
    let scalar = serde_yaml_ng::to_string(description)?;
    candidates.push((scalar.trim_end().to_string(), String::new()));
    // A JSON string is a double-quoted YAML scalar: always one line.
    let json = serde_json::Value::from(description).to_string();
    candidates.push((json, String::new()));

    for (token, block) in candidates {
        let updated = format!(
            "{}{token}{}{block}{}",
            &content[..span.token.start],
            &content[span.token.end..span.block.start],
            &content[span.block.end..]
        );
        if only_field_changed(content, &updated, key, description)? {
            return Ok(updated);
        }
    }
    Err(cannot_edit(
        key,
        "the result would change more than that field",
    ))
}

/// Add a field with a plain string value at the end of the frontmatter.
///
/// # Errors
///
/// Returns an error if the frontmatter cannot be parsed, or if parsing the
/// result shows any change other than the new field.
pub fn append_field(content: &str, key: &str, value: &str) -> Result<String> {
    let close = frontmatter_range(content)?.end;
    let updated = format!(
        "{}{key}: {value}{}{}",
        &content[..close],
        line_ending(content),
        &content[close..]
    );
    if only_field_changed(content, &updated, key, value)? {
        Ok(updated)
    } else {
        Err(AigentError::Parse {
            message: format!("cannot add the `{key}` field to the frontmatter safely"),
        })
    }
}

fn cannot_edit(key: &str, why: &str) -> AigentError {
    AigentError::Parse {
        message: format!("cannot edit the `{key}` field safely: {why}"),
    }
}

/// The line ending of the first line, used for lines that are added.
fn line_ending(content: &str) -> &'static str {
    match content.split_inclusive('\n').next() {
        Some(line) if line.ends_with("\r\n") => "\r\n",
        _ => "\n",
    }
}

/// Byte range of the YAML between the `---` lines, found as the parser finds it.
pub(crate) fn frontmatter_range(content: &str) -> Result<Range<usize>> {
    let mut start = None;
    let mut pos = 0;
    for line in content.split_inclusive('\n') {
        let is_delimiter = line.trim_end() == "---";
        match start {
            None if is_delimiter => start = Some(pos + line.len()),
            None => break,
            Some(start) if is_delimiter => return Ok(start..pos),
            Some(_) => {}
        }
        pos += line.len();
    }
    Err(AigentError::Parse {
        message: "no frontmatter between `---` lines".to_string(),
    })
}

/// Whether `new` parses to `old` with only `key` set to `value`, same body.
fn only_field_changed(old: &str, new: &str, key: &str, value: &str) -> Result<bool> {
    let (mut expected, body) = parse_frontmatter(old)?;
    expected.insert(key.to_string(), Value::String(value.to_string()));
    Ok(matches!(parse_frontmatter(new), Ok((map, b)) if map == expected && b == body))
}

/// Locate the value of the top-level field `key`.
fn value_span(content: &str, key: &str) -> Result<ValueSpan> {
    let cannot_edit = |why: &str| cannot_edit(key, why);
    let front = frontmatter_range(content)?;
    let mut value_from = None;
    let mut pos = front.start;
    for line in content[front.clone()].split_inclusive('\n') {
        if starts_with_key(line, key) {
            if value_from.is_some() {
                return Err(cannot_edit("more than one line starts with that key"));
            }
            value_from = line.find(':').map(|colon| pos + colon + 1);
        }
        pos += line.len();
    }
    let from = value_from.ok_or_else(|| cannot_edit("no line starts with that key"))?;
    let text = &content[..front.end];
    let start = skip_to_value(text, from).ok_or_else(|| cannot_edit("it has no value"))?;

    let one_token = |end: usize| ValueSpan {
        token: start..end,
        block: end..end,
        indent: None,
    };
    match text.as_bytes()[start] {
        quote @ (b'"' | b'\'') => quoted_end(text, start, quote)
            .map(one_token)
            .ok_or_else(|| cannot_edit("the closing quote is missing")),
        b'|' | b'>' => Ok(block_span(text, start)),
        b'&' | b'*' | b'!' | b'{' | b'[' => Err(cannot_edit(
            "it uses an anchor, an alias, a tag or a flow value",
        )),
        _ => Ok(one_token(plain_end(text, start))),
    }
}

/// Skip spaces, line breaks and comments between the colon and the value.
fn skip_to_value(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            _ if bytes[i - 1] == b'\n' => break, // Column 0: the next field.
            b'#' => i = line_end(text, i),
            _ => return Some(i),
        }
    }
    None
}

/// End of the line that holds `from`, without its line ending.
fn line_end(text: &str, from: usize) -> usize {
    let end = text[from..].find('\n').map_or(text.len(), |n| from + n);
    if end > from && text.as_bytes()[end - 1] == b'\r' {
        end - 1
    } else {
        end
    }
}

/// End of a quoted scalar that starts at `start`, after the closing quote.
fn quoted_end(text: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        if quote == b'"' && bytes[i] == b'\\' {
            i += 2;
        } else if bytes[i] != quote {
            i += 1;
        } else if quote == b'\'' && bytes.get(i + 1) == Some(&quote) {
            i += 2; // '' is an escaped quote.
        } else {
            return Some(i + 1);
        }
    }
    None
}

/// The rest of `text` after the line that holds `from`, as `(offset, line)`.
fn lines_after(text: &str, from: usize) -> impl Iterator<Item = (usize, &str)> {
    let mut pos = text[from..].find('\n').map_or(text.len(), |n| from + n + 1);
    text[pos..].split_inclusive('\n').map(move |line| {
        let at = pos;
        pos += line.len();
        (at, line.trim_end_matches(['\r', '\n']))
    })
}

/// Span of a block scalar whose header (`|`, `>-`, `>2`) starts at `start`.
fn block_span(text: &str, start: usize) -> ValueSpan {
    let header: usize = text[start..]
        .bytes()
        .take_while(|b| matches!(b, b'|' | b'>' | b'+' | b'-' | b'0'..=b'9'))
        .count();
    let header_line_end = line_end(text, start);
    let mut indent = text[start..start + header]
        .bytes()
        .find(u8::is_ascii_digit)
        .map(|d| usize::from(d - b'0'));
    let mut end = header_line_end;
    for (at, line) in lines_after(text, start) {
        if line.trim().is_empty() {
            continue;
        }
        let lead = line.bytes().take_while(|b| *b == b' ').count();
        if lead == 0 || lead < *indent.get_or_insert(lead) {
            break;
        }
        end = at + line.len();
    }
    ValueSpan {
        token: start..start + header,
        block: header_line_end..end,
        indent: Some(indent.unwrap_or(2)),
    }
}

/// End of a plain scalar, which can go on over indented lines.
fn plain_end(text: &str, start: usize) -> usize {
    let segment_end = |from: usize| {
        let line = &text[from..line_end(text, from)];
        let comment = line
            .match_indices('#')
            .map(|(i, _)| i)
            .find(|i| *i > 0 && matches!(line.as_bytes()[i - 1], b' ' | b'\t'));
        let kept = line[..comment.unwrap_or(line.len())].trim_end_matches([' ', '\t']);
        (from + kept.len(), comment.is_some())
    };
    let (mut end, mut commented) = segment_end(start);
    for (at, line) in lines_after(text, start) {
        let inner = line.trim_start_matches([' ', '\t']);
        if inner.is_empty() {
            continue;
        }
        // A comment ends a plain scalar, and so does a line at column 0.
        if commented || inner.len() == line.len() || inner.starts_with('#') {
            break;
        }
        (end, commented) = segment_end(at + line.len() - inner.len());
    }
    end
}

/// The content lines of a folded block, each after a line ending.
fn folded(text: &str, indent: usize, eol: &str) -> String {
    let pad = " ".repeat(indent);
    let mut out = String::new();
    let mut width = usize::MAX;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if width.saturating_add(1 + len) > FOLD_WIDTH {
            out.push_str(eol);
            out.push_str(&pad);
            width = indent;
        } else {
            out.push(' ');
            width += 1;
        }
        out.push_str(word);
        width += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "Reads files. Use when a file must be read.";

    /// Replace the description and check that the rest is the same text.
    fn check(before: &str, value: &str, after: &str, written: &str) {
        let content = format!("{before}{value}{after}");
        let updated = replace_description(&content, NEW).unwrap();
        assert_eq!(updated, format!("{before}{written}{after}"));
    }

    const HEAD: &str = "---\n# top comment\nname:   'a-b'   # odd spacing\ndescription: ";
    const TAIL: &str =
        "\n# after\nmetadata:\n  description: nested\n---\n# Body  \n\n\ndescription: body\n---\n";

    #[test]
    fn replaces_each_one_line_style() {
        check(HEAD, "Old text", TAIL, NEW);
        check(HEAD, "\"Old \\\" # text\"", TAIL, NEW);
        check(HEAD, "'Old '' # text'", TAIL, NEW);
        check(HEAD, "Old C# text", TAIL, NEW);
    }

    #[test]
    fn replaces_values_that_span_lines() {
        check(HEAD, "Old text\n  goes on\n\n  here", TAIL, NEW);
        check(HEAD, "\"Old text\n  goes # on\"", TAIL, NEW);
        check(HEAD, "\n  Old text", TAIL, &format!("\n  {NEW}"));
    }

    #[test]
    fn a_block_stays_a_folded_block() {
        let folded = format!(">-\n    {NEW}");
        check(HEAD, ">\n    Old text\n\n      more", TAIL, &folded);
        check(HEAD, "|+\n    Old text\n    # not a comment", TAIL, &folded);
        check(HEAD, ">2\n  Old text", TAIL, &format!(">-\n  {NEW}"));
    }

    #[test]
    fn keeps_comments_around_the_value() {
        check(HEAD, "Old", &format!("  # why{TAIL}"), NEW);
        check(HEAD, "\"Old\"", &format!(" # why{TAIL}"), NEW);
        check(HEAD, "Old", &format!("\n  # indented{TAIL}"), NEW);
        check(
            HEAD,
            "> # why\n    Old",
            &format!("\n  # less indented{TAIL}"),
            &format!(">- # why\n    {NEW}"),
        );
    }

    #[test]
    fn keeps_blank_lines_and_crlf() {
        let crlf = |s: &str| s.replace('\n', "\r\n");
        let tail = format!("\n\n{TAIL}");
        check(&crlf(HEAD), "Old", &crlf(&tail), NEW);
        check(
            &crlf(HEAD),
            ">-\r\n  Old\r\n  text",
            &crlf(&tail),
            &format!(">-\r\n  {NEW}"),
        );
    }

    #[test]
    fn works_without_a_newline_at_the_end() {
        check("---\nname: a\ndescription: ", "Old", "\n---", NEW);
        check("---\nname: a\ndescription: ", "Old", "\n---\nBody", NEW);
    }

    #[test]
    fn finds_a_quoted_key() {
        check("---\n\"description\" : ", "Old", "\nname: a\n---\n", NEW);
    }

    #[test]
    fn quotes_text_that_yaml_would_misread() {
        for text in [
            "Reads: files # and \"more\" it's",
            "- item",
            "true",
            "a\nb",
            "line\u{85}break",
            "*star",
            "Zażółć — ok",
        ] {
            for value in ["Old", ">-\n  Old\n  text"] {
                let content = format!("{HEAD}{value}{TAIL}");
                let updated = replace_description(&content, text).unwrap();
                let (map, _) = parse_frontmatter(&updated).unwrap();
                assert_eq!(map["description"], Value::String(text.to_string()));
                assert!(updated.ends_with(TAIL) && updated.starts_with(HEAD));
            }
        }
    }

    #[test]
    fn long_text_is_folded_to_the_line_width() {
        let long = "word ".repeat(60).trim_end().to_string();
        let content = format!("{HEAD}>-\n  Old{TAIL}");
        let updated = replace_description(&content, &long).unwrap();
        assert!(updated.lines().all(|l| l.chars().count() <= FOLD_WIDTH));
        assert_eq!(
            parse_frontmatter(&updated).unwrap().0["description"],
            Value::String(long)
        );
    }

    #[test]
    fn refuses_forms_it_cannot_edit() {
        for content in [
            "---\nname: a\ndescription: &d Old\nlicense: *d\n---\n",
            "---\nname: a\ndescription: !!str Old\n---\n",
            "---\n{name: a, description: Old}\n---\n",
            "---\nname: a\ndescription:\nlicense: MIT\n---\n",
            "---\nname: a\n---\n",
            "no frontmatter",
        ] {
            assert!(replace_description(content, NEW).is_err(), "{content}");
        }
    }

    #[test]
    fn append_field_goes_before_the_closing_line() {
        let content = "---\r\nname: a\r\n# end\r\n---  \r\nBody\r\n";
        assert_eq!(
            append_field(content, "compatibility", "claude-code").unwrap(),
            "---\r\nname: a\r\n# end\r\ncompatibility: claude-code\r\n---  \r\nBody\r\n"
        );
        assert!(append_field("---\n{name: a}\n---\n", "x", "y").is_err());
    }
}
