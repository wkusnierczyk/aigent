//! Smoke tests running the core commands against the skills bundled with the
//! project (`skills/`). Real-world frontmatter (`argument-hint`, `context`,
//! `allowed-tools`, nested metadata) exercises paths that synthetic fixtures miss.

use assert_cmd::cargo::cargo_bin_cmd;
use assert_cmd::Command;

/// Every bundled skill, with a query its description should match.
const BUNDLED: &[(&str, &str)] = &[
    ("aigent-builder", "create a new skill from a description"),
    ("aigent-validator", "validate a skill file"),
    ("aigent-scorer", "review skill quality and score it"),
    ("aigent-tester", "run tests.yml for my skill"),
];

fn aigent() -> Command {
    cargo_bin_cmd!("aigent")
}

fn path(name: &str) -> String {
    format!("skills/{name}")
}

/// Combined stdout and stderr of a finished command.
fn output_text(assert: assert_cmd::assert::Assert) -> String {
    let out = assert.get_output().clone();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn bundled_skills_validate_clean_for_claude_code() {
    for (name, _) in BUNDLED {
        let text = output_text(
            aigent()
                .args(["validate", "--target", "claude-code", &path(name)])
                .assert()
                .success(),
        );
        assert!(
            !text.contains("warning:") && !text.contains("error:"),
            "{name}: unexpected diagnostics:\n{text}"
        );
    }
}

#[test]
fn bundled_skills_check_has_no_errors_or_warnings() {
    for (name, _) in BUNDLED {
        let text = output_text(
            aigent()
                .args(["check", "--target", "claude-code", &path(name)])
                .assert()
                .success(),
        );
        assert!(
            !text.contains("warning:") && !text.contains("error:"),
            "{name}: unexpected diagnostics:\n{text}"
        );
    }
}

#[test]
fn bundled_skills_are_already_formatted() {
    for (name, _) in BUNDLED {
        aigent()
            .args(["format", "--check", &path(name)])
            .assert()
            .success();
    }
}

#[test]
fn bundled_skills_score_above_zero() {
    for (name, _) in BUNDLED {
        // `score` exits non-zero below 100; only the reported value matters here.
        let out = aigent().args(["score", &path(name)]).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let score: u32 = text
            .lines()
            .find_map(|l| l.strip_prefix("Score: "))
            .and_then(|l| l.split('/').next())
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or_else(|| panic!("{name}: no score in output:\n{text}"));
        assert!(score > 0, "{name}: score should be positive");
    }
}

#[test]
fn bundled_skills_probe_matches() {
    for (name, query) in BUNDLED {
        let out = aigent()
            .args(["probe", "-q", query, "--format", "json", &path(name)])
            .output()
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{name}: probe output is not JSON: {e}"));
        let category = json.as_array().and_then(|a| a.first()).unwrap_or(&json)["lexical_match"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(
            category == "Strong" || category == "Weak",
            "{name}: expected a lexical match for {query:?}, got {category:?}"
        );
    }
}

#[test]
fn bundled_skills_properties_parse() {
    for (name, _) in BUNDLED {
        let out = aigent()
            .args(["properties", &path(name)])
            .assert()
            .success();
        let json: serde_json::Value =
            serde_json::from_slice(&out.get_output().stdout).expect("properties is JSON");
        assert_eq!(json["name"], *name);
        assert!(json["description"].as_str().is_some_and(|d| !d.is_empty()));
    }
}
