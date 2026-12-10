//! The rules about graders: T007 to T009, T017 and T019, and the parts of T013,
//! T014, T018 and T020 that concern them.

use std::collections::HashSet;

use serde_yaml_ng::{Mapping, Value};

use super::parse::{has_late_block, key_text, CaseFile, CaseHeader};
use super::rules::{describe, whole_number, Checker, Number};
use super::{js_regex, not_followed, GradersDir};
use crate::diagnostics::{Severity, T007, T008, T009, T014, T017, T019};

const GRADER_TYPES: &[&str] = &[
    "regex",
    "tool_order",
    "tool_used",
    "file_exists",
    "llm",
    "baseline",
];

/// What `regex` graders take as `target` and `llm` graders as `focus`.
const SOURCES: &[&str] = &["last_message", "trace", "files", "mock_calls"];

/// A line of the blank template that `claude plugin eval init --bare` writes. The CLI
/// refuses a case that still has it.
const BLANK_GRADER: &str = "TODO: describe what a successful response looks like";

pub(super) fn is_grader_type(name: &str) -> bool {
    GRADER_TYPES.contains(&name)
}

/// True for a grader file whose header gives a type that the CLI knows.
pub(super) fn has_known_type(file: &CaseFile) -> bool {
    file.fields()
        .and_then(|fields| fields.get("type"))
        .and_then(Value::as_str)
        .is_some_and(is_grader_type)
}

/// A grader with a readable header, from a file or from `case.yaml`.
struct Grader<'a> {
    /// The file it is in, relative to the case folder, and its place in `case.yaml`.
    label: String,
    name: Option<String>,
    fields: &'a Mapping,
    /// The text below the header; stands in for `criteria` or `pattern`.
    body: &'a str,
    in_file: bool,
}

impl<'a> Checker<'a> {
    /// T007, T008, T009, T013, T014, T017 to T020: the graders.
    pub(super) fn graders(&mut self) {
        let case = self.case;
        let mut unknown = self.config_unknown();
        match case.graders_dir {
            GradersDir::Absent | GradersDir::Folder => {}
            GradersDir::Symlink => {
                unknown = true;
                self.diags
                    .push(not_followed(&format!("{}/graders", case.label)));
            }
            GradersDir::NotAFolder => {
                self.error(T007, "graders", "graders", "`graders` is not a folder");
                return;
            }
        }

        let mut graders: Vec<Grader<'a>> = Vec::new();
        // Graders whose header is there but cannot be used.
        let mut broken = 0;

        let listed = case
            .config
            .as_ref()
            .and_then(CaseFile::fields)
            .and_then(|f| f.get("graders"));
        for (i, entry) in listed
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(fields) = entry.as_mapping() else {
                broken += 1;
                self.error(
                    T017,
                    "case.yaml",
                    "graders",
                    format!("graders[{i}] must be a map, not {}", describe(entry)),
                );
                continue;
            };
            graders.push(Grader {
                label: format!("case.yaml: graders[{i}]"),
                name: fields.get("name").and_then(Value::as_str).map(String::from),
                fields,
                body: "",
                in_file: false,
            });
        }

        for file in &case.graders {
            let name = file
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let label = format!("graders/{name}.md");
            match &file.header {
                CaseHeader::Symlink => {
                    unknown = true;
                    self.diags
                        .push(not_followed(&format!("{}/{label}", case.label)));
                }
                CaseHeader::Invalid(why) => {
                    broken += 1;
                    self.error(T008, &label, "graders", why);
                    if file.cut_short {
                        self.cut_short(&label, "graders");
                    }
                }
                CaseHeader::Missing if has_late_block(&file.content, &["type"], &["type"]) => {
                    self.warn(
                        T014,
                        &label,
                        "graders",
                        "the header block does not start on the first line, so the CLI ignores \
                         the grader",
                    )
                    .suggestion = Some("Make `---` the first line of the file".to_string());
                }
                CaseHeader::Missing => {
                    self.warn(
                        T008,
                        &label,
                        "graders",
                        "no header block, so the CLI ignores the grader",
                    )
                    .suggestion =
                        Some("Start the file with a block that gives its `type:`".to_string());
                }
                CaseHeader::Fields(fields) => {
                    self.duplicates(&label, "graders", file);
                    if file.cut_short {
                        self.cut_short(&label, "graders");
                    }
                    // A name in the header replaces the one from the file.
                    let name = fields
                        .get("name")
                        .and_then(Value::as_str)
                        .map_or(name, String::from);
                    graders.push(Grader {
                        label,
                        name: Some(name),
                        fields,
                        body: &file.body,
                        in_file: true,
                    });
                }
            }
        }

        if graders.is_empty() && broken == 0 {
            if !unknown {
                self.error(
                    T007,
                    "",
                    "graders",
                    "no grader with a header block in graders/*.md, and no `graders:` list in \
                     case.yaml, so the case does not load",
                );
            }
            return;
        }
        if listed.is_some_and(|l| !l.is_sequence()) {
            self.ignored_key(
                "`graders` is not a list and",
                "List the graders, or remove the key".to_string(),
            );
        }

        let mut names = HashSet::new();
        for grader in &graders {
            self.grader(grader);
            if let Some(name) = &grader.name {
                if !names.insert(name.clone()) {
                    self.error(
                        T017,
                        &grader.label,
                        "graders",
                        format!("another grader is also named `{name}`"),
                    );
                }
            }
        }
        if let ([only], 0, false) = (graders.as_slice(), broken, unknown) {
            self.placeholder(only);
        }
    }

    /// T009: the only grader says no more than the expected outcome.
    fn placeholder(&mut self, grader: &Grader<'_>) {
        if grader.fields.get("type").and_then(Value::as_str) != Some("llm") {
            return;
        }
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let criteria = words(grader.text("criteria").unwrap_or_default());
        let expected = self
            .case
            .setting("expected_outcome")
            .and_then(Value::as_str)
            .map(words)
            .filter(|text| !text.is_empty());
        let is_placeholder = match expected {
            Some(expected) => criteria.ends_with(&expected),
            // skill-creator's file name for a grader that stands in for real ones.
            None => grader
                .name
                .as_deref()
                .is_some_and(|n| n.ends_with("expected-output")),
        };
        if is_placeholder {
            self.add(
                Severity::Info,
                T009,
                &grader.label,
                "graders",
                "the only grader restates the expected outcome, so nothing specific is checked yet",
            );
        }
    }

    /// T008, T017, T018, T019, T020: one grader.
    fn grader(&mut self, grader: &Grader<'_>) {
        let label = grader.label.as_str();
        let kind = match grader.fields.get("type") {
            Some(Value::String(kind)) if is_grader_type(kind) => kind.as_str(),
            other => {
                let message = match other {
                    Some(Value::String(kind)) => format!("unknown grader type `{kind}`"),
                    Some(value) => format!("`type` must be text, not {}", describe(value)),
                    None => "the header has no `type`".to_string(),
                };
                self.error(T008, label, "graders", message).suggestion =
                    Some(format!("Known types: {}", GRADER_TYPES.join(", ")));
                return;
            }
        };
        let options: &[&str] = match kind {
            "regex" => &["pattern", "flags", "match", "target"],
            "tool_used" => &["tool", "input_match", "min", "max"],
            "tool_order" => &["before", "after"],
            "file_exists" => &["path", "exists"],
            "llm" => &["criteria", "focus"],
            _ => &["baseline_file", "criteria"],
        };
        let required: &[&str] = match kind {
            "regex" => &["pattern"],
            "tool_used" => &["tool"],
            "tool_order" => &["before", "after"],
            "file_exists" => &["path"],
            "llm" => &["criteria"],
            _ => &["baseline_file", "criteria"],
        };

        let mut faults = Vec::new();
        for (key, value) in grader.fields {
            let key = key_text(key);
            let common = matches!(key.as_str(), "type" | "name" | "weight" | "arm");
            if !common && !options.contains(&key.as_str()) {
                faults.push(format!(
                    "unknown key `{key}` for a grader of type {kind} (known: {})",
                    options.join(", ")
                ));
            } else if let Some(expected) = option_fault(&key, value) {
                faults.push(format!(
                    "`{key}` must be {expected}, not {}",
                    describe(value)
                ));
            }
        }
        if !grader.in_file && !grader.fields.contains_key("name") {
            faults.push("a grader in case.yaml needs a `name`".to_string());
        }
        for key in required {
            if !grader.fields.contains_key(*key) && grader.text(key).is_none() {
                faults.push(match *key {
                    "pattern" | "criteria" if grader.in_file => {
                        format!("a grader of type {kind} needs text below the header, or `{key}`")
                    }
                    _ => format!("a grader of type {kind} needs `{key}`"),
                });
            }
        }
        for message in faults {
            self.error(T017, label, "graders", message);
        }

        let option = |key: &str| grader.fields.get(key);
        let text = |key: &str| option(key).and_then(Value::as_str);
        if let Some(path) = text("baseline_file").filter(|_| kind == "baseline") {
            self.must_exist(label, "graders", path);
        }

        let flags = text("flags").unwrap_or_default();
        let mut patterns = Vec::new();
        match kind {
            "regex" => patterns.extend(grader.text("pattern").map(|p| ("pattern", p, flags))),
            "tool_used" => patterns.extend(text("input_match").map(|p| ("input_match", p, ""))),
            "tool_order" => {
                for key in ["before", "after"] {
                    let nested = option(key).and_then(|v| v.get("input_match"));
                    patterns.extend(nested.and_then(Value::as_str).map(|p| (key, p, "")));
                }
            }
            _ => {}
        }
        for (key, pattern, flags) in patterns {
            if let Some(why) = js_regex::find_fault(pattern, flags) {
                self.error(
                    T019,
                    label,
                    "graders",
                    format!("the regex in `{key}` cannot be compiled: {why}"),
                );
            }
        }

        // The other types do not read the text below the header.
        let filled_in = match kind {
            "llm" | "baseline" => grader.text("criteria"),
            "regex" => grader.text("pattern"),
            _ => None,
        };
        if filled_in.is_some_and(|text| text.contains(BLANK_GRADER)) {
            self.blank_template(label, "graders", "the grader");
        }
    }
}

impl Grader<'_> {
    /// An option that the text below the header can also give.
    fn text(&self, key: &str) -> Option<&str> {
        match self.fields.get(key) {
            Some(value) => value.as_str(),
            None if matches!(key, "criteria" | "pattern") => {
                Some(self.body).filter(|body| !body.is_empty())
            }
            None => None,
        }
    }
}

/// Says what a grader option must be, if the value is something else.
fn option_fault(key: &str, value: &Value) -> Option<&'static str> {
    let text = value.as_str();
    let (valid, expected) = match key {
        "weight" => (
            match whole_number(value) {
                Number::Whole(n) | Number::Fraction(n) => n > 0.0,
                Number::Unclear => true,
                Number::Other => false,
            },
            "a number above 0",
        ),
        "min" | "max" => (
            match whole_number(value) {
                Number::Whole(n) => n >= 0.0,
                Number::Unclear => true,
                Number::Fraction(_) | Number::Other => false,
            },
            "a whole number from 0",
        ),
        "arm" => (
            matches!(text, Some("with-only" | "both")),
            "with-only or both",
        ),
        "exists" => (value.is_bool(), "true or false"),
        "match" => (
            text.is_some_and(|t| {
                matches!(t, "contains" | "not_contains")
                    || t.strip_prefix("count:")
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            }),
            "contains, not_contains or count:N",
        ),
        "flags" => (
            text.is_some_and(|t| t.chars().all(|c| "dgimsuvy".contains(c))),
            "JavaScript regex flags (d g i m s u v y)",
        ),
        "target" | "focus" => (
            match value {
                Value::String(source) => SOURCES.contains(&source.as_str()),
                Value::Mapping(map) => {
                    map.len() == 2
                        && map.get("source").and_then(Value::as_str) == Some("file")
                        && map.get("path").is_some_and(Value::is_string)
                }
                _ => false,
            },
            "last_message, trace, files, mock_calls or { source: file, path: ... }",
        ),
        "before" | "after" => (
            match value {
                Value::String(_) => true,
                Value::Mapping(map) => {
                    map.get("tool").is_some_and(Value::is_string)
                        && map.iter().all(|(k, v)| {
                            matches!(k.as_str(), Some("tool" | "input_match")) && v.is_string()
                        })
                }
                _ => false,
            },
            "a tool name or { tool, input_match }",
        ),
        "type" => return None,
        // Names, paths, patterns, criteria.
        _ => (text.is_some(), "text"),
    };
    (!valid).then_some(expected)
}
