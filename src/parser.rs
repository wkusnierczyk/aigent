use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

use crate::errors::{AigentError, Result};
use crate::fs_util::is_regular_file;
use crate::models::SkillProperties;

/// Maximum file size for SKILL.md and related files (1 MiB).
pub(crate) const MAX_FILE_SIZE: u64 = 1_048_576;

/// Returns `true` if a file of `len` bytes is too large for [`read_file_checked`].
///
/// Code that writes a file for aigent to read later checks this first.
pub(crate) fn exceeds_size_limit(len: u64) -> bool {
    len > MAX_FILE_SIZE
}

/// Reads a regular file of at most 1 MiB as UTF-8.
///
/// A symlink is followed, but what it leads to must be a regular file too. A
/// device, a FIFO or a folder is refused before it is opened, and never more than
/// the limit is read, whatever size the file system reports: this prevents memory
/// exhaustion and hangs from files that are not what their name says.
pub(crate) fn read_file_checked(path: &Path) -> Result<String> {
    let fail = |why: &dyn std::fmt::Display| AigentError::Parse {
        message: format!("cannot read {}: {why}", path.display()),
    };
    let too_large = || AigentError::Parse {
        message: format!("file exceeds 1 MiB size limit: {}", path.display()),
    };
    let check = |metadata: std::fs::Metadata| {
        if !metadata.is_file() {
            return Err(fail(&"not a regular file"));
        }
        if exceeds_size_limit(metadata.len()) {
            return Err(too_large());
        }
        Ok(())
    };
    // Before opening, because opening a FIFO waits for a writer.
    check(std::fs::metadata(path).map_err(|e| fail(&e))?)?;
    let file = std::fs::File::open(path).map_err(|e| fail(&e))?;
    // Again on the open file, which may no longer be the one checked above.
    check(file.metadata().map_err(|e| fail(&e))?)?;
    let mut bytes = Vec::new();
    // One byte over the limit is enough to know that the file is too large.
    file.take(MAX_FILE_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(&e))?;
    if exceeds_size_limit(bytes.len() as u64) {
        return Err(too_large());
    }
    String::from_utf8(bytes).map_err(|_| fail(&"the file is not valid UTF-8"))
}

/// Locate SKILL.md in a directory (prefer uppercase over lowercase).
#[must_use]
pub fn find_skill_md(dir: &Path) -> Option<PathBuf> {
    let uppercase = dir.join("SKILL.md");
    if is_regular_file(&uppercase) {
        return Some(uppercase);
    }
    let lowercase = dir.join("skill.md");
    if is_regular_file(&lowercase) {
        return Some(lowercase);
    }
    None
}

/// Extract YAML frontmatter between `---` delimiters.
///
/// Returns `(metadata_map, body_text)`.
///
/// Delimiter matching uses `trim_end()`, so trailing whitespace on `---` lines
/// is tolerated (e.g., `"---  "` or `"---\t"`). Leading whitespace is **not**
/// trimmed — `"  ---"` does not match.
///
/// All mapping keys must be strings; non-string keys (e.g., integer `42:`) are
/// rejected as a `Parse` error.
///
/// # Errors
///
/// - `AigentError::Parse` if the content does not start with `---`, the closing
///   `---` delimiter is missing, the YAML parses to a non-mapping value, or a
///   mapping key is not a string.
/// - `AigentError::Parse` if the YAML is larger than 256 KiB, too many brackets or
///   expands to too much data through aliases. It is then not parsed, because that
///   could take minutes or gigabytes.
/// - `AigentError::Yaml` if the YAML between delimiters has syntax errors
///   (propagated naturally via `?` to preserve line/column info).
pub fn parse_frontmatter(content: &str) -> Result<(HashMap<String, Value>, String)> {
    let mut lines = content.lines().enumerate();

    // Step 1: Verify content starts with `---`.
    match lines.next() {
        Some((_, line)) if line.trim_end() == "---" => {}
        Some((_, line)) if line.strip_prefix('\u{feff}').map(str::trim_end) == Some("---") => {
            return Err(AigentError::Parse {
                message: "content starts with a byte order mark (BOM) before `---`; \
                          save the file as UTF-8 without BOM"
                    .to_string(),
            });
        }
        _ => {
            return Err(AigentError::Parse {
                message: "content does not start with `---`".to_string(),
            });
        }
    }

    // Step 2: Find closing `---` delimiter.
    let mut yaml_end_line = None;
    for (i, line) in &mut lines {
        if line.trim_end() == "---" {
            yaml_end_line = Some(i);
            break;
        }
    }
    let yaml_end_line = yaml_end_line.ok_or_else(|| AigentError::Parse {
        message: "closing `---` delimiter not found".to_string(),
    })?;

    // Step 3: Extract YAML between delimiters and parse.
    // Collect lines 1..yaml_end_line from original content.
    let yaml_str: String = content
        .lines()
        .skip(1)
        .take(yaml_end_line - 1)
        .collect::<Vec<_>>()
        .join("\n");

    crate::yaml_guard::check(&yaml_str).map_err(|why| AigentError::Parse {
        message: format!("frontmatter {why}"),
    })?;

    // The `?` operator converts serde_yaml_ng::Error → AigentError::Yaml via #[from].
    let parsed: Value = serde_yaml_ng::from_str(&yaml_str)?;

    // Step 4: Verify parsed value is a mapping.
    let mapping = match parsed {
        Value::Mapping(m) => m,
        _ => {
            return Err(AigentError::Parse {
                message: "frontmatter YAML is not a mapping".to_string(),
            });
        }
    };

    // Step 5: Convert to HashMap<String, Value>, rejecting non-string keys.
    let mut map = HashMap::new();
    for (k, v) in mapping {
        let key = match k {
            Value::String(s) => s,
            other => {
                return Err(AigentError::Parse {
                    message: format!("frontmatter contains non-string key: {other:?}"),
                });
            }
        };
        map.insert(key, v);
    }

    // Step 6: Extract body (everything after closing `---`).
    // Calculate byte offset of the body.
    let body_lines: Vec<&str> = content.lines().skip(yaml_end_line + 1).collect();
    let body = if body_lines.is_empty() {
        String::new()
    } else {
        // Join with newlines; preserve trailing newline if original had one.
        let joined = body_lines.join("\n");
        if content.ends_with('\n') {
            format!("{joined}\n")
        } else {
            joined
        }
    };

    Ok((map, body))
}

/// Parse optional YAML frontmatter from markdown content.
///
/// If the content starts with `---`, delegates to [`parse_frontmatter`].
/// Otherwise, returns an empty metadata map and the full content as body.
///
/// Used by command file validation where frontmatter is optional.
pub fn parse_optional_frontmatter(content: &str) -> Result<(HashMap<String, Value>, String)> {
    if content.starts_with("---") {
        parse_frontmatter(content)
    } else {
        Ok((HashMap::new(), content.to_string()))
    }
}

/// Known frontmatter keys that map to typed `SkillProperties` fields.
///
/// Used by both the parser (to extract known fields) and the validator
/// (to detect unexpected metadata keys). Single source of truth.
pub const KNOWN_KEYS: &[&str] = &[
    "name",
    "description",
    "license",
    "compatibility",
    "allowed-tools",
];

/// Claude Code extension fields (recognized with `--target claude-code`).
///
/// These fields are not part of the base Agent Skills specification but are
/// recognized by Claude Code (frontmatter reference of the Claude Code skills
/// documentation, checked 2026-12-10). Placed alongside `KNOWN_KEYS` as both
/// define known metadata fields. `when_to_use` is the one field name written
/// with an underscore.
pub const CLAUDE_CODE_KEYS: &[&str] = &[
    "when_to_use",
    "argument-hint",
    "arguments",
    "disable-model-invocation",
    "user-invocable",
    "disallowed-tools",
    "model",
    "effort",
    "context",
    "agent",
    "background",
    "hooks",
    "paths",
    "shell",
];

/// The `allowed-tools` value as one string, or `None` when it has neither accepted form.
///
/// The Agent Skills specification allows a string; Claude Code also reads a YAML
/// list of strings. A list is joined with `", "`, which is unambiguous where a
/// tool pattern such as `Bash(git add *)` contains spaces.
#[must_use]
pub(crate) fn allowed_tools_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Sequence(items) => items
            .iter()
            .map(|item| item.as_str().map(str::trim))
            .collect::<Option<Vec<_>>>()
            .map(|tools| tools.join(", ")),
        _ => None,
    }
}

/// Extract a required string field from metadata.
///
/// Returns `AigentError::Validation` if the key is missing or not a string.
fn require_string(
    metadata: &HashMap<String, Value>,
    key: &str,
) -> std::result::Result<String, AigentError> {
    use crate::diagnostics::{Diagnostic, Severity, E000};
    match metadata.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(AigentError::Validation {
            errors: vec![Diagnostic::new(
                Severity::Error,
                E000,
                format!("`{key}` must be a string"),
            )],
        }),
        None => Err(AigentError::Validation {
            errors: vec![Diagnostic::new(
                Severity::Error,
                E000,
                format!("missing required field `{key}`"),
            )],
        }),
    }
}

/// Extract an optional string field from metadata.
///
/// Returns `AigentError::Validation` if the key exists but is not a string.
fn optional_string(
    metadata: &HashMap<String, Value>,
    key: &str,
) -> std::result::Result<Option<String>, AigentError> {
    use crate::diagnostics::{Diagnostic, Severity, E000};
    match metadata.get(key) {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(AigentError::Validation {
            errors: vec![Diagnostic::new(
                Severity::Error,
                E000,
                format!("`{key}` must be a string"),
            )],
        }),
        None => Ok(None),
    }
}

/// Full pipeline: find file → read → parse → validate required fields → return properties.
///
/// # Errors
///
/// - `AigentError::Parse` if no SKILL.md is found or frontmatter is malformed.
/// - `AigentError::Io` if the file cannot be read.
/// - `AigentError::Yaml` if the YAML has syntax errors.
/// - `AigentError::Validation` if required fields are missing or have wrong types.
pub fn read_properties(dir: &Path) -> Result<SkillProperties> {
    // Step 1: Find SKILL.md.
    let path = find_skill_md(dir).ok_or_else(|| AigentError::Parse {
        message: "SKILL.md not found in directory".to_string(),
    })?;

    // Step 2: Read file with size check.
    let content = read_file_checked(&path)?;

    parse_skill(&content).map(|(properties, _body)| properties)
}

/// Parse `SKILL.md` text into its properties and its markdown body.
///
/// The text form of [`read_properties`] and [`read_body`].
///
/// # Errors
///
/// - `AigentError::Parse` or `AigentError::Yaml` if the frontmatter is malformed.
/// - `AigentError::Validation` if required fields are missing or have wrong types.
pub fn parse_skill(content: &str) -> Result<(SkillProperties, String)> {
    // Step 3: Parse frontmatter.
    let (mut metadata, body) = parse_frontmatter(content)?;

    // Step 4: Extract and validate required fields.
    let name = require_string(&metadata, "name")?;
    let description = require_string(&metadata, "description")?;

    // Step 5: Extract optional string fields.
    let license = optional_string(&metadata, "license")?;
    let compatibility = optional_string(&metadata, "compatibility")?;
    let allowed_tools = match metadata.get("allowed-tools") {
        None => None,
        Some(value) => Some(allowed_tools_text(value).ok_or_else(|| {
            use crate::diagnostics::{Diagnostic, Severity, E000};
            AigentError::Validation {
                errors: vec![Diagnostic::new(
                    Severity::Error,
                    E000,
                    "`allowed-tools` must be a string or a list of strings",
                )],
            }
        })?),
    };

    // Step 6: Remove known keys; remaining entries become metadata.
    for key in KNOWN_KEYS {
        metadata.remove(*key);
    }

    // Step 7: If metadata is empty, set to None.
    let extra = if metadata.is_empty() {
        None
    } else {
        Some(metadata)
    };

    // Step 8: Construct and return.
    let properties = SkillProperties {
        name,
        description,
        license,
        compatibility,
        allowed_tools,
        metadata: extra,
    };
    Ok((properties, body))
}

/// Read the markdown body (post-frontmatter) from a skill directory.
///
/// Locates the SKILL.md file, reads its content, parses the frontmatter,
/// and returns the body portion. Returns `Ok(String::new())` when the
/// file has valid frontmatter but no body after the closing `---`.
///
/// # Errors
///
/// - `AigentError::Parse` if no SKILL.md is found in the directory.
/// - `AigentError::Parse` if the file cannot be read or exceeds 1 MiB.
/// - `AigentError::Yaml` or `AigentError::Parse` if frontmatter parsing fails.
pub fn read_body(dir: &Path) -> Result<String> {
    let path = find_skill_md(dir).ok_or_else(|| AigentError::Parse {
        message: "no SKILL.md found".to_string(),
    })?;
    let content = read_file_checked(&path)?;
    let (_, body) = parse_frontmatter(&content)?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// Write a SKILL.md (uppercase) into a temp dir and return the dir.
    fn write_skill_md(content: &str) -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("SKILL.md"), content).unwrap();
        dir
    }

    // ── find_skill_md tests ──────────────────────────────────────────

    #[test]
    fn find_skill_md_uppercase_exists() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("SKILL.md"), "---\n---\n").unwrap();
        let result = find_skill_md(dir.path());
        assert_eq!(result, Some(dir.path().join("SKILL.md")));
    }

    #[test]
    fn find_skill_md_lowercase_only() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("skill.md"), "---\n---\n").unwrap();
        let result = find_skill_md(dir.path());
        // On case-insensitive filesystems (macOS), the uppercase check
        // succeeds even for a lowercase file, so we just verify it's found.
        assert!(result.is_some());
        let path = result.unwrap();
        assert!(path.is_file());
    }

    #[test]
    fn find_skill_md_prefers_uppercase() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("SKILL.md"), "upper").unwrap();
        // On case-insensitive filesystems both names point to the same file.
        // We verify that when the uppercase file exists, the uppercase path
        // is returned regardless.
        let result = find_skill_md(dir.path());
        assert_eq!(result, Some(dir.path().join("SKILL.md")));
    }

    #[test]
    fn find_skill_md_neither_exists() {
        let dir = tempdir().unwrap();
        let result = find_skill_md(dir.path());
        assert!(result.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn find_skill_md_ignores_symlink() {
        let dir = tempdir().unwrap();
        // Create a real SKILL.md elsewhere and symlink to it.
        let target = dir.path().join("real_skill.md");
        fs::write(&target, "---\nname: test\n---\n").unwrap();
        let link = dir.path().join("SKILL.md");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // find_skill_md should ignore the symlink and return None.
        let result = find_skill_md(dir.path());
        assert!(result.is_none(), "symlinked SKILL.md should be ignored");
    }

    // ── parse_frontmatter tests ──────────────────────────────────────

    #[test]
    fn parse_frontmatter_valid_with_body() {
        let content = "---\nname: my-skill\ndescription: A skill\n---\n# Body\n\nHello world\n";
        let (meta, body) = parse_frontmatter(content).unwrap();
        assert_eq!(meta["name"], Value::String("my-skill".to_string()));
        assert_eq!(meta["description"], Value::String("A skill".to_string()));
        assert!(body.contains("# Body"));
        assert!(body.contains("Hello world"));
    }

    #[test]
    fn parse_frontmatter_valid_with_empty_body() {
        let content = "---\nname: test\n---\n";
        let (meta, body) = parse_frontmatter(content).unwrap();
        assert_eq!(meta["name"], Value::String("test".to_string()));
        assert!(body.is_empty());
    }

    #[test]
    fn parse_frontmatter_no_opening_delimiter() {
        let content = "name: test\n---\n";
        let err = parse_frontmatter(content).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(err.to_string().contains("does not start with"));
    }

    #[test]
    fn parse_frontmatter_missing_closing_delimiter() {
        let content = "---\nname: test\ndescription: foo\n";
        let err = parse_frontmatter(content).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(err.to_string().contains("closing"));
    }

    #[test]
    fn parse_frontmatter_invalid_yaml_syntax() {
        let content = "---\n: :\n  :\n   :\n---\n";
        let err = parse_frontmatter(content).unwrap_err();
        assert!(matches!(err, AigentError::Yaml(_)));
    }

    #[test]
    fn parse_frontmatter_non_mapping_yaml() {
        let content = "---\n- item1\n- item2\n---\n";
        let err = parse_frontmatter(content).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(err.to_string().contains("not a mapping"));
    }

    #[test]
    fn parse_frontmatter_nested_values() {
        let content = "---\nname: test\nconfig:\n  debug: true\n  level: 3\n---\n";
        let (meta, _) = parse_frontmatter(content).unwrap();
        let config = &meta["config"];
        assert!(config.is_mapping());
    }

    #[test]
    fn parse_frontmatter_kebab_case_preserved() {
        let content = "---\nallowed-tools: Bash, Read\n---\n";
        let (meta, _) = parse_frontmatter(content).unwrap();
        assert_eq!(
            meta["allowed-tools"],
            Value::String("Bash, Read".to_string())
        );
        // Verify the key is kebab-case, not snake_case.
        assert!(meta.contains_key("allowed-tools"));
        assert!(!meta.contains_key("allowed_tools"));
    }

    #[test]
    fn parse_frontmatter_trailing_whitespace_on_delimiters() {
        // `trim_end()` means trailing spaces/tabs on `---` lines are tolerated.
        let content = "---  \nname: test\n---\t\nBody\n";
        let (meta, body) = parse_frontmatter(content).unwrap();
        assert_eq!(meta["name"], Value::String("test".to_string()));
        assert!(body.contains("Body"));
    }

    #[test]
    fn parse_frontmatter_non_string_key_rejected() {
        // Integer keys in YAML are rejected as a Parse error.
        let content = "---\n42: value\n---\n";
        let err = parse_frontmatter(content).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(err.to_string().contains("non-string key"));
    }

    #[test]
    fn parse_frontmatter_dashes_in_multiline_value() {
        // A `---` indented inside a YAML multiline value should NOT be
        // treated as the closing delimiter.
        let content = "---\nname: test\ndescription: >\n  This has\n  ---\n  dashes inside\n---\n";
        let (meta, _) = parse_frontmatter(content).unwrap();
        assert_eq!(meta["name"], Value::String("test".to_string()));
        let desc = meta["description"].as_str().unwrap();
        assert!(desc.contains("---"));
    }

    // ── read_properties tests ────────────────────────────────────────

    #[test]
    fn read_properties_valid_all_fields() {
        let content = "\
---
name: my-skill
description: A test skill
license: MIT
compatibility: claude-3
allowed-tools: Bash, Read
env: prod
---
# Body
";
        let dir = write_skill_md(content);
        let props = read_properties(dir.path()).unwrap();
        assert_eq!(props.name, "my-skill");
        assert_eq!(props.description, "A test skill");
        assert_eq!(props.license, Some("MIT".to_string()));
        assert_eq!(props.compatibility, Some("claude-3".to_string()));
        assert_eq!(props.allowed_tools, Some("Bash, Read".to_string()));
        // Extra metadata should contain "env".
        let meta = props.metadata.as_ref().unwrap();
        assert_eq!(meta["env"], Value::String("prod".to_string()));
    }

    #[test]
    fn read_properties_allowed_tools_parsed() {
        let content = "---\nname: test\ndescription: desc\nallowed-tools: Bash, Read\n---\n";
        let dir = write_skill_md(content);
        let props = read_properties(dir.path()).unwrap();
        assert_eq!(props.allowed_tools, Some("Bash, Read".to_string()));
    }

    #[test]
    fn read_properties_known_keys_absent_from_metadata() {
        let content = "\
---
name: test
description: desc
license: MIT
compatibility: claude-3
allowed-tools: Bash
custom-key: value
---
";
        let dir = write_skill_md(content);
        let props = read_properties(dir.path()).unwrap();
        let meta = props.metadata.as_ref().unwrap();
        // Known keys must NOT appear in metadata.
        assert!(!meta.contains_key("name"));
        assert!(!meta.contains_key("description"));
        assert!(!meta.contains_key("license"));
        assert!(!meta.contains_key("compatibility"));
        assert!(!meta.contains_key("allowed-tools"));
        // Unknown key should be in metadata.
        assert!(meta.contains_key("custom-key"));
    }

    #[test]
    fn read_properties_missing_skill_md() {
        let dir = tempdir().unwrap();
        let err = read_properties(dir.path()).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(err.to_string().contains("not found"));
    }

    #[test]
    fn read_properties_missing_name() {
        let content = "---\ndescription: desc\n---\n";
        let dir = write_skill_md(content);
        let err = read_properties(dir.path()).unwrap_err();
        assert!(matches!(err, AigentError::Validation { .. }));
        assert!(err.to_string().contains("name"));
    }

    #[test]
    fn read_properties_missing_description() {
        let content = "---\nname: test\n---\n";
        let dir = write_skill_md(content);
        let err = read_properties(dir.path()).unwrap_err();
        assert!(matches!(err, AigentError::Validation { .. }));
        assert!(err.to_string().contains("description"));
    }

    #[test]
    fn read_properties_required_fields_only() {
        let content = "---\nname: test\ndescription: desc\n---\n";
        let dir = write_skill_md(content);
        let props = read_properties(dir.path()).unwrap();
        assert_eq!(props.name, "test");
        assert_eq!(props.description, "desc");
        assert!(props.license.is_none());
        assert!(props.compatibility.is_none());
        assert!(props.allowed_tools.is_none());
        assert!(props.metadata.is_none());
    }

    #[test]
    fn read_properties_empty_metadata_is_none() {
        // When there are no unknown keys, metadata should be None, not Some({}).
        let content = "---\nname: test\ndescription: desc\nlicense: MIT\n---\n";
        let dir = write_skill_md(content);
        let props = read_properties(dir.path()).unwrap();
        assert!(props.metadata.is_none());
    }

    #[test]
    fn costly_frontmatter_is_not_parsed() {
        let deep = format!("a: {}", "[".repeat(100_000));
        let aliases = format!(
            "a: &a [{}]\nb: [{}]",
            "1,".repeat(10_000),
            "*a,".repeat(10_000)
        );
        let large = format!("a: {}", "x ".repeat(200_000));
        for (yaml, why) in [
            (deep, "too many brackets"),
            (aliases, "too much data"),
            (large, "larger than 256 KiB"),
        ] {
            let content = format!("---\nname: x\n{yaml}\n---\nBody\n");
            let err = parse_frontmatter(&content).unwrap_err();
            assert!(matches!(err, AigentError::Parse { .. }), "{err}");
            assert!(err.to_string().contains(why), "{err}");
        }
    }

    #[test]
    fn brackets_in_the_body_do_not_count() {
        let content = format!("---\nname: x\n---\n{}", "[".repeat(1000));
        assert!(parse_frontmatter(&content).is_ok());
    }

    // ── read_file_checked tests ───────────────────────────────────────

    #[test]
    fn read_file_checked_succeeds_for_normal_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("normal.md");
        fs::write(&path, "hello world").unwrap();
        let content = read_file_checked(&path).unwrap();
        assert_eq!(content, "hello world");
    }

    #[test]
    fn read_file_checked_rejects_oversized_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("huge.md");
        // Create a file that exceeds 1 MiB (1_048_576 bytes).
        let data = vec![b'x'; 1_048_577];
        fs::write(&path, &data).unwrap();
        let err = read_file_checked(&path).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(
            err.to_string().contains("file exceeds 1 MiB size limit"),
            "unexpected error message: {err}"
        );
    }

    #[test]
    fn read_file_checked_allows_exactly_1mib() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("exact.md");
        let data = vec![b'x'; 1_048_576];
        fs::write(&path, &data).unwrap();
        // Exactly 1 MiB should succeed (the check is >, not >=).
        let result = read_file_checked(&path);
        assert!(result.is_ok());
    }

    #[test]
    fn read_file_checked_returns_error_for_nonexistent_file() {
        let path = std::path::Path::new("/nonexistent/path/that/does/not/exist.md");
        let err = read_file_checked(path).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
        assert!(
            err.to_string().contains("cannot read"),
            "unexpected error message: {err}"
        );
    }

    #[test]
    fn read_file_checked_refuses_a_folder() {
        let dir = tempdir().unwrap();
        let err = read_file_checked(dir.path()).unwrap_err();
        assert!(err.to_string().contains("not a regular file"), "{err}");
    }

    #[test]
    fn read_file_checked_refuses_invalid_utf8() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("latin1.md");
        fs::write(&path, [b'a', 0xff, b'b']).unwrap();
        let err = read_file_checked(&path).unwrap_err();
        assert!(err.to_string().contains("not valid UTF-8"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn read_file_checked_follows_a_link_to_a_regular_file() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("real.md"), "hello").unwrap();
        let link = dir.path().join("link.md");
        std::os::unix::fs::symlink("real.md", &link).unwrap();
        assert_eq!(read_file_checked(&link).unwrap(), "hello");
    }

    /// A device reports a size of 0 and never ends.
    #[cfg(unix)]
    #[test]
    fn read_file_checked_refuses_a_device() {
        let dir = tempdir().unwrap();
        let link = dir.path().join("endless.md");
        std::os::unix::fs::symlink("/dev/zero", &link).unwrap();
        for path in [link.as_path(), Path::new("/dev/zero")] {
            let err = read_file_checked(path).unwrap_err();
            assert!(err.to_string().contains("not a regular file"), "{err}");
        }
    }

    /// Opening a FIFO that nobody writes to would wait forever.
    #[cfg(unix)]
    #[test]
    fn read_file_checked_refuses_a_fifo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("pipe.md");
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        if !made.is_ok_and(|status| status.success()) {
            return; // No mkfifo here.
        }
        let err = read_file_checked(&path).unwrap_err();
        assert!(err.to_string().contains("not a regular file"), "{err}");
    }

    // ── read_body tests ───────────────────────────────────────────────

    #[test]
    fn read_body_valid_skill_returns_body() {
        let content = "---\nname: test\ndescription: desc\n---\n# Body\n\nHello world\n";
        let dir = write_skill_md(content);
        let body = read_body(dir.path()).unwrap();
        assert!(body.contains("# Body"));
        assert!(body.contains("Hello world"));
    }

    #[test]
    fn read_body_no_skill_md_returns_err() {
        let dir = tempdir().unwrap();
        let err = read_body(dir.path()).unwrap_err();
        assert!(matches!(err, AigentError::Parse { .. }));
    }

    #[test]
    fn read_body_empty_body_returns_ok_empty() {
        let content = "---\nname: test\ndescription: desc\n---\n";
        let dir = write_skill_md(content);
        let body = read_body(dir.path()).unwrap();
        assert!(body.is_empty());
    }

    #[test]
    fn read_body_error_message_contains_no_skill_md() {
        let dir = tempdir().unwrap();
        let err = read_body(dir.path()).unwrap_err();
        assert!(
            err.to_string().contains("no SKILL.md found"),
            "error message should contain 'no SKILL.md found', got: {}",
            err
        );
    }

    #[test]
    fn allowed_tools_as_a_list_is_joined() {
        let content =
            "---\nname: a\ndescription: b\nallowed-tools:\n  - Bash(git add *)\n  - Read\n---\n";
        let (props, _) = parse_skill(content).unwrap();
        assert_eq!(
            props.allowed_tools.as_deref(),
            Some("Bash(git add *), Read")
        );

        let content = "---\nname: a\ndescription: b\nallowed-tools: Bash Read\n---\n";
        let (props, _) = parse_skill(content).unwrap();
        assert_eq!(props.allowed_tools.as_deref(), Some("Bash Read"));

        for bad in [
            "allowed-tools: 42",
            "allowed-tools:\n  - 1",
            "allowed-tools:\n  a: b",
        ] {
            let content = format!("---\nname: a\ndescription: b\n{bad}\n---\n");
            let err = parse_skill(&content).unwrap_err().to_string();
            assert_eq!(err, "`allowed-tools` must be a string or a list of strings");
        }
    }

    #[test]
    fn byte_order_mark_is_named_in_the_error() {
        let err = parse_frontmatter("\u{feff}---\nname: a\n---\n").unwrap_err();
        assert!(err.to_string().contains("byte order mark"), "{err}");
    }
}
