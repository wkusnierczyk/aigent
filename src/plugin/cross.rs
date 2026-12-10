//! Cross-component consistency checks for plugin directories.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use super::hooks::shell_words;
use super::layout::{PluginFile, PluginLayout};
use crate::diagnostics::{Diagnostic, Severity, P014, X001, X002, X003, X004, X005, X006};

/// Default token budget threshold for all skills combined.
const TOKEN_BUDGET_THRESHOLD: usize = 50_000;

/// Files that are never considered orphaned in component directories.
const IGNORED_FILES: &[&str] = &[".gitkeep", "README.md", "readme.md", ".DS_Store"];

/// A discovered component with its name and type.
#[derive(Debug)]
struct Component {
    name: String,
    kind: &'static str,
}

/// Run cross-component consistency checks on a plugin directory.
///
/// Takes the plugin root directory and returns diagnostics about the components in
/// their default locations and those that the manifest names.
#[must_use]
pub fn validate_cross_component(root: &Path) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let layout = PluginLayout::read(root);
    let root = layout.root.as_path();

    for (dir_name, kind, files) in [
        ("agents", "agent", &layout.agents),
        ("commands", "command", &layout.commands),
    ] {
        if layout.scans_default(dir_name) {
            let complete = !skipped(&layout, dir_name);
            check_flat_dir(root, dir_name, kind, files, complete, &mut diags);
        }
    }

    // X001: the default skills folder exists but contains no skills
    let skills_dir = layout.scans_default("skills").then(|| root.join("skills"));
    if let Some(entries) = skills_dir.and_then(|dir| std::fs::read_dir(dir).ok()) {
        let subdirs: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        if skipped(&layout, "skills") {
            // Nothing can be said about folders that were not looked into.
        } else if subdirs.is_empty() {
            diags.push(Diagnostic::new(
                Severity::Info,
                X001,
                "`skills/` directory exists but contains no skill subdirectories".to_string(),
            ));
        } else if !subdirs.iter().any(|p| p.join("SKILL.md").exists()) {
            diags.push(Diagnostic::new(
                Severity::Info,
                X001,
                "`skills/` directory has subdirectories but none contain SKILL.md".to_string(),
            ));
        }
    }

    // X002: Hook command references script that doesn't exist
    for file in &layout.hooks {
        if let Ok(content) = crate::parser::read_file_checked(&file.path) {
            if let Ok(raw) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(events) = raw.get("hooks") {
                    check_hook_script_paths(events, root, &mut diags);
                }
            }
        }
    }
    for events in &layout.inline_hooks {
        check_hook_script_paths(events, root, &mut diags);
    }

    // Component names for X004/X006, from file and directory names
    let mut all_components: Vec<Component> = Vec::new();
    for (kind, files) in [
        ("agent", &layout.agents),
        ("command", &layout.commands),
        ("skill", &layout.skills),
    ] {
        if kind == "command" {
            if let Some(names) = layout.mapped_command_names() {
                all_components.extend(names.into_iter().map(|name| Component {
                    name: name.to_string(),
                    kind,
                }));
                continue;
            }
        }
        all_components.extend(files.iter().filter_map(|file| {
            // The folder of a skill in the plugin root is not named after it.
            let name = if file.path == root {
                crate::parser::read_properties(root).ok()?.name
            } else if kind == "skill" {
                file.path.file_name()?.to_string_lossy().into_owned()
            } else if let Some(nested) = file.label.strip_prefix(&format!("{kind}s/")) {
                // As Claude Code names them: agents/team/one.md is `team:one`.
                nested.trim_end_matches(".md").replace('/', ":")
            } else {
                file.path.file_stem()?.to_string_lossy().into_owned()
            };
            Some(Component { name, kind })
        }));
    }

    // X004: Naming inconsistency — check if some components use kebab-case
    // and others don't
    check_naming_consistency(&all_components, &mut diags);

    // X005: Total token budget across all skills
    check_token_budget(&layout.skills, &mut diags);

    // X006: Duplicate component names across types
    check_duplicate_names(&all_components, &mut diags);

    diags
}

/// True if part of a default folder was not searched, which the layout reports.
fn skipped(layout: &PluginLayout, dir_name: &str) -> bool {
    let inside = |label: &str| {
        label
            .strip_prefix(dir_name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut faults = layout.faults.iter();
    faults.any(|(label, diag)| diag.code == P014 && inside(label))
}

/// Checks a default folder of `.md` files, agents or commands: X001 when there are
/// none, X003 for other files. `complete` is false if part of the folder was not
/// searched, so that it cannot be called empty.
fn check_flat_dir(
    root: &Path,
    dir_name: &str,
    kind: &str,
    files: &[PluginFile],
    complete: bool,
    diags: &mut Vec<Diagnostic>,
) {
    // The layout reports a folder that cannot be read.
    let Ok(entries) = std::fs::read_dir(root.join(dir_name)) else {
        return;
    };

    if files.is_empty() && complete {
        diags.push(Diagnostic::new(
            Severity::Info,
            X001,
            format!("`{dir_name}/` directory exists but contains no .md files"),
        ));
    }

    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if IGNORED_FILES.contains(&file_name.as_str()) {
            continue;
        }
        if path.is_file() && path.extension().is_none_or(|e| e != "md") {
            diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    X003,
                    format!("orphaned file in `{dir_name}/`: \"{file_name}\""),
                )
                .with_suggestion(format!("Remove it or convert to .md if it's a {kind} file")),
            );
        }
    }
}

/// Check if hook commands reference scripts that don't exist on disk.
fn check_hook_script_paths(events: &serde_json::Value, root: &Path, diags: &mut Vec<Diagnostic>) {
    let list = |value: Option<&serde_json::Value>| -> Vec<serde_json::Value> {
        value
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let Some(events) = events.as_object() else {
        return;
    };
    let entries = events.values().flat_map(|entries| list(Some(entries)));
    for hook in entries.flat_map(|entry| list(entry.get("hooks"))) {
        if hook.get("type").and_then(|t| t.as_str()) != Some("command") {
            continue;
        }
        let Some(command) = hook.get("command").and_then(|c| c.as_str()) else {
            continue;
        };
        // With `args`, the command is run as it is, without a shell.
        let words = match hook.get("args").and_then(|a| a.as_array()) {
            Some(args) => std::iter::once(command)
                .chain(args.iter().filter_map(|arg| arg.as_str()))
                .map(String::from)
                .collect(),
            None => shell_words(command),
        };
        // The first path is the script, possibly after an interpreter like "bash".
        // Other words that start with ./ are more likely files of the project.
        let relative = words.first().and_then(|word| word.strip_prefix("./"));
        let in_plugin = || words.iter().find_map(|word| after_plugin_root(word));
        let Some(script) = relative.or_else(in_plugin).filter(|path| is_plain(path)) else {
            continue;
        };
        if !root.join(script).exists() {
            diags.push(
                Diagnostic::new(
                    Severity::Error,
                    X002,
                    format!("hook command references missing script: \"{command}\""),
                )
                .with_suggestion("Ensure the script exists at the referenced path"),
            );
        }
    }
}

/// The path relative to the plugin root, in a word of a command that names one.
fn after_plugin_root(word: &str) -> Option<&str> {
    word.strip_prefix("${CLAUDE_PLUGIN_ROOT}/")
        .or_else(|| word.strip_prefix("$CLAUDE_PLUGIN_ROOT/"))
        .map(|path| path.trim_start_matches('/'))
}

/// False for paths that only the shell can resolve, and for those with `..`, which
/// may lead outside the plugin.
fn is_plain(path: &str) -> bool {
    !path.contains(['$', '`', '*', '?', '[', '{', '~'])
        && path.split(['/', '\\']).all(|part| part != "..")
}

/// Simple kebab-case check for file stems.
fn is_kebab_case(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

/// Check naming consistency across components.
fn check_naming_consistency(components: &[Component], diags: &mut Vec<Diagnostic>) {
    if components.len() < 2 {
        return;
    }

    let kebab: Vec<_> = components
        .iter()
        .filter(|c| c.name.split(':').all(is_kebab_case))
        .collect();
    let non_kebab: Vec<_> = components
        .iter()
        .filter(|c| !c.name.split(':').all(is_kebab_case))
        .collect();

    // Only warn if there's a mix (some kebab, some not)
    if !kebab.is_empty() && !non_kebab.is_empty() {
        let examples: Vec<String> = non_kebab
            .iter()
            .take(3)
            .map(|c| format!("{}/{}", c.kind, c.name))
            .collect();
        diags.push(
            Diagnostic::new(
                Severity::Warning,
                X004,
                format!(
                    "naming inconsistency: {} of {} components are not kebab-case ({})",
                    non_kebab.len(),
                    components.len(),
                    examples.join(", ")
                ),
            )
            .with_suggestion("Use consistent kebab-case naming across all components"),
        );
    }
}

/// Check total token budget across all skills.
fn check_token_budget(skills: &[PluginFile], diags: &mut Vec<Diagnostic>) {
    let total_tokens: usize = skills
        .iter()
        .filter_map(|skill| crate::parser::read_properties(&skill.path).ok())
        .map(|props| {
            crate::prompt::estimate_tokens(&props.name)
                + crate::prompt::estimate_tokens(&props.description)
        })
        .sum();

    if total_tokens > TOKEN_BUDGET_THRESHOLD {
        diags.push(
            Diagnostic::new(
                Severity::Info,
                X005,
                format!(
                    "total skill token budget is ~{total_tokens} tokens (threshold: {TOKEN_BUDGET_THRESHOLD})"
                ),
            )
            .with_suggestion("Consider splitting skills into separate plugins or reducing descriptions"),
        );
    }
}

/// Check for duplicate component names across types.
fn check_duplicate_names(components: &[Component], diags: &mut Vec<Diagnostic>) {
    // Sorted by name, so that the messages come in the same order on every run.
    let mut seen: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in components {
        seen.entry(c.name.as_str()).or_default().push(c.kind);
    }

    for (name, kinds) in &seen {
        if kinds.len() > 1 {
            let unique_kinds: HashSet<&&str> = kinds.iter().collect();
            if unique_kinds.len() > 1 {
                diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        X006,
                        format!(
                            "duplicate name \"{name}\" used across component types: {}",
                            kinds.join(", ")
                        ),
                    )
                    .with_suggestion("Use unique names for each component"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn make_plugin(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("hooks")).unwrap();
        fs::create_dir(root.join(".claude-plugin")).unwrap();
        fs::write(
            root.join(".claude-plugin/plugin.json"),
            format!(r#"{{ "name": "{name}", "description": "test" }}"#),
        )
        .unwrap();
        (dir, root)
    }

    #[test]
    fn clean_plugin_no_errors() {
        let (_dir, root) = make_plugin("clean");
        let agents = root.join("agents");
        fs::create_dir(&agents).unwrap();
        fs::write(
            agents.join("reviewer.md"),
            "---\nname: reviewer\n---\nBody.\n",
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    }

    #[test]
    fn a_folder_searched_in_part_is_not_called_empty() {
        let (_dir, root) = make_plugin("test");
        let deep = root.join("agents").join("d/".repeat(11));
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("one.md"), "---\nname: one\n---\nBody.\n").unwrap();
        let diags = validate_cross_component(&root);
        assert!(!diags.iter().any(|d| d.code == X001), "{diags:?}");
    }

    #[test]
    fn empty_component_dir_x001() {
        let (_dir, root) = make_plugin("test");
        fs::create_dir(root.join("agents")).unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X001));
        // X001 is Info severity
        assert!(diags.iter().filter(|d| d.code == X001).all(|d| d.is_info()));
    }

    #[test]
    fn hook_missing_script_x002() {
        let (_dir, root) = make_plugin("test");
        fs::write(
            root.join("hooks/hooks.json"),
            r#"{ "hooks": { "PreToolUse": [{ "hooks": [{ "type": "command", "command": "./scripts/missing.sh" }] }] } }"#,
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X002));
    }

    #[test]
    fn hook_existing_script_no_x002() {
        let (_dir, root) = make_plugin("test");
        let scripts = root.join("scripts");
        fs::create_dir(&scripts).unwrap();
        fs::write(scripts.join("check.sh"), "#!/bin/bash\necho ok").unwrap();
        fs::write(
            root.join("hooks/hooks.json"),
            r#"{ "hooks": { "PreToolUse": [{ "hooks": [{ "type": "command", "command": "./scripts/check.sh" }] }] } }"#,
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        assert!(!diags.iter().any(|d| d.code == X002));
    }

    #[test]
    fn orphaned_file_x003() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        fs::create_dir(&agents).unwrap();
        fs::write(agents.join("reviewer.md"), "---\nname: r\n---\nBody.\n").unwrap();
        fs::write(agents.join("notes.txt"), "some notes").unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X003));
    }

    #[test]
    fn gitkeep_not_orphaned() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        fs::create_dir(&agents).unwrap();
        fs::write(agents.join(".gitkeep"), "").unwrap();
        let diags = validate_cross_component(&root);
        assert!(!diags.iter().any(|d| d.code == X003));
    }

    #[test]
    fn naming_inconsistency_x004() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        let commands = root.join("commands");
        fs::create_dir(&agents).unwrap();
        fs::create_dir(&commands).unwrap();
        fs::write(agents.join("code-reviewer.md"), "---\n---\nBody.\n").unwrap();
        fs::write(commands.join("MyCommand.md"), "Body.\n").unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X004));
    }

    #[test]
    fn consistent_naming_no_x004() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        let commands = root.join("commands");
        fs::create_dir(&agents).unwrap();
        fs::create_dir(&commands).unwrap();
        fs::write(agents.join("code-reviewer.md"), "---\n---\nBody.\n").unwrap();
        fs::write(commands.join("run-tests.md"), "Body.\n").unwrap();
        let diags = validate_cross_component(&root);
        assert!(!diags.iter().any(|d| d.code == X004));
    }

    #[test]
    fn duplicate_names_x006() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        let commands = root.join("commands");
        fs::create_dir(&agents).unwrap();
        fs::create_dir(&commands).unwrap();
        fs::write(agents.join("deploy.md"), "---\n---\nBody.\n").unwrap();
        fs::write(commands.join("deploy.md"), "Body.\n").unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X006));
    }

    #[test]
    fn duplicate_names_are_reported_in_name_order() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        let commands = root.join("commands");
        fs::create_dir(&agents).unwrap();
        fs::create_dir(&commands).unwrap();
        let names: Vec<String> = (0..12).map(|i| format!("name-{i:02}")).collect();
        for name in &names {
            fs::write(agents.join(format!("{name}.md")), "---\n---\nBody.\n").unwrap();
            fs::write(commands.join(format!("{name}.md")), "Body.\n").unwrap();
        }
        let diags = validate_cross_component(&root);
        let reported: Vec<&str> = diags
            .iter()
            .filter(|d| d.code == X006)
            .filter_map(|d| d.message.split('"').nth(1))
            .collect();
        assert_eq!(reported, names);
    }

    #[test]
    fn names_in_subfolders() {
        let (_dir, root) = make_plugin("test");
        fs::create_dir_all(root.join("agents/team")).unwrap();
        fs::create_dir(root.join("commands")).unwrap();
        fs::write(root.join("agents/team/deploy.md"), "").unwrap();
        fs::write(root.join("commands/deploy.md"), "").unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn mapped_commands_are_named_by_their_key() {
        let (_parent, root) = make_plugin("mapped");
        fs::create_dir_all(root.join(".claude-plugin")).unwrap();
        fs::create_dir_all(root.join("agents")).unwrap();
        fs::create_dir_all(root.join("defs")).unwrap();
        fs::write(root.join("agents/review.md"), "---\nname: review\n---\n").unwrap();
        fs::write(root.join("defs/review.md"), "Review.\n").unwrap();
        for (key, command, duplicate) in [
            ("run", r#"{"source": "./defs/review.md"}"#, false),
            ("review", r#"{"source": "./defs/review.md"}"#, true),
            ("review", r#"{"content": "Review."}"#, true),
        ] {
            let manifest = format!(r#"{{"name": "p", "commands": {{"{key}": {command}}}}}"#);
            fs::write(root.join(".claude-plugin/plugin.json"), manifest).unwrap();
            let diags = validate_cross_component(&root);
            let found = diags.iter().any(|d| d.code == X006);
            assert_eq!(found, duplicate, "{key}: {command}: {diags:?}");
        }
    }

    #[test]
    fn unique_names_no_x006() {
        let (_dir, root) = make_plugin("test");
        let agents = root.join("agents");
        let commands = root.join("commands");
        fs::create_dir(&agents).unwrap();
        fs::create_dir(&commands).unwrap();
        fs::write(agents.join("reviewer.md"), "---\n---\nBody.\n").unwrap();
        fs::write(commands.join("deploy.md"), "Body.\n").unwrap();
        let diags = validate_cross_component(&root);
        assert!(!diags.iter().any(|d| d.code == X006));
    }

    #[test]
    fn no_component_dirs_no_errors() {
        let (_dir, root) = make_plugin("test");
        let diags = validate_cross_component(&root);
        let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
        assert!(errors.is_empty());
    }

    #[test]
    fn hook_with_plugin_root_var_x002() {
        let (_dir, root) = make_plugin("test");
        fs::write(
            root.join("hooks/hooks.json"),
            r#"{ "hooks": { "PreToolUse": [{ "hooks": [{ "type": "command", "command": "${CLAUDE_PLUGIN_ROOT}/scripts/missing.sh" }] }] } }"#,
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X002));
    }

    /// The number of missing scripts that a command hook gives, in a plugin with
    /// `my scripts/run.sh`.
    fn missing_scripts(hook: serde_json::Value) -> usize {
        let (_dir, root) = make_plugin("test");
        fs::create_dir(root.join("my scripts")).unwrap();
        fs::write(root.join("my scripts/run.sh"), "").unwrap();
        let hooks = serde_json::json!({ "hooks": { "Stop": [{ "hooks": [hook] }] } });
        fs::write(root.join("hooks/hooks.json"), hooks.to_string()).unwrap();
        let diags = validate_cross_component(&root);
        diags.iter().filter(|d| d.code == X002).count()
    }

    #[test]
    fn hook_scripts_in_shell_commands() {
        let missing = |command: &str| {
            missing_scripts(serde_json::json!({ "type": "command", "command": command }))
        };
        for command in [
            r#"bash "${CLAUDE_PLUGIN_ROOT}/my scripts/run.sh""#,
            r#""${CLAUDE_PLUGIN_ROOT}"/'my scripts'/run.sh --flag || true"#,
            r#"$CLAUDE_PLUGIN_ROOT/my\ scripts/run.sh;"#,
            r#"cd "${CLAUDE_PLUGIN_ROOT}" && npm test"#,
            r#""${CLAUDE_PLUGIN_ROOT}/bin/$(uname)/tool""#,
            r#"cat ${CLAUDE_PLUGIN_ROOT}/*.md"#,
            r#"echo "${CLAUDE_PLUGIN_ROOT}""#,
            r#""${CLAUDE_PLUGIN_ROOT}/../elsewhere/run.sh""#,
            "npm run lint ./src",
        ] {
            assert_eq!(missing(command), 0, "{command}");
        }
        for command in [
            r#"bash "${CLAUDE_PLUGIN_ROOT}/my scripts/none.sh""#,
            r#""${CLAUDE_PLUGIN_ROOT}"/none.sh"#,
            r#"(${CLAUDE_PLUGIN_ROOT}/none.sh)"#,
        ] {
            assert_eq!(missing(command), 1, "{command}");
        }
    }

    #[test]
    fn hook_scripts_in_args() {
        let missing = |script: &str| {
            missing_scripts(serde_json::json!({
                "type": "command",
                "command": "node",
                "args": [format!("${{CLAUDE_PLUGIN_ROOT}}/{script}")],
            }))
        };
        assert_eq!(missing("my scripts/run.sh"), 0);
        assert_eq!(missing("my scripts/none.sh"), 1);
    }

    #[test]
    fn scripts_of_hooks_in_the_manifest_x002() {
        let (_dir, root) = make_plugin("test");
        fs::write(
            root.join(".claude-plugin/plugin.json"),
            r#"{ "name": "t", "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "./no.sh" }] }] } }"#,
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X002));
    }

    #[test]
    fn replaced_default_folder_not_checked() {
        let (_dir, root) = make_plugin("test");
        fs::create_dir(root.join("commands")).unwrap();
        fs::write(root.join("commands/notes.txt"), "").unwrap();
        let codes = || -> Vec<_> {
            let diags = validate_cross_component(&root);
            diags.into_iter().map(|d| d.code).collect()
        };
        assert_eq!(codes(), [X001, X003]);
        fs::write(root.join("run.md"), "Run it.\n").unwrap();
        fs::write(
            root.join(".claude-plugin/plugin.json"),
            r#"{ "name": "t", "commands": ["./run.md"] }"#,
        )
        .unwrap();
        assert!(codes().is_empty());
    }

    #[test]
    fn prompt_hooks_not_checked_for_x002() {
        let (_dir, root) = make_plugin("test");
        fs::write(
            root.join("hooks/hooks.json"),
            r#"{ "hooks": { "Stop": [{ "hooks": [{ "type": "prompt", "prompt": "Review output" }] }] } }"#,
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        assert!(!diags.iter().any(|d| d.code == X002));
    }

    #[test]
    fn skills_as_subdirs_discovered() {
        let (_dir, root) = make_plugin("test");
        let skills = root.join("skills");
        let skill_dir = skills.join("my-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: my-skill\ndescription: Does things.\n---\nBody.\n",
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        // Should NOT emit X001 for a valid skill subdirectory
        assert!(
            !diags.iter().any(|d| d.code == X001),
            "unexpected X001: {diags:?}"
        );
    }

    #[test]
    fn empty_skills_dir_x001() {
        let (_dir, root) = make_plugin("test");
        fs::create_dir(root.join("skills")).unwrap();
        let diags = validate_cross_component(&root);
        assert!(diags.iter().any(|d| d.code == X001));
    }

    #[test]
    fn skill_and_agent_duplicate_x006() {
        let (_dir, root) = make_plugin("test");
        // Create agent "deploy"
        let agents = root.join("agents");
        fs::create_dir(&agents).unwrap();
        fs::write(agents.join("deploy.md"), "---\n---\nBody.\n").unwrap();
        // Create skill "deploy"
        let skill_dir = root.join("skills").join("deploy");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: deploy\ndescription: Deploys things.\n---\nBody.\n",
        )
        .unwrap();
        let diags = validate_cross_component(&root);
        assert!(
            diags.iter().any(|d| d.code == X006),
            "expected X006 for skill/agent name collision: {diags:?}"
        );
    }
}
