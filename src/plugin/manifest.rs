//! Plugin manifest (`plugin.json`) validation.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use super::layout::{self, Entry};
use crate::diagnostics::{
    Diagnostic, Severity, P001, P002, P003, P004, P005, P008, P009, P010, P012, P013,
};

/// Regex for valid kebab-case names: lowercase letters, digits, hyphens.
static KEBAB_CASE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9]*(-[a-z0-9]+)*$").expect("kebab-case regex"));

/// Regex for semver: x.y.z (no pre-release/build metadata).
static SEMVER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$").expect("semver regex"));

/// Regex for detecting hardcoded credentials in string values.
static CREDENTIAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(api[_-]?key|token|secret|password|credential)\s*[:=]\s*["'][^"']+["']"#)
        .expect("credential regex")
});

/// Regex for a JSON key that names a credential, such as `API_KEY`, `githubToken`
/// or `client_secret`. The word must end the key, so `TOKEN_FILE` does not match.
static CREDENTIAL_KEY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(api[_-]?key|access[_-]?key|private[_-]?key|token|secret|password|passwd|credential|authorization)s?$",
    )
    .expect("credential key regex")
});

/// Regex for the prefixes that common providers give their tokens (Anthropic,
/// OpenAI, GitHub, GitLab, Slack, AWS, Google).
static TOKEN_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(sk-ant-[A-Za-z0-9_-]{8,}|sk-(proj-)?[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|glpat-[A-Za-z0-9_-]{16,}|xox[abprs]-[A-Za-z0-9-]{10,}|A[KS]IA[0-9A-Z]{16}|AIza[A-Za-z0-9_-]{30,})",
    )
    .expect("token prefix regex")
});

/// Recommended metadata fields that improve discoverability.
const RECOMMENDED_FIELDS: &[(&str, &str)] = &[
    ("author", "Add an author field for attribution"),
    ("homepage", "Add a homepage URL for documentation"),
    ("license", "Add a license field for legal clarity"),
];

/// Author field: either a simple string or a detailed object.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum AuthorField {
    /// Simple string author (e.g., `"Jane Doe"`).
    Simple(String),
    /// Detailed author with name and optional URL.
    Detailed {
        /// Author name.
        name: String,
        /// Author URL.
        url: Option<String>,
    },
}

/// Parsed plugin manifest from `plugin.json`.
#[derive(Debug, Deserialize)]
pub struct PluginManifest {
    /// Plugin name (required).
    pub name: Option<String>,
    /// Plugin description.
    pub description: Option<String>,
    /// Plugin version (semver).
    pub version: Option<String>,
    /// Plugin author.
    pub author: Option<AuthorField>,
    /// Project homepage URL.
    pub homepage: Option<String>,
    /// Source repository URL.
    pub repository: Option<String>,
    /// License identifier.
    pub license: Option<String>,
    /// Search keywords.
    pub keywords: Option<Vec<String>>,
    /// Command files and folders: a path, a list of paths or a map of commands.
    pub commands: Option<serde_json::Value>,
    /// Agent files: a path or a list of paths.
    pub agents: Option<serde_json::Value>,
    /// Skill folders: a path or a list of paths.
    pub skills: Option<serde_json::Value>,
    /// Hooks: the path of a file, inline hooks, or a list of either.
    pub hooks: Option<serde_json::Value>,
    /// MCP servers: the path of a file, inline servers, or a list of either.
    #[serde(rename = "mcpServers")]
    pub mcp_servers: Option<serde_json::Value>,
    /// Output styles: a path or a list of paths.
    #[serde(rename = "outputStyles")]
    pub output_styles: Option<serde_json::Value>,
    /// LSP servers: the path of a file, inline servers, or a list of either.
    #[serde(rename = "lspServers")]
    pub lsp_servers: Option<serde_json::Value>,
}

/// Validate a `plugin.json` file at the given path.
///
/// Component paths are relative to the plugin root: the folder that holds the
/// manifest, or its parent when that folder is `.claude-plugin/`, where the manifest
/// belongs.
///
/// Returns a list of diagnostics (errors, warnings, info). Never panics or
/// fails — parse errors are reported as P001 diagnostics.
#[must_use]
pub fn validate_manifest(path: &Path) -> Vec<Diagnostic> {
    let mut diags = Vec::new();

    // Read file
    let content = match crate::parser::read_file_checked(path) {
        Ok(c) => c,
        Err(e) => {
            diags.push(Diagnostic::new(
                Severity::Error,
                P001,
                format!("cannot read plugin.json: {e}"),
            ));
            return diags;
        }
    };

    // P001: JSON syntax check
    let raw: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => {
            diags.push(Diagnostic::new(
                Severity::Error,
                P001,
                format!("invalid JSON syntax: {e}"),
            ));
            return diags;
        }
    };

    // Deserialize into typed struct
    let manifest: PluginManifest = match serde_json::from_value(raw.clone()) {
        Ok(m) => m,
        Err(e) => {
            diags.push(Diagnostic::new(
                Severity::Error,
                P001,
                format!("invalid manifest structure: {e}"),
            ));
            // The checks that need only the JSON still run: a field of the wrong
            // type must not hide a path that leaves the plugin or a credential.
            check_untyped(path, &raw, &mut diags);
            return diags;
        }
    };

    // P002: name field missing
    let name = match &manifest.name {
        Some(n) if !n.is_empty() => n.as_str(),
        Some(_) => {
            diags.push(
                Diagnostic::new(Severity::Error, P002, "`name` must not be empty")
                    .with_field("name"),
            );
            ""
        }
        None => {
            diags.push(
                Diagnostic::new(Severity::Error, P002, "missing required field `name`")
                    .with_field("name"),
            );
            ""
        }
    };

    // P003: name not kebab-case
    if !name.is_empty() && !KEBAB_CASE_RE.is_match(name) {
        diags.push(
            Diagnostic::new(
                Severity::Error,
                P003,
                format!("`name` is not valid kebab-case: \"{name}\""),
            )
            .with_field("name")
            .with_suggestion("Use lowercase letters, digits, and hyphens (e.g., \"my-plugin\")"),
        );
    }

    // P004: version not semver
    if let Some(version) = &manifest.version {
        if !SEMVER_RE.is_match(version) {
            diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    P004,
                    format!("`version` is not valid semver: \"{version}\""),
                )
                .with_field("version")
                .with_suggestion("Use x.y.z format (e.g., \"1.0.0\")"),
            );
        }
    }

    // P005: description empty or missing
    match &manifest.description {
        Some(d) if d.trim().is_empty() => {
            diags.push(
                Diagnostic::new(Severity::Warning, P005, "`description` is empty")
                    .with_field("description"),
            );
        }
        None => {
            diags.push(
                Diagnostic::new(Severity::Warning, P005, "missing `description` field")
                    .with_field("description"),
            );
        }
        Some(_) => {}
    }

    // P012: manifest where Claude Code does not read it
    let folder = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let is_in_place = folder
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == layout::MANIFEST_DIR);
    if !is_in_place {
        diags.push(
            Diagnostic::new(
                Severity::Warning,
                P012,
                "Claude Code ignores a plugin.json outside `.claude-plugin/`",
            )
            .with_suggestion("Move it to .claude-plugin/plugin.json under the plugin root"),
        );
    }

    check_untyped(path, &raw, &mut diags);

    // P010: recommended fields
    for (field, suggestion) in RECOMMENDED_FIELDS {
        if raw.get(field).is_none() {
            diags.push(
                Diagnostic::new(
                    Severity::Info,
                    P010,
                    format!("missing recommended field `{field}`"),
                )
                .with_field(field)
                .with_suggestion(*suggestion),
            );
        }
    }

    diags
}

/// The checks that read the JSON as it is, whatever the types of its other fields:
/// component paths (P006, P007, P011, P013), credentials (P008) and insecure MCP
/// server URLs (P009).
fn check_untyped(path: &Path, raw: &serde_json::Value, diags: &mut Vec<Diagnostic>) {
    // P006/P007/P011/P013: component paths
    let root = layout::root_of_manifest(path);
    for field in layout::FIELDS {
        for entry in layout::entries(raw, field) {
            match entry {
                Entry::Path(value) => {
                    diags.extend(layout::check_path(&root, field, value).err());
                }
                Entry::Inline(_) => {}
                Entry::Invalid => diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        P013,
                        format!("`{}` has a value that Claude Code rejects", field.name),
                    )
                    .with_field(field.name)
                    .with_suggestion(layout::accepted_forms(field)),
                ),
            }
        }
    }

    // P008: credential scanning (scan all string values in the JSON)
    scan_credentials(raw, diags, &mut Vec::new());

    // P009: insecure MCP server URLs
    for entry in layout::entries(raw, &layout::MCP_SERVERS) {
        let Entry::Inline(servers) = entry else {
            continue;
        };
        for (server_name, config) in servers.as_object().into_iter().flatten() {
            if let Some(url) = config.get("url").and_then(|u| u.as_str()) {
                let url_lower = url.to_ascii_lowercase();
                if url_lower.starts_with("http://") || url_lower.starts_with("ws://") {
                    diags.push(
                        Diagnostic::new(
                            Severity::Warning,
                            P009,
                            format!("MCP server \"{server_name}\" uses insecure URL: \"{url}\""),
                        )
                        .with_field("mcpServers")
                        .with_suggestion("Use HTTPS or WSS for secure communication"),
                    );
                }
            }
        }
    }
}

/// Recursively scan all string values in a JSON tree for credential patterns.
///
/// A string is reported when it holds `key = "value"` text, when it carries the
/// prefix of a well-known token, or when its own key names a credential (the usual
/// form in JSON, such as `"API_KEY": "..."` under `env`). Tracks the JSON path for
/// actionable diagnostic messages; the value itself is never repeated.
fn scan_credentials(
    value: &serde_json::Value,
    diags: &mut Vec<Diagnostic>,
    path: &mut Vec<String>,
) {
    scan_credentials_under(value, None, diags, path);
}

/// [`scan_credentials`], with the object key that `value` (or the list it is in) has.
fn scan_credentials_under(
    value: &serde_json::Value,
    key: Option<&str>,
    diags: &mut Vec<Diagnostic>,
    path: &mut Vec<String>,
) {
    match value {
        serde_json::Value::String(s) => {
            let named = key.is_some_and(|k| CREDENTIAL_KEY_RE.is_match(k)) && is_literal(s);
            if named || CREDENTIAL_RE.is_match(s) || TOKEN_PREFIX_RE.is_match(s) {
                let location = if path.is_empty() {
                    String::new()
                } else {
                    format!(" at `{}`", path.join(""))
                };
                diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        P008,
                        format!("possible hardcoded credential detected{location}"),
                    )
                    .with_suggestion(
                        "Use a reference such as ${API_KEY} to an environment variable, or a secrets manager, instead of an inline credential",
                    ),
                );
            }
        }
        serde_json::Value::Object(map) => {
            for (key, v) in map {
                let segment = if path.is_empty() {
                    key.clone()
                } else {
                    format!(".{key}")
                };
                path.push(segment);
                scan_credentials_under(v, Some(key), diags, path);
                path.pop();
            }
        }
        serde_json::Value::Array(arr) => {
            for (idx, v) in arr.iter().enumerate() {
                path.push(format!("[{idx}]"));
                scan_credentials_under(v, key, diags, path);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Whether the value of a credential key is written out, rather than left empty,
/// taken from a variable (`${TOKEN}`, `$TOKEN`) or a plain number or switch.
fn is_literal(value: &str) -> bool {
    let value = value.trim();
    !(value.is_empty()
        || value.contains("${")
        || value.starts_with('$')
        || value.chars().all(|c| c.is_ascii_digit())
        || value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("false"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::{P006, P007, P011};
    use std::fs;
    use tempfile::tempdir;

    /// Write a plugin.json to a temp dir and return (dir, path).
    fn write_manifest(content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("plugin.json");
        fs::write(&path, content).unwrap();
        (dir, path)
    }

    #[test]
    fn valid_manifest_no_errors() {
        let (_dir, path) = write_manifest(
            r#"{
                "name": "my-plugin",
                "description": "A test plugin",
                "version": "1.0.0",
                "author": { "name": "Test", "url": "https://example.com" },
                "homepage": "https://example.com",
                "license": "MIT"
            }"#,
        );
        let diags = validate_manifest(&path);
        let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    }

    #[test]
    fn invalid_json_p001() {
        let (_dir, path) = write_manifest("{ not json }");
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P001));
    }

    #[test]
    fn missing_name_p002() {
        let (_dir, path) = write_manifest(r#"{ "description": "test" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P002));
    }

    #[test]
    fn empty_name_p002() {
        let (_dir, path) = write_manifest(r#"{ "name": "" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P002));
    }

    #[test]
    fn invalid_name_p003() {
        let (_dir, path) = write_manifest(r#"{ "name": "My Plugin" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P003));
    }

    #[test]
    fn uppercase_name_p003() {
        let (_dir, path) = write_manifest(r#"{ "name": "MyPlugin" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P003));
    }

    #[test]
    fn valid_kebab_name_no_p003() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "my-plugin", "description": "test", "author": "x", "homepage": "x", "license": "MIT" }"#,
        );
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P003));
    }

    #[test]
    fn invalid_version_p004() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "version": "1.0" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P004));
    }

    #[test]
    fn valid_version_no_p004() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "version": "1.2.3" }"#);
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P004));
    }

    #[test]
    fn missing_description_p005() {
        let (_dir, path) = write_manifest(r#"{ "name": "test" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P005));
    }

    #[test]
    fn empty_description_p005() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "description": "  " }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P005));
    }

    #[test]
    fn absolute_path_p006() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "commands": "/usr/local/cmds" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P006));
    }

    #[test]
    fn nonexistent_path_p007() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "commands": "./nonexistent-dir" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P007));
    }

    #[test]
    fn existing_path_no_p007() {
        let dir = tempdir().unwrap();
        let cmds_dir = dir.path().join("my-commands");
        fs::create_dir(&cmds_dir).unwrap();
        let path = dir.path().join("plugin.json");
        fs::write(&path, r#"{ "name": "test", "commands": "./my-commands" }"#).unwrap();
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P007));
    }

    #[test]
    fn paths_are_relative_to_the_plugin_root() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("commands")).unwrap();
        fs::create_dir(root.join(".claude-plugin")).unwrap();
        fs::create_dir(root.join(".claude-plugin/inner")).unwrap();
        let path = root.join(".claude-plugin/plugin.json");
        let codes = |commands: &str| -> Vec<_> {
            let json = format!(r#"{{ "name": "test", "commands": "{commands}" }}"#);
            fs::write(&path, json).unwrap();
            let diags = validate_manifest(&path);
            let errors = diags.into_iter().filter(Diagnostic::is_error);
            errors.map(|d| d.code).collect()
        };
        assert!(codes("./commands").is_empty());
        assert_eq!(codes("./inner"), [P007]);
        // The root is no reason to allow `..`.
        assert_eq!(codes("../commands"), [P011]);
        assert_eq!(codes("./.claude-plugin/../commands"), [P011]);
    }

    #[test]
    fn misplaced_manifest_p012() {
        let (_dir, path) = write_manifest(r#"{ "name": "test" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P012 && d.is_warning()));

        let dir = path.parent().unwrap().join(".claude-plugin");
        fs::create_dir(&dir).unwrap();
        fs::rename(&path, dir.join("plugin.json")).unwrap();
        let diags = validate_manifest(&dir.join("plugin.json"));
        assert!(!diags.iter().any(|d| d.code == P012));
    }

    #[test]
    fn every_component_form_accepted() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.md"), "").unwrap();
        let path = dir.path().join("plugin.json");
        let json = r#"{
            "name": "test",
            "commands": { "a": { "source": "./a.md" }, "b": { "content": "Hi" } },
            "agents": ["./a.md"],
            "skills": ["."],
            "hooks": [{ "Stop": [] }],
            "mcpServers": ["https://example.com/a.mcpb", { "s": { "url": "http://example.com" } }],
            "lspServers": { "s": {} }
        }"#;
        fs::write(&path, json).unwrap();
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(Diagnostic::is_error), "{diags:?}");
        assert!(diags.iter().any(|d| d.code == P009));

        fs::write(&path, r#"{ "name": "test", "agents": 3 }"#).unwrap();
        assert!(validate_manifest(&path).iter().any(|d| d.code == P013));
    }

    #[test]
    fn credential_detection_p008() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "config": { "value": "api_key: 'sk-1234abcd'" } }"#,
        );
        let diags = validate_manifest(&path);
        let p008 = diags.iter().find(|d| d.code == P008);
        assert!(p008.is_some());
        assert!(
            p008.unwrap().message.contains("config.value"),
            "P008 should include JSON path: {}",
            p008.unwrap().message
        );
    }

    #[test]
    fn no_credential_false_positive() {
        let (_dir, path) =
            write_manifest(r#"{ "name": "test", "description": "Uses API key rotation" }"#);
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P008));
    }

    /// A made-up token: the prefix of a provider and a filler, joined here so that
    /// no scanner takes the source for a real credential.
    fn fake_token(prefix: &str) -> String {
        format!("{prefix}{}", "notARealToken0000".repeat(3))
    }

    fn p008_messages(manifest: &serde_json::Value) -> Vec<String> {
        let (_dir, path) = write_manifest(&manifest.to_string());
        validate_manifest(&path)
            .into_iter()
            .filter(|d| d.code == P008)
            .map(|d| d.message)
            .collect()
    }

    #[test]
    fn credential_under_a_credential_key_p008() {
        let messages = p008_messages(&serde_json::json!({
            "name": "test",
            "mcpServers": { "x": {
                "command": "server",
                "env": { "API_KEY": "invented-value", "GITHUB_TOKEN": "also-invented" },
                "headers": { "Authorization": "Bearer invented" }
            } }
        }));
        for location in [
            "mcpServers.x.env.API_KEY",
            "mcpServers.x.env.GITHUB_TOKEN",
            "mcpServers.x.headers.Authorization",
        ] {
            assert!(
                messages.iter().any(|m| m.contains(location)),
                "{location}: {messages:?}"
            );
        }
        assert_eq!(messages.len(), 3, "{messages:?}");
        assert!(
            messages.iter().all(|m| !m.contains("invented")),
            "the value must not be repeated: {messages:?}"
        );
    }

    #[test]
    fn credential_key_with_a_reference_is_not_p008() {
        let messages = p008_messages(&serde_json::json!({
            "name": "test",
            "mcpServers": { "x": { "env": {
                "API_KEY": "${API_KEY}",
                "GITHUB_TOKEN": "$GITHUB_TOKEN",
                "AUTHORIZATION": "Bearer ${TOKEN}",
                "PASSWORD": "",
                "MAX_TOKENS": "4096",
                "TOKEN_FILE": "/run/secrets/token"
            } } },
            "keywords": ["token", "secret"]
        }));
        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn token_prefixes_p008() {
        for prefix in [
            "sk-ant-api03-",
            "sk-proj-",
            "ghp_",
            "gho_",
            "github_pat_",
            "glpat-",
            "xoxb-",
            "AIza",
        ] {
            let messages = p008_messages(&serde_json::json!({
                "name": "test",
                "mcpServers": { "x": { "args": ["--auth", fake_token(prefix)] } }
            }));
            assert_eq!(messages.len(), 1, "{prefix}: {messages:?}");
            assert!(messages[0].contains("mcpServers.x.args[1]"), "{messages:?}");
        }
        let messages = p008_messages(&serde_json::json!({
            "name": "test",
            "description": "Shows sk-ant- and ghp_ prefixes, a task-list and a risk-assessment"
        }));
        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn type_error_does_not_hide_paths_and_credentials() {
        let messages = |manifest: serde_json::Value| -> Vec<(String, String)> {
            let (_dir, path) = write_manifest(&manifest.to_string());
            validate_manifest(&path)
                .into_iter()
                .map(|d| (d.code.to_string(), d.message))
                .collect()
        };
        let diags = messages(serde_json::json!({
            "name": "test",
            "keywords": "a",
            "commands": "../../x",
            "agents": 3,
            "mcpServers": { "x": {
                "url": "http://example.com",
                "env": { "API_KEY": "invented-value" }
            } }
        }));
        let codes: Vec<&str> = diags.iter().map(|(code, _)| code.as_str()).collect();
        for code in [P001, P008, P009, P011, P013] {
            assert!(codes.contains(&code), "{code} missing: {diags:?}");
        }
    }

    #[test]
    fn insecure_mcp_url_p009() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "mcpServers": { "local": { "url": "http://localhost:3000" } } }"#,
        );
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P009));
    }

    #[test]
    fn insecure_ws_url_p009() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "mcpServers": { "ws-server": { "url": "ws://localhost:8080" } } }"#,
        );
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P009));
    }

    #[test]
    fn insecure_url_case_insensitive_p009() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "mcpServers": { "mixed": { "url": "HTTP://localhost:3000" } } }"#,
        );
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P009));
    }

    #[test]
    fn secure_mcp_url_no_p009() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "mcpServers": { "remote": { "url": "https://api.example.com" } } }"#,
        );
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P009));
    }

    #[test]
    fn missing_recommended_fields_p010() {
        let (_dir, path) = write_manifest(r#"{ "name": "test" }"#);
        let diags = validate_manifest(&path);
        let p010s: Vec<_> = diags.iter().filter(|d| d.code == P010).collect();
        assert_eq!(p010s.len(), 3); // author, homepage, license
    }

    #[test]
    fn all_recommended_fields_no_p010() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "author": "x", "homepage": "x", "license": "MIT" }"#,
        );
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P010));
    }

    #[test]
    fn nonexistent_file_returns_p001() {
        let diags = validate_manifest(Path::new("/nonexistent/plugin.json"));
        assert!(diags.iter().any(|d| d.code == P001));
    }

    #[test]
    fn author_simple_string_accepted() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "author": "Jane Doe", "homepage": "x", "license": "MIT" }"#,
        );
        let diags = validate_manifest(&path);
        assert!(!diags
            .iter()
            .any(|d| d.code == P010 && d.field == Some("author")));
    }

    #[test]
    fn author_detailed_accepted() {
        let (_dir, path) = write_manifest(
            r#"{ "name": "test", "author": { "name": "Jane", "url": "https://x.com" }, "homepage": "x", "license": "MIT" }"#,
        );
        let diags = validate_manifest(&path);
        assert!(!diags
            .iter()
            .any(|d| d.code == P010 && d.field == Some("author")));
    }

    #[test]
    fn path_traversal_p011() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "commands": "../outside/cmds" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P011));
    }

    #[test]
    fn embedded_traversal_p011() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "agents": "sub/../agents" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P011));
    }

    #[test]
    fn dot_slash_no_traversal() {
        let dir = tempdir().unwrap();
        let cmds = dir.path().join("my-commands");
        fs::create_dir(&cmds).unwrap();
        let path = dir.path().join("plugin.json");
        fs::write(&path, r#"{ "name": "test", "commands": "./my-commands" }"#).unwrap();
        let diags = validate_manifest(&path);
        assert!(!diags.iter().any(|d| d.code == P011));
    }

    #[test]
    fn traversal_skips_existence_check() {
        // P011 should NOT also produce P007
        let (_dir, path) = write_manifest(r#"{ "name": "test", "commands": "../escape" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P011));
        assert!(
            !diags.iter().any(|d| d.code == P007),
            "traversal should skip P007"
        );
    }

    #[test]
    fn absolute_path_still_p006() {
        let (_dir, path) = write_manifest(r#"{ "name": "test", "commands": "/usr/local/cmds" }"#);
        let diags = validate_manifest(&path);
        assert!(diags.iter().any(|d| d.code == P006));
        // Should NOT trigger P011 since it's caught by P006 first
        assert!(!diags.iter().any(|d| d.code == P011));
    }
}
