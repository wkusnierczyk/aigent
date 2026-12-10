//! Reading the files of an eval case the way `claude plugin eval` reads them.
//!
//! The settings block differs from SKILL.md frontmatter in one way that matters:
//! it ends at the first `---` anywhere after the opening line, even in the middle
//! of a value. The shared frontmatter parser only accepts `---` on a line of its
//! own, so it cannot be used here.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::{Deserialize, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess};
use serde_yaml_ng::{Mapping, Value};

use crate::fs_util::{is_symlink, read_regular_file_lossy};
use crate::yaml_guard;

/// The settings part of an eval file: the block at the top of `prompt.md` and of
/// a grader, or the whole of `case.yaml`.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseHeader {
    /// There is no settings block, or `case.yaml` holds nothing.
    Missing,
    /// The file or its settings block cannot be read; the text says why.
    Invalid(String),
    /// The file is a symlink, which aigent does not follow.
    Symlink,
    /// The parsed settings.
    Fields(Mapping),
}

/// One file of an eval case: `prompt.md`, `case.yaml` or a grader.
#[derive(Debug, Clone)]
pub struct CaseFile {
    /// Where the file is.
    pub path: PathBuf,
    /// The text of the file, unchanged. Empty when the file cannot be read.
    pub content: String,
    /// The settings.
    pub header: CaseHeader,
    /// The text after the settings block, trimmed. Always empty for `case.yaml`.
    pub body: String,
    /// Keys given more than once in the settings; the last value wins.
    pub duplicate_keys: Vec<String>,
    /// The settings block ended at a `---` that was not meant to close it.
    pub cut_short: bool,
}

impl CaseFile {
    /// The parsed settings, when there are any.
    #[must_use]
    pub fn fields(&self) -> Option<&Mapping> {
        match &self.header {
            CaseHeader::Fields(map) => Some(map),
            _ => None,
        }
    }

    /// A file with nothing in it.
    pub(super) fn empty(path: &Path) -> Self {
        Self::unread(path, CaseHeader::Missing)
    }

    /// The same file with other text.
    pub(super) fn with_content(&self, content: String) -> Self {
        if self.path.extension().is_some_and(|e| e == "yaml") {
            Self::from_yaml(&self.path, content)
        } else {
            Self::from_markdown(&self.path, content)
        }
    }

    /// True if this version of the file has exactly the given settings, and is the
    /// same as `old` in everything else.
    pub(super) fn differs_only_in_fields(&self, old: &Self, fields: &Mapping) -> bool {
        self.fields() == Some(fields)
            && self.body == old.body
            && self.duplicate_keys == old.duplicate_keys
            && self.cut_short == old.cut_short
    }

    /// The file without the blank lines above its settings block, so that the block
    /// is read as one. `None` when nothing but blank lines may be dropped, or when the
    /// block would not be read as it is written.
    pub(super) fn with_block_on_top(&self) -> Option<Self> {
        if self.header != CaseHeader::Missing {
            return None;
        }
        let text = strip_bom(&self.content);
        let top = text.trim_start_matches(is_space);
        if top.len() == text.len() {
            return None;
        }
        // The block up to the next line that is only `---`.
        let mut lines = top.split_inclusive('\n');
        let mut close = lines.next().filter(|line| is_marker(line))?.len();
        let open = close;
        let closing = lines.find(|line| {
            let found = line.trim() == "---";
            if !found {
                close += line.len();
            }
            found
        })?;
        let (Value::Mapping(fields), duplicates) = load_yaml(&top[open..close]).ok()? else {
            return None;
        };

        let bom = &self.content[..self.content.len() - text.len()];
        let raised = Self::from_markdown(&self.path, format!("{bom}{top}"));
        let as_written = raised.fields() == Some(&fields)
            && raised.duplicate_keys == duplicates
            && raised.body == trim(&top[close + closing.len()..])
            && !raised.cut_short;
        as_written.then_some(raised)
    }

    fn unread(path: &Path, header: CaseHeader) -> Self {
        Self {
            path: path.to_path_buf(),
            content: String::new(),
            header,
            body: String::new(),
            duplicate_keys: Vec::new(),
            cut_short: false,
        }
    }

    /// Reads a Markdown file with a settings block (`prompt.md` or a grader).
    pub(super) fn read_markdown(path: &Path) -> Self {
        Self::read(path, Self::from_markdown)
    }

    /// Reads `case.yaml`.
    pub(super) fn read_yaml(path: &Path) -> Self {
        Self::read(path, Self::from_yaml)
    }

    fn read(path: &Path, parse: fn(&Path, String) -> Self) -> Self {
        if is_symlink(path) {
            return Self::unread(path, CaseHeader::Symlink);
        }
        match read_regular_file_lossy(path) {
            Ok(content) => parse(path, content),
            Err(e) => Self::unread(path, CaseHeader::Invalid(e.to_string())),
        }
    }

    pub(super) fn from_markdown(path: &Path, content: String) -> Self {
        let mut file = Self::unread(path, CaseHeader::Missing);
        match split_block(strip_bom(&content)) {
            Block::None => file.body = trim(strip_bom(&content)).to_string(),
            Block::Unterminated => {
                file.header = CaseHeader::Invalid(
                    "the settings block is opened with `---` but never closed".to_string(),
                );
            }
            Block::Found {
                yaml,
                body,
                cut_short,
            } => {
                file.body = body.to_string();
                file.cut_short = cut_short;
                file.set_header(yaml, "the settings block");
                // A block with nothing in it counts as a block with no settings.
                if file.header == CaseHeader::Missing {
                    file.header = CaseHeader::Fields(Mapping::new());
                }
            }
        }
        file.content = content;
        file
    }

    fn from_yaml(path: &Path, content: String) -> Self {
        let mut file = Self::unread(path, CaseHeader::Missing);
        file.set_header(strip_bom(&content), "the file");
        file.content = content;
        file
    }

    fn set_header(&mut self, yaml: &str, what: &str) {
        self.header = match load_yaml(yaml) {
            Ok((Value::Null, _)) => CaseHeader::Missing,
            Ok((Value::Mapping(map), duplicates)) => {
                self.duplicate_keys = duplicates;
                CaseHeader::Fields(map)
            }
            Ok(_) => CaseHeader::Invalid(format!("{what} does not hold `key: value` settings")),
            Err(LoadError::TooCostly(why)) => CaseHeader::Invalid(format!("{what} {why}")),
            Err(LoadError::Yaml(e)) => {
                CaseHeader::Invalid(format!("{what} is not valid YAML: {e}"))
            }
        };
    }
}

/// Where the settings block of a Markdown file is.
enum Block<'a> {
    None,
    Unterminated,
    Found {
        yaml: &'a str,
        body: &'a str,
        cut_short: bool,
    },
}

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Trims the characters JavaScript's `trim()` does, which include a stray BOM.
pub(super) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

fn is_marker(line: &str) -> bool {
    line.trim_end() == "---"
}

/// Splits off the settings block: `---` at the very start, then everything up to
/// the next `---`, wherever that is.
fn split_block(content: &str) -> Block<'_> {
    let Some(rest) = content.strip_prefix("---") else {
        return Block::None;
    };
    let blank = rest.len() - rest.trim_start_matches(is_space).len();
    let Some(newline) = rest[..blank].rfind('\n') else {
        return Block::None;
    };
    let inner = &rest[newline + 1..];
    let Some(close) = inner.find("---") else {
        return Block::Unterminated;
    };
    let after = &inner[close + 3..];
    let line_start = inner[..close].rfind('\n').map_or(0, |i| i + 1);
    let rest_of_line = after.lines().next().unwrap_or("");
    let on_own_line = close == line_start && trim(rest_of_line).is_empty();
    // Only a problem when text was lost to the prompt, or when the block's real
    // closing line comes later.
    let cut_short =
        !on_own_line && (!trim(rest_of_line).is_empty() || after.lines().skip(1).any(is_marker));
    Block::Found {
        yaml: &inner[..close],
        body: trim(after),
        cut_short,
    }
}

/// Finds a settings block that does not start on the first line, so that it is
/// read as ordinary text. A block only counts when it holds one of `keys`, or one
/// of `strong_keys` when other text comes before it.
pub(super) fn has_late_block(content: &str, keys: &[&str], strong_keys: &[&str]) -> bool {
    let content = strip_bom(content);
    let lines: Vec<&str> = content.lines().collect();
    let Some(open) = lines.iter().position(|l| l.trim() == "---") else {
        return false;
    };
    let Some(len) = lines[open + 1..].iter().position(|l| l.trim() == "---") else {
        return false;
    };
    let wanted = if lines[..open].iter().all(|l| trim(l).is_empty()) {
        keys
    } else {
        strong_keys
    };
    let yaml = lines[open + 1..open + 1 + len].join("\n");
    match load_yaml(&yaml) {
        Ok((Value::Mapping(map), _)) => wanted.iter().any(|k| map.contains_key(*k)),
        _ => false,
    }
}

/// Why a text did not give a YAML value.
enum LoadError {
    /// It was not parsed, because that could take minutes or gigabytes.
    TooCostly(&'static str),
    Yaml(serde_yaml_ng::Error),
}

/// Parses YAML, accepting repeated keys as the CLI does. Returns the value and
/// the repeated keys.
fn load_yaml(text: &str) -> Result<(Value, Vec<String>), LoadError> {
    yaml_guard::check(text).map_err(LoadError::TooCostly)?;
    let (mut value, duplicates) = match serde_yaml_ng::from_str::<Value>(text) {
        Ok(value) => (value, Vec::new()),
        Err(e) if e.to_string().contains("duplicate entry") => {
            let lenient: Lenient = serde_yaml_ng::from_str(text).map_err(LoadError::Yaml)?;
            (lenient.value, lenient.duplicates)
        }
        Err(e) => return Err(LoadError::Yaml(e)),
    };
    // Merge keys (`<<: *anchor`) are rare; a value that cannot be merged stays as is.
    let _ = value.apply_merge();
    Ok((value, duplicates))
}

/// A YAML value in which a repeated key replaces the earlier one instead of
/// failing the parse.
struct Lenient {
    value: Value,
    duplicates: Vec<String>,
}

impl From<Value> for Lenient {
    fn from(value: Value) -> Self {
        Self {
            value,
            duplicates: Vec::new(),
        }
    }
}

impl<'de> Deserialize<'de> for Lenient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(LenientVisitor)
    }
}

struct LenientVisitor;

impl<'de> serde::de::Visitor<'de> for LenientVisitor {
    type Value = Lenient;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any YAML value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Lenient, E> {
        Ok(Value::from(v).into())
    }

    fn visit_i64<E>(self, v: i64) -> Result<Lenient, E> {
        Ok(Value::from(v).into())
    }

    fn visit_u64<E>(self, v: u64) -> Result<Lenient, E> {
        Ok(Value::from(v).into())
    }

    fn visit_f64<E>(self, v: f64) -> Result<Lenient, E> {
        Ok(Value::from(v).into())
    }

    fn visit_str<E>(self, v: &str) -> Result<Lenient, E> {
        Ok(Value::from(v).into())
    }

    fn visit_unit<E>(self) -> Result<Lenient, E> {
        Ok(Value::Null.into())
    }

    fn visit_none<E>(self) -> Result<Lenient, E> {
        Ok(Value::Null.into())
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Lenient, D::Error> {
        Lenient::deserialize(deserializer)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Lenient, A::Error> {
        let mut items = Vec::new();
        let mut duplicates = Vec::new();
        while let Some(item) = seq.next_element::<Lenient>()? {
            items.push(item.value);
            duplicates.extend(item.duplicates);
        }
        Ok(Lenient {
            value: Value::Sequence(items),
            duplicates,
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Lenient, A::Error> {
        let mut map = Mapping::new();
        let mut duplicates = Vec::new();
        while let Some((key, item)) = access.next_entry::<Lenient, Lenient>()? {
            duplicates.extend(item.duplicates);
            let name = key_text(&key.value);
            if map.insert(key.value, item.value).is_some() {
                duplicates.push(name);
            }
        }
        Ok(Lenient {
            value: Value::Mapping(map),
            duplicates,
        })
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Lenient, A::Error> {
        // A tagged value such as `!tag x`: the tag does not matter here.
        let (_tag, contents) = data.variant::<String>()?;
        contents.newtype_variant::<Lenient>()
    }
}

/// A key as text, for messages.
pub(super) fn key_text(key: &Value) -> String {
    match key {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_string(),
        _ => "(a list or map)".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(content: &str) -> CaseFile {
        CaseFile::from_markdown(Path::new("prompt.md"), content.to_string())
    }

    fn turns(file: &CaseFile) -> Option<u64> {
        file.fields()?.get("max_turns")?.as_u64()
    }

    #[test]
    fn reads_settings_and_body() {
        for text in [
            "---\nmax_turns: 5\n---\n\nrest\n",
            "---\r\nmax_turns: 5\r\n---\r\nrest\r\n",
            "\u{feff}---\nmax_turns: 5\n---\nrest\n",
            "---   \n\nmax_turns: 5\n---\nrest",
            "---\nmax_turns: 5\n  ---\nrest\n",
        ] {
            let file = md(text);
            assert_eq!(turns(&file), Some(5), "{text:?}");
            assert_eq!(file.body, "rest", "{text:?}");
            assert!(!file.cut_short, "{text:?}");
            assert_eq!(file.content, text);
        }
    }

    #[test]
    fn block_ends_at_the_first_dashes() {
        let file = md("---\nmax_turns: 5\ndescription: totals --- then more\n---\nrest\n");
        assert!(file.cut_short);
        assert_eq!(turns(&file), Some(5));
        assert_eq!(file.body, "then more\n---\nrest");
        assert!(md("---\ndescription: |\n  a\n  ---\n  b\n---\nrest\n").cut_short);
        // A rule in the prompt is not part of the block.
        assert!(!md("---\nmax_turns: 5\n---\na --- b\n\n---\n").cut_short);
    }

    #[test]
    fn no_block() {
        for text in ["rest\n", "---", "--- x\na: b\n---\n", "----\na: b\n----\n"] {
            assert_eq!(md(text).header, CaseHeader::Missing, "{text:?}");
        }
        assert_eq!(
            md("---\n---\nrest\n").header,
            CaseHeader::Fields(Mapping::new())
        );
    }

    #[test]
    fn invalid_blocks() {
        for text in [
            "---\nmax_turns: 5\n",
            "---\ntags: [a\n---\nx\n",
            "---\njust text\n---\nx\n",
            "---\n- a\n---\nx\n",
        ] {
            assert!(
                matches!(md(text).header, CaseHeader::Invalid(_)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn repeated_keys_keep_the_last_value() {
        let file = md("---\nmax_turns: 5\ntags: [a, !x b]\nmax_turns: 7\n---\nx\n");
        assert_eq!(turns(&file), Some(7));
        assert_eq!(file.duplicate_keys, ["max_turns"]);
    }

    #[test]
    fn late_blocks() {
        let late = |text| has_late_block(text, &["name", "max_turns"], &["max_turns"]);
        assert!(late("\n---\nname: x\n---\nrest\n"));
        assert!(late("Hello\n---\nmax_turns: 5\n---\nrest\n"));
        // A prompt that quotes a skill file is not a misplaced block.
        assert!(!late("Fix this:\n---\nname: x\n---\nrest\n"));
        assert!(!late("Hello\n\n---\n\nmore\n"));
        assert!(!late("Hello\n"));
    }
}
