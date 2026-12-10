//! Integration tests against the `anthropics/skills` repository.
//!
//! These tests run aigent commands against real-world skill definitions
//! from <https://github.com/anthropics/skills> (pinned snapshot in
//! `tests/fixtures/anthropics-skills/`; see its `PIN` file for the commit,
//! the licence rule and the update procedure).
//!
//! The diagnostic codes expected for each skill are data, recorded in
//! `expected.json` next to the fixtures, so a new diagnostic is a reviewed
//! diff and adding a skill needs no change here.
//!
//! Gated with `#[ignore]` — run with:
//!   cargo test --test anthropics_skills -- --ignored
//!
//! To rewrite the expected codes after an intended change:
//!   UPDATE_EXPECTED=1 cargo test --test anthropics_skills -- --ignored codes_match_expected

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;
use serde::{Deserialize, Serialize};

const FIXTURES: &str = "tests/fixtures/anthropics-skills";
const UPDATE_COMMAND: &str =
    "UPDATE_EXPECTED=1 cargo test --test anthropics_skills -- --ignored codes_match_expected";

/// Skill directory name to its sorted diagnostic codes, duplicates kept.
type Codes = BTreeMap<String, Vec<String>>;

/// Contents of `expected.json`.
#[derive(Deserialize, Serialize)]
struct Expected {
    /// Upstream skills left out of the snapshot, with the reason.
    excluded: BTreeMap<String, String>,
    skills: Codes,
}

fn aigent() -> Command {
    Command::cargo_bin("aigent").unwrap()
}

fn expected_path() -> String {
    format!("{FIXTURES}/expected.json")
}

fn load_expected() -> Expected {
    let text = std::fs::read_to_string(expected_path()).unwrap();
    serde_json::from_str(&text).expect("expected.json should be valid")
}

/// Names of the skill directories in the snapshot.
fn snapshot_dirs() -> BTreeSet<String> {
    let dirs: BTreeSet<String> = std::fs::read_dir(FIXTURES)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    assert!(!dirs.is_empty(), "no skills in {FIXTURES}");
    dirs
}

/// Run `aigent check` over the snapshot and collect the codes per skill.
fn actual_codes() -> Codes {
    let output = aigent()
        .args(["check", "--recursive", "--format", "json", FIXTURES])
        .output()
        .unwrap();
    let entries: Vec<serde_json::Value> =
        serde_json::from_slice(&output.stdout).expect("check should produce a JSON array");
    entries
        .iter()
        .map(|entry| {
            let path = Path::new(entry["path"].as_str().unwrap());
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            let mut codes: Vec<String> = entry["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["code"].as_str().unwrap().to_string())
                .collect();
            codes.sort();
            (name, codes)
        })
        .collect()
}

/// Codes in `left` that are not matched one to one by codes in `right`.
fn unmatched(left: &[String], right: &[String]) -> Vec<String> {
    let mut rest = right.to_vec();
    left.iter()
        .filter(|code| match rest.iter().position(|r| r == *code) {
            Some(i) => {
                rest.remove(i);
                false
            }
            None => true,
        })
        .cloned()
        .collect()
}

/// One line per skill whose codes differ; empty when the two agree.
fn diff_codes(expected: &Codes, actual: &Codes) -> Vec<String> {
    let names: BTreeSet<&String> = expected.keys().chain(actual.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| match (expected.get(name), actual.get(name)) {
            (Some(e), Some(a)) if e == a => None,
            (Some(e), Some(a)) => {
                let mut line = format!("{name}:");
                for code in unmatched(a, e) {
                    line.push_str(&format!(" +{code}"));
                }
                for code in unmatched(e, a) {
                    line.push_str(&format!(" -{code}"));
                }
                Some(line)
            }
            (None, Some(a)) => Some(format!("{name}: not recorded, reports [{}]", a.join(" "))),
            (_, None) => Some(format!("{name}: recorded, but not in the snapshot")),
        })
        .collect()
}

// ── Expected codes ──────────────────────────────────────────────────

#[test]
#[ignore]
fn codes_match_expected() {
    let mut expected = load_expected();
    let actual = actual_codes();

    if std::env::var_os("UPDATE_EXPECTED").is_some() {
        expected.skills = actual;
        let json = serde_json::to_string_pretty(&expected).unwrap();
        std::fs::write(expected_path(), json + "\n").unwrap();
        return;
    }

    let diff = diff_codes(&expected.skills, &actual);
    assert!(
        diff.is_empty(),
        "diagnostic codes differ from {} (+ new, - gone):\n  {}\n\n\
         If the change is intended, rewrite the file and review its diff:\n  {UPDATE_COMMAND}\n",
        expected_path(),
        diff.join("\n  "),
    );
}

#[test]
#[ignore]
fn excluded_skills_are_not_in_snapshot() {
    let dirs = snapshot_dirs();
    for name in load_expected().excluded.keys() {
        assert!(!dirs.contains(name), "{name} is excluded but present");
    }
}

#[test]
fn diff_codes_reports_each_kind_of_change() {
    let codes = |entries: &[(&str, &[&str])]| -> Codes {
        entries
            .iter()
            .map(|(name, codes)| {
                let codes = codes.iter().map(|c| c.to_string()).collect();
                (name.to_string(), codes)
            })
            .collect()
    };
    let expected = codes(&[
        ("changed", &["I002", "W001"]),
        ("gone", &["I003"]),
        ("same", &["I003"]),
    ]);
    let actual = codes(&[
        ("added", &["E007", "I003"]),
        ("changed", &["W001", "W001", "W002"]),
        ("same", &["I003"]),
    ]);

    assert!(diff_codes(&expected, &expected).is_empty());
    assert_eq!(
        diff_codes(&expected, &actual),
        [
            "added: not recorded, reports [E007 I003]",
            "changed: +W001 +W002 -I002",
            "gone: recorded, but not in the snapshot",
        ]
    );
}

// ── Other commands, over every skill in the snapshot ────────────────

#[test]
#[ignore]
fn properties_of_every_skill() {
    for name in snapshot_dirs() {
        let output = aigent()
            .args(["properties", &format!("{FIXTURES}/{name}")])
            .output()
            .unwrap();
        assert!(output.status.success(), "{name}: properties failed");
        let parsed: serde_json::Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("{name}: properties should produce valid JSON: {e}"));
        assert!(parsed["name"].is_string(), "{name}: missing 'name'");
        assert!(
            parsed["description"].is_string(),
            "{name}: missing 'description'"
        );
    }
}

#[test]
#[ignore]
fn prompt_of_every_skill() {
    for name in snapshot_dirs() {
        aigent()
            .args(["prompt", &format!("{FIXTURES}/{name}")])
            .assert()
            .success()
            .stdout(predicate::str::contains("<skill>").count(1));
    }
}

#[test]
#[ignore]
fn score_of_every_skill() {
    for name in snapshot_dirs() {
        let output = aigent()
            .args(["score", &format!("{FIXTURES}/{name}"), "--format", "json"])
            .output()
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("{name}: score should produce valid JSON: {e}"));
        let total = parsed["total"].as_u64().expect("total should be a number");
        assert!(total > 0, "{name}: score total should be > 0");
    }
}

/// Generate a prompt from all skills at once (multi-dir mode).
#[test]
#[ignore]
fn prompt_multi_generates_all_skills() {
    let dirs = snapshot_dirs();
    aigent()
        .arg("prompt")
        .args(dirs.iter().map(|name| format!("{FIXTURES}/{name}")))
        .assert()
        .success()
        .stdout(predicate::str::contains("<skill>").count(dirs.len()));
}

// ── Known failures and recursive discovery ──────────────────────────

/// The official template fails validation because `name: template-skill`
/// doesn't match the directory name `template`.
#[test]
#[ignore]
fn validate_template_fails_name_mismatch() {
    aigent()
        .args(["validate", &format!("{FIXTURES}/template")])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not match directory name"));
}

/// The summary of a recursive run agrees with the recorded codes.
#[test]
#[ignore]
fn validate_recursive_finds_all_skills() {
    let skills = load_expected().skills;
    let has = |codes: &[String], prefix: char| codes.iter().any(|c| c.starts_with(prefix));
    let errors = skills.values().filter(|c| has(c, 'E')).count();
    let warnings = skills
        .values()
        .filter(|c| has(c, 'W') && !has(c, 'E'))
        .count();
    let total = skills.len();
    let ok = total - errors - warnings;
    aigent()
        .args(["validate", "--recursive", FIXTURES])
        .assert()
        .failure() // at least template has an error
        .stderr(predicate::str::contains(format!(
            "{total} skills: {ok} ok, {errors} errors, {warnings} warnings only"
        )));
}
