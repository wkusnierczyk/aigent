//! The rules about a case's folder, `prompt.md`, `case.yaml` and the files they name.
//! The rules about graders are in `graders.rs`.

use std::path::{Component, Path, PathBuf};

use serde_yaml_ng::Value;

use super::parse::{has_late_block, key_text, trim, CaseFile, CaseHeader};
use super::{not_followed, not_read, EvalCase};
use crate::diagnostics::{
    Diagnostic, Severity, T001, T002, T003, T004, T005, T006, T010, T011, T013, T014, T016, T018,
    T020,
};
use crate::fs_util::{is_regular_dir, is_regular_file, is_symlink};

/// What a value must be.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Text,
    TextList,
    /// A whole number from 1 to the given maximum.
    Count(u64),
    Bool,
    Map,
    /// Environment variables: `EVAL_*` names with text values.
    Env,
}

/// A setting that `prompt.md` accepts.
struct Setting {
    key: &'static str,
    kind: Kind,
    /// In `case.yaml` the setting is under `execution:` instead of at the top level.
    run: bool,
    /// Accepted by the CLI but not documented, so not suggested.
    undocumented: bool,
}

const fn case_setting(key: &'static str, kind: Kind) -> Setting {
    Setting {
        key,
        kind,
        run: false,
        undocumented: false,
    }
}

const fn run_setting(key: &'static str, kind: Kind) -> Setting {
    Setting {
        key,
        kind,
        run: true,
        undocumented: false,
    }
}

const SETTINGS: &[Setting] = &[
    case_setting("schema_version", Kind::Text),
    case_setting("name", Kind::Text),
    case_setting("description", Kind::Text),
    case_setting("tags", Kind::TextList),
    case_setting("plugins", Kind::TextList),
    case_setting("runs", Kind::Count(50)),
    case_setting("expected_outcome", Kind::Text),
    run_setting("model", Kind::Text),
    run_setting("max_turns", Kind::Count(200)),
    run_setting("timeout_seconds", Kind::Count(3600)),
    run_setting("allowed_tools", Kind::TextList),
    run_setting("disallowed_tools", Kind::TextList),
    run_setting("append_system_prompt", Kind::Text),
    run_setting("env", Kind::Env),
    Setting {
        undocumented: true,
        ..run_setting("artifact_publish", Kind::Bool)
    },
    Setting {
        undocumented: true,
        ..run_setting("growthbook_overrides", Kind::Map)
    },
];

/// Keys of `case.yaml` that `prompt.md` does not take, besides `execution.prompt`.
const CONFIG_ONLY_KEYS: &[&str] = &["context", "execution", "graders"];
const CONTEXT_KEYS: &[&str] = &["scaffold_script", "history_file", "add_dirs"];

/// Settings that only an eval case has. `name`, `description` and the like also
/// appear at the top of files that a prompt may quote.
const EVAL_ONLY_KEYS: &[&str] = &[
    "max_turns",
    "timeout_seconds",
    "allowed_tools",
    "disallowed_tools",
    "runs",
    "expected_outcome",
    "append_system_prompt",
];

/// A line of the blank template that `claude plugin eval init --bare` writes. The
/// CLI refuses a case that still has it.
const BLANK_PROMPT: &str = "TODO: describe what the agent should do";

/// True for a setting that `case.yaml` has under `execution:`.
pub(super) fn is_run_setting(key: &str) -> bool {
    SETTINGS.iter().any(|s| s.run && s.key == key)
}

/// True for a setting that shows a block to be the settings of an eval case, and not
/// the top of a file that the prompt quotes: `name`, `description` and `model` also
/// begin skills and agents.
pub(super) fn is_case_only(key: &str) -> bool {
    !matches!(key, "name" | "description" | "model") && SETTINGS.iter().any(|s| s.key == key)
}

/// True if `prompt.md` has a settings block, even one that is faulty or misplaced.
pub(super) fn has_settings_block(prompt: &CaseFile) -> bool {
    match &prompt.header {
        CaseHeader::Fields(_) => true,
        // Without content the file itself could not be read.
        CaseHeader::Invalid(_) => !prompt.content.is_empty(),
        CaseHeader::Missing => has_late_settings(prompt),
        CaseHeader::Symlink => false,
    }
}

fn has_late_settings(prompt: &CaseFile) -> bool {
    let keys: Vec<&str> = SETTINGS.iter().map(|s| s.key).collect();
    has_late_block(&prompt.content, &keys, EVAL_ONLY_KEYS)
}

/// Runs every rule on one case.
pub(super) fn check(case: &EvalCase) -> Vec<Diagnostic> {
    let mut checker = Checker {
        case,
        diags: Vec::new(),
    };
    checker.folder_name();
    checker.prompt();
    checker.config();
    checker.settings();
    checker.identity();
    checker.context();
    checker.graders();
    for (path, why) in &case.ignored {
        let label = format!("{}/{path}", case.label);
        checker.diags.push(not_read(&label, why));
    }
    checker.diags
}

/// Collects the diagnostics of one case.
pub(super) struct Checker<'a> {
    pub(super) case: &'a EvalCase,
    pub(super) diags: Vec<Diagnostic>,
}

impl<'a> Checker<'a> {
    /// Adds a diagnostic about `file`, a path relative to the case folder. An empty
    /// `file` stands for the folder itself.
    pub(super) fn add(
        &mut self,
        severity: Severity,
        code: &'static str,
        file: &str,
        field: &'static str,
        message: impl AsRef<str>,
    ) -> &mut Diagnostic {
        let label = &self.case.label;
        let place = if file.is_empty() {
            label.clone()
        } else {
            format!("{label}/{file}")
        };
        self.diags.push(
            Diagnostic::new(severity, code, format!("{place}: {}", message.as_ref()))
                .with_field(field),
        );
        let last = self.diags.len() - 1;
        &mut self.diags[last]
    }

    pub(super) fn error(
        &mut self,
        code: &'static str,
        file: &str,
        field: &'static str,
        message: impl AsRef<str>,
    ) -> &mut Diagnostic {
        self.add(Severity::Error, code, file, field, message)
    }

    pub(super) fn warn(
        &mut self,
        code: &'static str,
        file: &str,
        field: &'static str,
        message: impl AsRef<str>,
    ) -> &mut Diagnostic {
        self.add(Severity::Warning, code, file, field, message)
    }

    /// True when `case.yaml` is there but its contents are unknown.
    pub(super) fn config_unknown(&self) -> bool {
        let header = self.case.config.as_ref().map(|c| &c.header);
        matches!(header, Some(CaseHeader::Invalid(_) | CaseHeader::Symlink))
    }

    fn prompt_unknown(&self) -> bool {
        let header = self.case.prompt.as_ref().map(|p| &p.header);
        matches!(header, Some(CaseHeader::Invalid(_) | CaseHeader::Symlink))
    }

    /// T001, T002: the folder name.
    fn folder_name(&mut self) {
        let name = self.case.folder_name();
        if matches!(name.as_str(), "files" | "true" | "false" | "null") {
            self.warn(
                T002,
                "",
                "name",
                format!("`{name}` is a folder name that skill-creator reserves"),
            )
            .suggestion = Some("Rename the case folder".to_string());
            return;
        }
        let well_formed = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !well_formed {
            self.warn(
                T001,
                "",
                "name",
                format!(
                    "the folder name `{name}` breaks skill-creator's convention: lowercase \
                     letters, digits and hyphens, starting with a letter"
                ),
            );
        }
    }

    /// T003, T004, T005, T013, T014, T020: `prompt.md`.
    fn prompt(&mut self) {
        let case = self.case;
        let execution = case.config_section("execution");
        // A prompt of the wrong type in case.yaml is reported as such.
        let inline_prompt = execution.and_then(|e| e.get("prompt"));
        let has_prompt = case.prompt_text().is_some()
            || inline_prompt.is_some_and(|p| !p.is_string())
            || self.config_unknown();

        if case.prompt_text().is_some_and(|p| p.contains(BLANK_PROMPT)) {
            let file = if case.has_prompt_body() {
                "prompt.md"
            } else {
                "case.yaml"
            };
            self.blank_template(file, "prompt", "the prompt");
        }

        let Some(prompt) = &case.prompt else {
            if !has_prompt {
                self.error(
                    T003,
                    "",
                    "prompt",
                    "no prompt.md, and case.yaml has no `execution.prompt`",
                );
            }
            return;
        };
        match &prompt.header {
            CaseHeader::Symlink => {
                self.diags
                    .push(not_followed(&format!("{}/prompt.md", case.label)));
                return;
            }
            CaseHeader::Invalid(why) => {
                self.error(T003, "prompt.md", "prompt", why);
                if prompt.cut_short {
                    self.cut_short("prompt.md", "prompt");
                }
                return;
            }
            CaseHeader::Missing => {
                let set_in_config = self.config_unknown()
                    || execution
                        .is_some_and(|e| SETTINGS.iter().any(|s| s.run && e.contains_key(s.key)));
                if has_late_settings(prompt) {
                    self.warn(
                        T014,
                        "prompt.md",
                        "prompt",
                        "the settings block does not start on the first line, so it is sent as \
                         part of the prompt and the default settings apply",
                    )
                    .suggestion = Some("Make `---` the first line of the file".to_string());
                } else if !set_in_config && !prompt.body.is_empty() {
                    self.warn(
                        T003,
                        "prompt.md",
                        "prompt",
                        "no settings block, so the defaults apply (max_turns 10, \
                         timeout_seconds 300, no tools)",
                    );
                }
            }
            CaseHeader::Fields(fields) => {
                for key in fields.keys().map(key_text) {
                    if !SETTINGS.iter().any(|s| s.key == key) {
                        let known = known_settings(|_| true);
                        self.error(
                            T004,
                            "prompt.md",
                            "prompt",
                            format!("unknown key `{key}` in the settings block"),
                        )
                        .suggestion = Some(format!("Known keys: {known}"));
                    }
                }
                self.duplicates("prompt.md", "prompt", prompt);
                if prompt.cut_short {
                    self.cut_short("prompt.md", "prompt");
                }
            }
        }
        if !has_prompt {
            self.error(
                T005,
                "prompt.md",
                "prompt",
                "the prompt is empty, and case.yaml has no `execution.prompt`",
            );
        }
    }

    pub(super) fn cut_short(&mut self, file: &str, field: &'static str) {
        self.warn(
            T014,
            file,
            field,
            "the settings block ends at the first `---`, which is inside a value; what follows \
             is not read as settings",
        )
        .suggestion = Some("Do not use `---` in a value".to_string());
    }

    pub(super) fn duplicates(&mut self, file: &str, field: &'static str, source: &CaseFile) {
        for key in &source.duplicate_keys {
            self.warn(
                T013,
                file,
                field,
                format!("`{key}` is given more than once, and only the last one counts"),
            );
        }
    }

    pub(super) fn blank_template(&mut self, file: &str, field: &'static str, what: &str) {
        self.error(
            T020,
            file,
            field,
            format!("{what} still has the `TODO:` line of the blank template"),
        )
        .suggestion = Some("Replace the `TODO:` line".to_string());
    }

    /// T006, T013, T016: the shape of `case.yaml` and its unknown keys.
    fn config(&mut self) {
        let case = self.case;
        let Some(config) = &case.config else { return };
        let fields = match &config.header {
            CaseHeader::Missing => return,
            CaseHeader::Symlink => {
                self.diags
                    .push(not_followed(&format!("{}/case.yaml", case.label)));
                return;
            }
            CaseHeader::Invalid(why) => {
                self.error(T006, "case.yaml", "case.yaml", why);
                return;
            }
            CaseHeader::Fields(fields) => fields,
        };
        self.duplicates("case.yaml", "case.yaml", config);

        for key in fields.keys().map(key_text) {
            let known = CONFIG_ONLY_KEYS.contains(&key.as_str())
                || SETTINGS.iter().any(|s| !s.run && s.key == key);
            if !known {
                let suggestion = if key == "prompt" || is_run_setting(&key) {
                    format!("Move `{key}` under `execution:`")
                } else if CONTEXT_KEYS.contains(&key.as_str()) {
                    format!("Move `{key}` under `context:`")
                } else {
                    format!(
                        "Known keys: {}, {}",
                        known_settings(|s| !s.run),
                        CONFIG_ONLY_KEYS.join(", ")
                    )
                };
                self.ignored_key(&format!("`{key}`"), suggestion);
            }
        }
        match fields.get("execution") {
            Some(Value::Mapping(execution)) => {
                for key in execution.keys().map(key_text) {
                    if key != "prompt" && !is_run_setting(&key) {
                        let suggestion = if SETTINGS.iter().any(|s| s.key == key) {
                            format!("Move `{key}` to the top level")
                        } else {
                            format!("Known keys: prompt, {}", known_settings(|s| s.run))
                        };
                        self.ignored_key(&format!("`{key}` under `execution:`"), suggestion);
                    }
                }
                // The body of prompt.md replaces this one, whatever it is.
                let inline = execution.get("prompt").filter(|_| !case.has_prompt_body());
                if let Some(value) = inline {
                    self.expect(value, Kind::Text, "case.yaml", "prompt", "execution.prompt");
                }
            }
            Some(_) => self.ignored_key(
                "`execution` has no settings under it and",
                "Put the run settings under `execution:`".to_string(),
            ),
            None => {}
        }
        match fields.get("context") {
            Some(Value::Mapping(context)) => {
                for key in context.keys().map(key_text) {
                    if !CONTEXT_KEYS.contains(&key.as_str()) {
                        self.ignored_key(
                            &format!("`{key}` under `context:`"),
                            format!("Known keys: {}", CONTEXT_KEYS.join(", ")),
                        );
                    }
                }
            }
            Some(value) => {
                self.expect(value, Kind::Map, "case.yaml", "context", "context");
            }
            None => {}
        }
    }

    pub(super) fn ignored_key(&mut self, what: &str, suggestion: String) {
        self.warn(
            T013,
            "case.yaml",
            "case.yaml",
            format!("{what} is ignored by the CLI"),
        )
        .suggestion = Some(suggestion);
    }

    /// T016: types and ranges of the settings that take effect.
    fn settings(&mut self) {
        let case = self.case;
        if self.prompt_unknown() {
            // Settings in prompt.md may replace the ones in case.yaml.
            return;
        }
        for setting in SETTINGS {
            let key = setting.key;
            if matches!(key, "name" | "schema_version") {
                continue;
            }
            let in_prompt = case.prompt_setting(key);
            if let Some(value) = in_prompt {
                self.expect(value, setting.kind, "prompt.md", key, key);
            }
            // The two lists of disallowed tools are combined; otherwise prompt.md wins.
            if in_prompt.is_none() || key == "disallowed_tools" {
                if let Some(value) = case.config_setting(key) {
                    let path = if setting.run {
                        format!("execution.{key}")
                    } else {
                        key.to_string()
                    };
                    self.expect(value, setting.kind, "case.yaml", key, &path);
                }
            }
        }
    }

    /// T016: reports a value that is not of the given kind.
    fn expect(&mut self, value: &Value, kind: Kind, file: &str, field: &'static str, path: &str) {
        let wrong = |expected: &str| {
            Some(format!(
                "`{path}` must be {expected}, not {}",
                describe(value)
            ))
        };
        // A custom tag (`!tag x`) has no effect in the CLI; what it reads is unclear.
        if matches!(value, Value::Tagged(_)) {
            return;
        }
        let fault = match kind {
            Kind::Text if !value.is_string() => wrong("text"),
            Kind::Bool if !value.is_bool() => wrong("true or false"),
            Kind::Map if !value.is_mapping() => wrong("a map"),
            Kind::Count(max) => match whole_number(value) {
                Number::Unclear => None,
                Number::Whole(n) if n >= 1.0 && n <= max as f64 => None,
                _ => wrong(&format!("a whole number from 1 to {max}")),
            },
            Kind::TextList => match value.as_sequence() {
                None => wrong("a list"),
                Some(items) => items
                    .iter()
                    .find(|item| !item.is_string())
                    .map(|item| format!("`{path}` must list text only, not {}", describe(item))),
            },
            Kind::Env => match value.as_mapping() {
                None => wrong("a map"),
                Some(vars) => vars.iter().find_map(|(name, value)| {
                    let name = key_text(name);
                    if !is_eval_variable(&name) {
                        Some(format!(
                            "`{path}` may only set variables named EVAL_..., in capitals, digits \
                             and underscores, not `{name}`"
                        ))
                    } else if !value.is_string() {
                        Some(format!(
                            "`{path}.{name}` must be text, not {}",
                            describe(value)
                        ))
                    } else {
                        None
                    }
                }),
            },
            _ => None,
        };
        let fault = fault.or_else(|| {
            let tools = value
                .as_sequence()
                .filter(|_| field == "disallowed_tools")?;
            let name = tools
                .iter()
                .filter_map(Value::as_str)
                .find(|t| t.contains('(') || t.starts_with("mcp__"))?;
            Some(format!(
                "`{path}` takes names of built-in tools only, not `{name}`"
            ))
        });
        if let Some(message) = fault {
            self.error(T016, file, field, message);
        }
    }

    /// T006, T016: the version and the name of the case.
    fn identity(&mut self) {
        let case = self.case;
        if self.prompt_unknown() || self.config_unknown() {
            return;
        }
        let has_config = case.config.as_ref().is_some_and(|c| c.fields().is_some());
        let source = |key: &str| {
            if case.prompt_setting(key).is_some() {
                "prompt.md"
            } else {
                "case.yaml"
            }
        };

        let version = case.setting("schema_version");
        let fault = match version {
            None if has_config => Some("`schema_version` is missing".to_string()),
            None => None,
            Some(Value::String(text)) => match major_version(text) {
                None => Some(format!("`schema_version` \"{text}\" is not a version")),
                Some(major) if major > 1 => Some(format!(
                    "`schema_version` \"{text}\" is newer than the supported 1.x"
                )),
                Some(_) => None,
            },
            Some(value) => Some(format!(
                "`schema_version` must be quoted text, not {}",
                describe(value)
            )),
        };
        if let Some(message) = fault {
            self.error(T006, source("schema_version"), "schema_version", message)
                .suggestion = Some("Write `schema_version: \"1.1\"`".to_string());
        }

        let folder = case.folder_name();
        match case.setting("name") {
            None if has_config => {
                self.error(T016, "case.yaml", "name", "`name` is missing")
                    .suggestion = Some(format!("Write `name: \"{folder}\"`"));
            }
            None => {}
            Some(Value::String(name)) if name.is_empty() => {
                self.error(T016, source("name"), "name", "`name` is empty")
                    .suggestion = Some(format!("Write `name: \"{folder}\"`"));
            }
            Some(Value::String(name)) if *name != folder => {
                self.warn(
                    T006,
                    source("name"),
                    "name",
                    format!(
                        "`name` is `{name}`, not the folder name, so `--case {folder}` does not \
                         find the case"
                    ),
                );
            }
            Some(Value::String(_)) => {}
            Some(value) => {
                self.error(
                    T006,
                    source("name"),
                    "name",
                    format!("`name` must be text, not {}", describe(value)),
                )
                .suggestion = Some(format!("Write `name: \"{folder}\"`"));
            }
        }
    }

    /// T010, T011, T016, T018: the files that the case refers to.
    fn context(&mut self) {
        let case = self.case;
        let add_dirs = case.context("add_dirs");
        for key in ["scaffold_script", "history_file"] {
            if let Some(value) = case.context(key) {
                self.expect(
                    value,
                    Kind::Text,
                    "case.yaml",
                    key,
                    &format!("context.{key}"),
                );
            }
        }
        if let Some(value) = add_dirs {
            self.expect(
                value,
                Kind::TextList,
                "case.yaml",
                "add_dirs",
                "context.add_dirs",
            );
        }
        let text = |key: &str| {
            case.context(key)
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty())
        };
        let add_dirs: Vec<&str> = add_dirs
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();

        let script = text("scaffold_script");
        if let Some(script) = script {
            match resolve(&case.dir, script) {
                Place::Missing => {
                    self.error(
                        T010,
                        "case.yaml",
                        "scaffold_script",
                        format!("the scaffold script `{script}` does not exist"),
                    );
                }
                Place::Outside => self.outside("case.yaml", "scaffold_script", script),
                Place::Found | Place::Unknown => {}
            }
        } else if case.has_files
            && !self.config_unknown()
            && case.context("scaffold_script").is_none_or(Value::is_string)
            && !covers_files(&case.dir, &add_dirs)
        {
            self.warn(
                T010,
                "files",
                "scaffold_script",
                "case.yaml has no `context.scaffold_script`, so these files are not copied \
                 into the workspace",
            );
        }
        if let Some(path) = text("history_file") {
            self.must_exist("case.yaml", "history_file", path);
        }
        for path in add_dirs {
            self.add_dir(path);
        }
        self.plugins();

        let names_inputs = |prompt: &str| {
            prompt
                .lines()
                .any(|l| l.trim_start().starts_with("Input files:"))
        };
        if case.has_files && case.prompt_text().is_some_and(|p| !names_inputs(p)) {
            self.add(
                Severity::Info,
                T011,
                "files",
                "prompt",
                "by skill-creator's convention the prompt of a case with input files ends with \
                 an `Input files:` line",
            );
        }
    }

    /// T018: a folder that Claude may read during a run.
    fn add_dir(&mut self, path: &str) {
        let parts = inner_parts(path);
        let first = parts.as_ref().map(|parts| parts.first().copied());
        let is_case = first == Some(None);
        let is_graders =
            first == Some(Some("graders".as_ref())) && parts.is_some_and(|parts| parts.len() == 1);
        let is_mocks = first == Some(Some("mocks".as_ref()));
        if is_case || is_graders || is_mocks {
            let what = if is_case {
                "is the case folder itself"
            } else {
                "is kept from Claude"
            };
            self.error(
                T018,
                "case.yaml",
                "add_dirs",
                format!("`{path}` in `context.add_dirs` {what}; only fixture folders are allowed"),
            );
        } else if matches!(resolve(&self.case.dir, path), Place::Found)
            && !self.case.dir.join(path).is_dir()
        {
            self.error(
                T018,
                "case.yaml",
                "add_dirs",
                format!("`{path}` in `context.add_dirs` is not a folder"),
            );
        } else {
            self.must_exist("case.yaml", "add_dirs", path);
        }
    }

    /// T018: the plugins under test. They are normally outside the case folder, but
    /// the CLI loads only those inside the plugin that the case belongs to. Nothing
    /// outside it is looked up here, as a case could otherwise be used to find out
    /// what exists on the machine.
    fn plugins(&mut self) {
        let case = self.case;
        let file = if case.prompt_setting("plugins").is_some() {
            "prompt.md"
        } else {
            "case.yaml"
        };
        let entries = case.setting("plugins").and_then(Value::as_sequence);
        for path in entries.into_iter().flatten().filter_map(Value::as_str) {
            let fault = if path.starts_with("//") || path.starts_with("\\\\") {
                "is a network path, which the CLI refuses"
            } else if path.contains(':') || Path::new(path).has_root() {
                // Absolute, so possibly the plugin by its full path.
                continue;
            } else {
                match resolve_plugin(case, path) {
                    Place::Missing => "does not exist",
                    Place::Outside => "is outside the plugin that the case belongs to",
                    Place::Found | Place::Unknown => continue,
                }
            };
            self.error(
                T018,
                file,
                "plugins",
                format!("the `plugins` entry `{path}` {fault}"),
            );
        }
    }

    /// T018: a path that must lead to something inside the case folder.
    pub(super) fn must_exist(&mut self, file: &str, field: &'static str, path: &str) {
        match resolve(&self.case.dir, path) {
            Place::Missing => {
                self.error(T018, file, field, format!("`{path}` does not exist"));
            }
            Place::Outside => self.outside(file, field, path),
            Place::Found | Place::Unknown => {}
        }
    }

    fn outside(&mut self, file: &str, field: &'static str, path: &str) {
        self.error(
            T018,
            file,
            field,
            format!("`{path}` is outside the case folder"),
        );
    }
}

fn known_settings(filter: fn(&Setting) -> bool) -> String {
    SETTINGS
        .iter()
        .filter(|s| !s.undocumented && filter(s))
        .map(|s| s.key)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A value as messages name it.
pub(super) fn describe(value: &Value) -> String {
    match value {
        Value::Null => "an empty value".to_string(),
        Value::Bool(b) => format!("{b} (true or false)"),
        Value::Number(n) => format!("the number {n}"),
        Value::String(s) if s.chars().count() <= 40 => format!("the text \"{s}\""),
        Value::String(_) => "text".to_string(),
        Value::Sequence(_) => "a list".to_string(),
        Value::Mapping(_) | Value::Tagged(_) => "a map".to_string(),
    }
}

/// A value read as a number.
pub(super) enum Number {
    Whole(f64),
    Fraction(f64),
    /// The YAML parsers disagree: `010` is text here and a number for the CLI.
    Unclear,
    Other,
}

pub(super) fn whole_number(value: &Value) -> Number {
    match value {
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.is_finite() && f.fract() == 0.0 => Number::Whole(f),
            Some(f) if f.is_finite() => Number::Fraction(f),
            _ => Number::Other,
        },
        Value::String(s) => {
            let digits = s.trim_start_matches(['+', '-']);
            if digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()) {
                Number::Unclear
            } else {
                Number::Other
            }
        }
        _ => Number::Other,
    }
}

/// The number a version starts with; the CLI looks at nothing else.
fn major_version(text: &str) -> Option<u64> {
    let digits: String = trim(text)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn is_eval_variable(name: &str) -> bool {
    name.strip_prefix("EVAL_").is_some_and(|rest| {
        rest.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// Where a path from a case leads.
enum Place {
    Found,
    Missing,
    /// Not inside the case folder.
    Outside,
    /// Through a symlink, or not readable: nothing certain can be said.
    Unknown,
}

/// The parts of a relative path once `.` and `..` are resolved, or `None` if it
/// leaves the folder it starts from or is absolute.
fn inner_parts(path: &str) -> Option<Vec<&std::ffi::OsStr>> {
    let mut parts = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part),
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts)
}

fn resolve(dir: &Path, path: &str) -> Place {
    let Some(parts) = inner_parts(path) else {
        return Place::Outside;
    };
    let mut current = dir.to_path_buf();
    for part in parts {
        current.push(part);
        if is_symlink(&current) {
            return Place::Unknown;
        }
        match current.try_exists() {
            Ok(true) => {}
            Ok(false) => return Place::Missing,
            Err(_) => return Place::Unknown,
        }
    }
    Place::Found
}

/// Resolves a `plugins` entry, without looking outside the plugin that the case is in.
fn resolve_plugin(case: &EvalCase, path: &str) -> Place {
    let Ok(dir) = case.dir.canonicalize() else {
        return Place::Unknown;
    };
    let is_plugin = |dir: &&Path| {
        is_regular_file(&dir.join(".claude-plugin").join("plugin.json"))
            || is_regular_file(&dir.join("plugin.json"))
    };
    let plugin = dir.ancestors().skip(1).find(is_plugin);
    // Without a manifest, the folder that holds evals/.
    let above = case.label.split('/').count();
    let Some(root) = plugin.or_else(|| dir.ancestors().nth(above)) else {
        return Place::Unknown;
    };
    let Ok(inside) = dir.strip_prefix(root) else {
        return Place::Unknown;
    };
    match resolve(root, &inside.join(path).to_string_lossy()) {
        Place::Outside if plugin.is_none() => Place::Unknown,
        place => place,
    }
}

/// True if the folders in `add_dirs` make every input file readable.
fn covers_files(case_dir: &Path, add_dirs: &[&str]) -> bool {
    let given: Vec<PathBuf> = add_dirs
        .iter()
        .filter_map(|dir| inner_parts(dir))
        .map(|parts| parts.iter().collect())
        .collect();
    // Without this the folder would be walked for nothing.
    given
        .iter()
        .any(|dir| dir.as_os_str().is_empty() || dir.starts_with("files"))
        && is_covered(case_dir, Path::new("files"), &given, 0)
}

/// True if a folder in `add_dirs` is in `files/`, so that the author chose which of the
/// input files Claude can read.
pub(super) fn names_input_folder(case: &EvalCase) -> bool {
    let dirs = case.context("add_dirs").and_then(Value::as_sequence);
    dirs.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(inner_parts)
        .any(|parts| parts.first().is_some_and(|part| *part == "files"))
}

/// True if `path`, a file or folder of the case, is in one of the folders `given`.
fn is_covered(case_dir: &Path, path: &Path, given: &[PathBuf], depth: usize) -> bool {
    // Nothing deeper is worth a closer look.
    const MAX_DEPTH: usize = 16;
    if given.iter().any(|dir| path.starts_with(dir)) {
        return true;
    }
    let full = case_dir.join(path);
    if !is_regular_dir(&full) || depth == MAX_DEPTH {
        return false;
    }
    std::fs::read_dir(full).is_ok_and(|entries| {
        entries
            .flatten()
            .all(|entry| is_covered(case_dir, &path.join(entry.file_name()), given, depth + 1))
    })
}
