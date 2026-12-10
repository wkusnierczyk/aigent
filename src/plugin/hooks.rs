//! Hook configuration (`hooks.json`) validation.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::diagnostics::{
    Diagnostic, Severity, H001, H002, H003, H004, H005, H006, H007, H008, H009, H010, H011,
};

/// Valid Claude Code hook event names, from
/// <https://code.claude.com/docs/en/hooks.md#hook-lifecycle>.
const VALID_EVENTS: &[&str] = &[
    "SessionStart",
    "Setup",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PreSkillShellCommand",
    "PreToolUse",
    "PermissionRequest",
    "PermissionDenied",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "MessageDisplay",
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "Stop",
    "StopFailure",
    "TeammateIdle",
    "InstructionsLoaded",
    "ConfigChange",
    "CwdChanged",
    "DirectoryAdded",
    "FileChanged",
    "WorktreeCreate",
    "WorktreeRemove",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "Elicitation",
    "ElicitationResult",
    "SessionEnd",
];

/// Valid hook types.
const VALID_HOOK_TYPES: &[&str] = &["command", "http", "mcp_tool", "prompt", "agent"];

/// Events where prompt hooks are most useful.
const OPTIMAL_PROMPT_EVENTS: &[&str] = &["Stop", "SubagentStop", "UserPromptSubmit", "PreToolUse"];

/// A single hook definition within an event entry.
#[derive(Debug, Deserialize)]
pub struct HookDefinition {
    /// Hook type: `command`, `http`, `mcp_tool`, `prompt` or `agent`.
    #[serde(rename = "type")]
    pub hook_type: Option<String>,
    /// Shell command to execute (for `command` hooks).
    pub command: Option<String>,
    /// Prompt text to inject (for `prompt` and `agent` hooks).
    pub prompt: Option<String>,
    /// Timeout in seconds.
    pub timeout: Option<f64>,
}

/// An event entry containing a matcher and a list of hooks.
#[derive(Debug, Deserialize)]
pub struct HookEntry {
    /// Optional matcher pattern (e.g., tool name glob).
    pub matcher: Option<String>,
    /// List of hook definitions.
    pub hooks: Option<Vec<HookDefinition>>,
}

/// Validate a hooks file, such as `hooks/hooks.json`, at the given path.
///
/// The map of events must be under a top-level `hooks` key: Claude Code does not load
/// a file without it.
///
/// Returns a list of diagnostics. Never panics — parse errors are reported
/// as H001/H002 diagnostics.
#[must_use]
pub fn validate_hooks(path: &Path) -> Vec<Diagnostic> {
    let mut diags = Vec::new();

    // Read file
    let content = match crate::parser::read_file_checked(path) {
        Ok(c) => c,
        Err(e) => {
            diags.push(Diagnostic::new(
                Severity::Error,
                H001,
                format!("cannot read hooks.json: {e}"),
            ));
            return diags;
        }
    };

    // H001: JSON syntax check (phase 1)
    let raw: serde_json::Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => {
            diags.push(Diagnostic::new(
                Severity::Error,
                H001,
                format!("invalid JSON syntax: {e}"),
            ));
            return diags;
        }
    };

    // H002: The events are wrapped in a `hooks` key
    match raw.get("hooks") {
        Some(events) => diags.extend(validate_hook_events(events)),
        // A file may hold only hooks modules.
        None if raw.get("modules").is_some() => {}
        None => diags.push(
            Diagnostic::new(
                Severity::Error,
                H002,
                "no top-level `hooks` key, so Claude Code does not load the file",
            )
            .with_suggestion("Put the events under it: { \"hooks\": { \"Stop\": [...] } }"),
        ),
    }
    diags
}

/// Validate a map of hook events: the `hooks` of a hooks file, or hooks written in
/// the plugin manifest itself.
#[must_use]
pub fn validate_hook_events(events: &serde_json::Value) -> Vec<Diagnostic> {
    let mut diags = Vec::new();

    // H002: Structure check — must be an object of event arrays (phase 2)
    let events: BTreeMap<String, Vec<HookEntry>> = match BTreeMap::deserialize(events) {
        Ok(m) => m,
        Err(e) => {
            diags.push(Diagnostic::new(
                Severity::Error,
                H002,
                format!("invalid hooks structure: {e}"),
            ));
            return diags;
        }
    };

    for (event_name, entries) in &events {
        // H003: Unknown event name
        if !VALID_EVENTS.contains(&event_name.as_str()) {
            diags.push(
                Diagnostic::new(
                    Severity::Error,
                    H003,
                    format!("unknown event name: \"{event_name}\""),
                )
                .with_suggestion(format!("Valid events: {}", VALID_EVENTS.join(", "))),
            );
        }

        for entry in entries {
            // H004: Missing hooks array
            let hooks = match &entry.hooks {
                Some(h) => h,
                None => {
                    diags.push(Diagnostic::new(
                        Severity::Error,
                        H004,
                        format!("hook entry for \"{event_name}\" missing `hooks` array"),
                    ));
                    continue;
                }
            };

            for hook in hooks {
                // H005: Missing type field
                let hook_type = match &hook.hook_type {
                    Some(t) => t.as_str(),
                    None => {
                        diags.push(Diagnostic::new(
                            Severity::Error,
                            H005,
                            format!("hook in \"{event_name}\" missing `type` field"),
                        ));
                        continue;
                    }
                };

                // H006: Unknown hook type
                if !VALID_HOOK_TYPES.contains(&hook_type) {
                    diags.push(
                        Diagnostic::new(
                            Severity::Error,
                            H006,
                            format!("unknown hook type: \"{hook_type}\""),
                        )
                        .with_suggestion(format!("Valid types: {}", VALID_HOOK_TYPES.join(", "))),
                    );
                    continue;
                }

                // H007: Command hook missing command field
                if hook_type == "command" && hook.command.is_none() {
                    diags.push(Diagnostic::new(
                        Severity::Error,
                        H007,
                        format!("command hook in \"{event_name}\" missing `command` field"),
                    ));
                }

                // H008: Prompt or agent hook missing prompt field
                if matches!(hook_type, "prompt" | "agent") && hook.prompt.is_none() {
                    diags.push(Diagnostic::new(
                        Severity::Error,
                        H008,
                        format!("{hook_type} hook in \"{event_name}\" missing `prompt` field"),
                    ));
                }

                // H009: Timeout outside recommended range
                if let Some(timeout) = hook.timeout {
                    if !(5.0..=600.0).contains(&timeout) {
                        diags.push(
                            Diagnostic::new(
                                Severity::Warning,
                                H009,
                                format!("timeout {timeout}s is outside recommended range (5–600s)"),
                            )
                            .with_suggestion("Use a timeout between 5 and 600 seconds"),
                        );
                    }
                }

                // H010: Hardcoded absolute path in command
                if hook_type == "command" {
                    if let Some(cmd) = &hook.command {
                        // /dev/null and the like are the same everywhere.
                        let has_absolute = shell_words(cmd).iter().any(|word| {
                            (word.starts_with('/') || Path::new(word).is_absolute())
                                && !word.starts_with("/dev/")
                        });
                        if has_absolute {
                            diags.push(
                                Diagnostic::new(
                                    Severity::Warning,
                                    H010,
                                    format!("absolute path in command: \"{cmd}\""),
                                )
                                .with_suggestion("Use ${CLAUDE_PLUGIN_ROOT} for portable paths"),
                            );
                        }
                    }
                }

                // H011: Prompt hook on suboptimal event
                if hook_type == "prompt" && !OPTIMAL_PROMPT_EVENTS.contains(&event_name.as_str()) {
                    diags.push(Diagnostic::new(
                        Severity::Info,
                        H011,
                        format!(
                            "prompt hook on \"{event_name}\" — prompt hooks work best on {}",
                            OPTIMAL_PROMPT_EVENTS.join(", ")
                        ),
                    ));
                }
            }
        }
    }

    diags
}

/// Splits a shell command into words and takes their quotes off. Operators separate
/// words like spaces do.
pub(super) fn shell_words(command: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quote = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        let is_separator = c.is_whitespace() || ";|&<>()".contains(c);
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            None if is_separator => words.push(String::new()),
            _ => {
                let c = if c == '\\' && quote != Some('\'') {
                    chars.next()
                } else {
                    Some(c)
                };
                if let Some(word) = words.last_mut() {
                    word.extend(c);
                }
            }
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// Writes a hooks file with these events.
    fn write_hooks(events: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        write_file(&format!("{{ \"hooks\": {events} }}"))
    }

    fn write_file(content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, content).unwrap();
        (dir, path)
    }

    #[test]
    fn valid_hooks_no_errors() {
        let (_dir, path) = write_hooks(
            r#"{
                "PreToolUse": [{
                    "matcher": "Bash",
                    "hooks": [{ "type": "command", "command": "echo test", "timeout": 10 }]
                }]
            }"#,
        );
        let diags = validate_hooks(&path);
        let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    }

    #[test]
    fn invalid_json_h001() {
        let (_dir, path) = write_hooks("{ not json }");
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H001));
    }

    #[test]
    fn invalid_structure_h002() {
        // Valid JSON but not an object of event arrays
        let (_dir, path) = write_hooks(r#"["not", "an", "object"]"#);
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H002));
    }

    #[test]
    fn events_without_wrapper_h002() {
        let (_dir, path) =
            write_file(r#"{ "Stop": [{ "hooks": [{ "type": "command", "command": "echo" }] }] }"#);
        let diags = validate_hooks(&path);
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].code, H002);
        assert!(diags[0].is_error());
    }

    #[test]
    fn other_top_level_keys_accepted() {
        for content in [
            r#"{ "description": "d", "hooks": {} }"#,
            r#"{ "modules": ["./m.js"] }"#,
        ] {
            let (_dir, path) = write_file(content);
            assert!(validate_hooks(&path).is_empty(), "{content}");
        }
    }

    #[test]
    fn every_hook_type_accepted() {
        for hook in [
            r#"{ "type": "http", "url": "https://example.com" }"#,
            r#"{ "type": "mcp_tool", "server": "s", "tool": "t" }"#,
            r#"{ "type": "agent", "prompt": "Check it" }"#,
        ] {
            let (_dir, path) = write_hooks(&format!(
                r#"{{ "PostToolBatch": [{{ "hooks": [{hook}] }}] }}"#
            ));
            assert!(validate_hooks(&path).is_empty(), "{hook}");
        }
        let (_dir, path) = write_hooks(r#"{ "Stop": [{ "hooks": [{ "type": "agent" }] }] }"#);
        assert_eq!(validate_hooks(&path)[0].code, H008);
    }

    #[test]
    fn unknown_event_h003() {
        let (_dir, path) = write_hooks(
            r#"{ "OnSave": [{ "hooks": [{ "type": "command", "command": "echo" }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H003));
    }

    #[test]
    fn missing_hooks_array_h004() {
        let (_dir, path) = write_hooks(r#"{ "PreToolUse": [{ "matcher": "Bash" }] }"#);
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H004));
    }

    #[test]
    fn missing_type_h005() {
        let (_dir, path) =
            write_hooks(r#"{ "PreToolUse": [{ "hooks": [{ "command": "echo test" }] }] }"#);
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H005));
    }

    #[test]
    fn unknown_hook_type_h006() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "script", "command": "echo" }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H006));
    }

    #[test]
    fn command_missing_command_h007() {
        let (_dir, path) =
            write_hooks(r#"{ "PreToolUse": [{ "hooks": [{ "type": "command" }] }] }"#);
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H007));
    }

    #[test]
    fn prompt_missing_prompt_h008() {
        let (_dir, path) = write_hooks(r#"{ "Stop": [{ "hooks": [{ "type": "prompt" }] }] }"#);
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H008));
    }

    #[test]
    fn timeout_out_of_range_h009() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "command", "command": "echo", "timeout": 1 }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H009));
    }

    #[test]
    fn timeout_too_high_h009() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "command", "command": "echo", "timeout": 700 }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H009));
    }

    #[test]
    fn timeout_in_range_no_h009() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "command", "command": "echo", "timeout": 30 }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(!diags.iter().any(|d| d.code == H009));
    }

    #[test]
    fn absolute_path_h010() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "command", "command": "/usr/bin/test" }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H010));
    }

    #[test]
    fn no_h010_for_devices_and_quoted_text() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "command", "command": "f=\"$(jq -r '.a // empty')\"; jq '.a // 1' > /dev/null" }] }] }"#,
        );
        assert!(validate_hooks(&path).is_empty());
    }

    #[test]
    fn shell_words_take_quotes_off() {
        for (command, words) in [
            (r#"bash "${R}"/a.sh -x"#, vec!["bash", "${R}/a.sh", "-x"]),
            (
                r#"'a b' "c \"d\"";e|f>g"#,
                vec!["a b", "c \"d\"", "e", "f", "g"],
            ),
            (r"a\ b '\'", vec!["a b", "\\"]),
            ("", vec![]),
        ] {
            assert_eq!(shell_words(command), words, "{command}");
        }
    }

    #[test]
    fn relative_path_no_h010() {
        let (_dir, path) = write_hooks(
            r#"{ "PreToolUse": [{ "hooks": [{ "type": "command", "command": "./scripts/test.sh" }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(!diags.iter().any(|d| d.code == H010));
    }

    #[test]
    fn prompt_on_suboptimal_event_h011() {
        let (_dir, path) = write_hooks(
            r#"{ "SessionStart": [{ "hooks": [{ "type": "prompt", "prompt": "Be careful" }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(diags.iter().any(|d| d.code == H011));
    }

    #[test]
    fn prompt_on_optimal_event_no_h011() {
        let (_dir, path) = write_hooks(
            r#"{ "Stop": [{ "hooks": [{ "type": "prompt", "prompt": "Review output" }] }] }"#,
        );
        let diags = validate_hooks(&path);
        assert!(!diags.iter().any(|d| d.code == H011));
    }

    #[test]
    fn nonexistent_file_returns_h001() {
        let diags = validate_hooks(Path::new("/nonexistent/hooks.json"));
        assert!(diags.iter().any(|d| d.code == H001));
    }

    #[test]
    fn all_valid_events_accepted() {
        for event in VALID_EVENTS {
            let json = format!(
                r#"{{ "{event}": [{{ "hooks": [{{ "type": "command", "command": "echo" }}] }}] }}"#
            );
            let (_dir, path) = write_hooks(&json);
            let diags = validate_hooks(&path);
            assert!(
                !diags.iter().any(|d| d.code == H003),
                "event {event} should be valid"
            );
        }
    }
}
