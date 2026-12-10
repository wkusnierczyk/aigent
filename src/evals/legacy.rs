//! The older `evals/evals.json` test format, and how its entries map to case
//! folders.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde_json::Value;

use crate::diagnostics::{Diagnostic, Severity, T012};
use crate::fs_util::{is_regular_file, read_regular_file_lossy};

/// T012: reports an `evals.json` in `evals_dir` and which of its entries a case
/// folder replaces.
pub(super) fn check(
    skill_dir: &Path,
    evals_dir: &Path,
    label: &str,
    folders: &BTreeSet<String>,
) -> Option<Diagnostic> {
    let path = evals_dir.join("evals.json");
    if !is_regular_file(&path) {
        return None;
    }
    let names = read_regular_file_lossy(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map(|json| case_names(&json, skill_dir))
        .unwrap_or_default();
    let shadowed: Vec<&str> = names
        .iter()
        .filter(|name| folders.contains(*name))
        .map(String::as_str)
        .collect();
    let mut message = format!(
        "{label}/evals.json: skill-creator's older test format, which `claude plugin eval` does not read"
    );
    if !names.is_empty() {
        message.push_str(&format!(" (entries: {})", names.len()));
    }
    if !shadowed.is_empty() {
        message.push_str(&format!(
            "; a case folder replaces: {}",
            shadowed.join(", ")
        ));
    }
    Some(
        Diagnostic::new(Severity::Info, T012, message)
            .with_field("evals.json")
            .with_suggestion("Write each test as a folder with a prompt.md and a graders/ folder"),
    )
}

/// The case name of each entry: `<skill>-<label>`, with `-2`, `-3`, ... added to
/// repeated names.
fn case_names(json: &Value, skill_dir: &Path) -> Vec<String> {
    let Some(entries) = json.get("evals").and_then(Value::as_array) else {
        return Vec::new();
    };
    let skill = match json.get("skill_name").and_then(Value::as_str) {
        Some(name) => slug(name),
        None => crate::parser::read_properties(skill_dir)
            .map(|p| slug(&p.name))
            .unwrap_or_default(),
    };
    let skill = if skill.is_empty() { "eval" } else { &skill };

    let mut seen: HashMap<String, usize> = HashMap::new();
    entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let name = format!("{skill}-{}", entry_label(entry, i));
            let count = seen.entry(name.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                name
            } else {
                format!("{name}-{count}")
            }
        })
        .collect()
}

fn entry_label(entry: &Value, index: usize) -> String {
    let text = |key: &str| match entry.get(key) {
        Some(Value::String(s)) => slug(s),
        Some(Value::Number(n)) => slug(&n.to_string()),
        _ => String::new(),
    };
    let name_key = if entry.get("eval_name").is_some() {
        "eval_name"
    } else {
        "name"
    };
    [text(name_key), text("id")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{:03}", index + 1))
}

/// Lowercase, first 8 words, anything but a-z and 0-9 becomes a hyphen, at most 48
/// characters.
fn slug(text: &str) -> String {
    let words: Vec<String> = text
        .to_lowercase()
        .split_whitespace()
        .take(8)
        .map(String::from)
        .collect();
    let mut out = String::new();
    for c in words.join(" ").chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(48);
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slugs() {
        assert_eq!(slug("Empty input!"), "empty-input");
        assert_eq!(slug("one two three four five six seven eight nine"), {
            "one-two-three-four-five-six-seven-eight"
        });
        assert_eq!(slug(&"a".repeat(60)).len(), 48);
        assert_eq!(slug("ü!"), "");
    }

    #[test]
    fn names_of_entries() {
        let json = json!({"skill_name": "Orders Report", "evals": [
            {},
            {"id": 2},
            {"id": 3, "eval_name": "Empty input!"},
            {"id": 4, "name": "Odd rows"},
            {"id": 5, "name": "odd rows"},
        ]});
        assert_eq!(
            case_names(&json, Path::new("none")),
            [
                "orders-report-001",
                "orders-report-2",
                "orders-report-empty-input",
                "orders-report-odd-rows",
                "orders-report-odd-rows-2",
            ]
        );
        assert_eq!(
            case_names(&json!({"evals": [{"id": 1}]}), Path::new("none")),
            ["eval-1"]
        );
        assert!(case_names(&json!([1]), Path::new("none")).is_empty());
    }
}
