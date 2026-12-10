//! Commands agree with each other: the same skill gets the same answer whichever way
//! its path is written and whichever command reads it.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::cargo_bin_cmd;
use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::tempdir;

const DESCRIPTION: &str = "Processes files. Use when files need processing.";

fn aigent() -> Command {
    cargo_bin_cmd!("aigent")
}

/// A skill folder `name` under `parent`, with the given frontmatter lines after the
/// description, and the given body.
fn skill_in(parent: &Path, folder: &str, name: &str, extra: &str, body: &str) -> PathBuf {
    let dir = parent.join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {DESCRIPTION}\n{extra}---\n{body}"),
    )
    .unwrap();
    dir
}

fn stdout_json(cmd: &mut Command) -> serde_json::Value {
    let output = cmd.output().unwrap();
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON ({e}): {:?}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn codes(json: &serde_json::Value) -> Vec<String> {
    json.as_array()
        .unwrap()
        .iter()
        .flat_map(|entry| entry["diagnostics"].as_array().unwrap().clone())
        .map(|d| d["code"].as_str().unwrap().to_string())
        .collect()
}

// ── The directory-name check, however the path is written ───────────

#[test]
fn name_mismatch_is_found_from_inside_the_folder() {
    let parent = tempdir().unwrap();
    let dir = skill_in(parent.path(), "wrong-dir", "other-name", "", "Body\n");
    let message = "name 'other-name' does not match directory name 'wrong-dir'";
    for args in [
        vec!["validate"],
        vec!["validate", "."],
        vec!["validate", "SKILL.md"],
        vec!["validate", "--recursive", "SKILL.md"],
        vec!["validate", "--recursive"],
        vec!["check", "SKILL.md"],
        vec!["check", "--recursive", "SKILL.md"],
    ] {
        aigent()
            .args(&args)
            .current_dir(&dir)
            .assert()
            .failure()
            .stderr(predicate::str::contains(message))
            .stderr(predicate::str::contains("cannot read directory").not());
    }
    let from_inside = stdout_json(
        aigent()
            .args(["score", ".", "--format", "json"])
            .current_dir(&dir),
    );
    let from_outside = stdout_json(aigent().args(["score", "--format", "json"]).arg(&dir));
    assert_eq!(from_inside["total"], from_outside["total"]);
    assert_eq!(from_inside["structural"]["checks"][1]["passed"], false);
}

#[test]
fn skill_md_as_argument_inside_the_folder() {
    let parent = tempdir().unwrap();
    let dir = skill_in(
        parent.path(),
        "processing-files",
        "processing-files",
        "",
        "Body\n",
    );
    aigent()
        .args(["doc", "SKILL.md"])
        .current_dir(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("## processing-files"));
    aigent()
        .args(["prompt", "SKILL.md"])
        .current_dir(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("<name>processing-files</name>"));
    aigent()
        .args(["properties", "SKILL.md"])
        .current_dir(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("processing-files"));
}

// ── allowed-tools as a YAML list ─────────────────────────────────────

#[test]
fn allowed_tools_list_is_read_by_every_command() {
    let parent = tempdir().unwrap();
    let list = "allowed-tools:\n  - Bash(git add *)\n  - Read\n";
    let dir = skill_in(
        parent.path(),
        "processing-files",
        "processing-files",
        list,
        "Body\n",
    );

    // standard: accepted, with a warning of its own code.
    let json = stdout_json(aigent().args(["validate", "--format", "json"]).arg(&dir));
    assert_eq!(codes(&json), ["W003"]);
    aigent().arg("validate").arg(&dir).assert().success();

    // claude-code and permissive: nothing to say.
    for target in ["claude-code", "permissive"] {
        aigent()
            .args(["validate", "--target", target])
            .arg(&dir)
            .assert()
            .success()
            .stderr(predicate::str::is_match(r"(?m)^ok$").unwrap());
    }

    // check, score, properties, prompt and probe read the skill.
    aigent()
        .args(["check", "--target", "claude-code"])
        .arg(&dir)
        .assert()
        .success()
        .stderr(predicate::str::contains("cannot read properties").not());
    let score = stdout_json(aigent().args(["score", "--format", "json"]).arg(&dir));
    assert_eq!(score["total"], 100, "{score}");
    let properties = stdout_json(aigent().arg("properties").arg(&dir));
    assert_eq!(properties["allowed-tools"], "Bash(git add *), Read");
    aigent()
        .arg("prompt")
        .arg(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("<name>processing-files</name>"));
    aigent()
        .args(["probe", "--query", "process files"])
        .arg(&dir)
        .assert()
        .success();
}

#[test]
fn fields_of_the_wrong_type_fail_in_validate_as_in_check() {
    let parent = tempdir().unwrap();
    for (extra, code) in [
        ("allowed-tools:\n  bash: true\n", "E020"),
        ("allowed-tools:\n  - 1\n  - [a]\n", "E020"),
        ("license: 42\n", "E019"),
    ] {
        let dir = skill_in(
            parent.path(),
            "processing-files",
            "processing-files",
            extra,
            "Body\n",
        );
        let json = stdout_json(aigent().args(["validate", "--format", "json"]).arg(&dir));
        assert_eq!(codes(&json), [code], "{extra}");
        aigent().arg("validate").arg(&dir).assert().failure();
        aigent().arg("check").arg(&dir).assert().failure();
        // The score says why the quality checks did not run.
        aigent()
            .arg("score")
            .arg(&dir)
            .assert()
            .failure()
            .stderr(predicate::str::contains("Skill could not be parsed: `"))
            .stderr(predicate::str::contains("must be a string"));
    }
}

// ── Control characters ───────────────────────────────────────────────

#[test]
fn control_characters_in_the_description_are_reported() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-files");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: processing-files\ndescription: \"Processes files.\\e[2J\\e[1;32mok Use when needed.\"\n---\nBody\n",
    )
    .unwrap();
    let output = aigent().arg("validate").arg(&dir).output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "a warning, not an error");
    assert!(
        stderr.contains("description contains 2 control character(s) [W004]"),
        "{stderr}"
    );
    assert!(
        !stderr.contains('\u{1b}'),
        "no raw escape reaches the terminal"
    );
    assert!(!stderr.lines().any(|l| l.trim() == "ok"), "{stderr}");
}

#[test]
fn line_breaks_in_a_description_are_not_control_characters() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-files");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: processing-files\ndescription: |\n  Processes files.\n  Use when\tneeded.\n---\nBody\n",
    )
    .unwrap();
    aigent()
        .arg("validate")
        .arg(&dir)
        .assert()
        .success()
        .stderr(predicate::str::contains("W004").not());
}

// ── Conflict checks ──────────────────────────────────────────────────

#[test]
fn a_folder_given_twice_is_checked_once() {
    let parent = tempdir().unwrap();
    let dir = skill_in(
        parent.path(),
        "processing-files",
        "processing-files",
        "",
        "Body\n",
    );
    for command in ["validate", "check"] {
        let json = stdout_json(
            aigent()
                .args([command, "--format", "json"])
                .arg(&dir)
                .arg(&dir)
                .arg(dir.join("SKILL.md"))
                .arg(dir.join(".")),
        );
        assert_eq!(json.as_array().unwrap().len(), 1, "{command}: {json}");
        assert!(
            !codes(&json).iter().any(|c| c.starts_with('C')),
            "{command}: {json}"
        );
    }
    // Overlapping --recursive paths.
    let json = stdout_json(
        aigent()
            .args(["validate", "--recursive", "--format", "json"])
            .arg(parent.path())
            .arg(&dir),
    );
    assert_eq!(json.as_array().unwrap().len(), 1, "{json}");
}

#[test]
fn name_collision_names_the_locations_in_validate_and_check() {
    let parent = tempdir().unwrap();
    let a = skill_in(
        parent.path(),
        "a/processing-files",
        "processing-files",
        "",
        "Body\n",
    );
    let b = parent.path().join("b/processing-files");
    fs::create_dir_all(&b).unwrap();
    fs::write(
        b.join("SKILL.md"),
        "---\nname: processing-files\ndescription: Summarizes meeting notes. Use when a meeting ends.\n---\nBody\n",
    )
    .unwrap();
    for command in ["validate", "check"] {
        let json = stdout_json(aigent().args([command, "--format", "json"]).arg(&a).arg(&b));
        let entries = json.as_array().unwrap();
        let cross = entries.last().unwrap();
        assert_eq!(cross["path"], "<cross-skill>", "{command}: {json}");
        let c001: Vec<_> = cross["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == "C001")
            .collect();
        assert_eq!(c001.len(), 1, "{command}: {json}");
        let message = c001[0]["message"].as_str().unwrap();
        assert!(message.contains("appears in 2 locations: "), "{message}");
        for dir in [&a, &b] {
            let location = fs::canonicalize(dir).unwrap().join("SKILL.md");
            assert!(
                message.contains(&location.display().to_string()),
                "{message}"
            );
        }
        aigent()
            .arg(command)
            .arg(&a)
            .arg(&b)
            .assert()
            .stderr(predicate::str::contains("Cross-skill conflicts:"))
            .stderr(predicate::str::contains("[C001]"));
    }
    // --no-validate leaves the conflict checks out, as it does the other checks of validate.
    aigent()
        .args(["check", "--no-validate"])
        .arg(&a)
        .arg(&b)
        .assert()
        .stderr(predicate::str::contains("C001").not());
}

#[test]
fn description_overlaps_are_capped() {
    let parent = tempdir().unwrap();
    for i in 0..15 {
        let name = format!("processing-files-{i}");
        skill_in(parent.path(), &name, &name, "", "Body\n");
    }
    // 15 skills with one description: 105 pairs.
    let json = stdout_json(
        aigent()
            .args(["validate", "--recursive", "--format", "json"])
            .arg(parent.path()),
    );
    let c002 = codes(&json).iter().filter(|c| *c == "C002").count();
    assert_eq!(c002, 51, "50 pairs and the count of the rest");
    aigent()
        .args(["validate", "--recursive"])
        .arg(parent.path())
        .assert()
        .stderr(predicate::str::contains(
            "description overlap: 55 more pair(s) not shown",
        ));
}

// ── Output ───────────────────────────────────────────────────────────

#[test]
fn text_output_shows_code_and_suggestion() {
    let parent = tempdir().unwrap();
    let dir = skill_in(parent.path(), "My--Skill", "My--Skill", "", "Body\n");
    for command in ["validate", "check"] {
        aigent()
            .arg(command)
            .arg(&dir)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "name contains consecutive hyphens [E006]\n",
            ))
            .stderr(predicate::str::contains(
                "  suggestion: Remove consecutive hyphens: 'My-Skill'\n",
            ));
    }
}

#[test]
fn nothing_to_validate_still_prints_json() {
    let empty = tempdir().unwrap();
    for command in ["validate", "check"] {
        let mut cmd = aigent();
        cmd.args([command, "--recursive", "--format", "json"])
            .arg(empty.path());
        assert_eq!(stdout_json(&mut cmd), serde_json::json!([]));
        cmd.assert()
            .failure()
            .stderr(predicate::str::contains("No SKILL.md files found"));
        // Text output is as before: nothing on stdout.
        aigent()
            .args([command, "--recursive"])
            .arg(empty.path())
            .assert()
            .failure()
            .stdout("");
    }
}

#[test]
fn errors_name_the_path() {
    let parent = tempdir().unwrap();
    let missing = parent.path().join("nope");
    for command in ["properties", "upgrade"] {
        aigent()
            .arg(command)
            .arg(&missing)
            .assert()
            .failure()
            .stderr(predicate::str::contains("nope: "))
            .stderr(predicate::str::contains("SKILL.md not found"));
    }
}

#[test]
fn score_of_a_missing_folder_is_an_error() {
    let parent = tempdir().unwrap();
    let missing = parent.path().join("nope");
    for format in ["text", "json"] {
        aigent()
            .args(["score", "--format", format])
            .arg(&missing)
            .assert()
            .code(1)
            .stdout("")
            .stderr(predicate::str::contains("nope: no such skill folder"))
            .stderr(predicate::str::contains("Score:").not());
    }
    // A folder without SKILL.md is still scored.
    aigent()
        .arg("score")
        .arg(parent.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("Score: "));
}

// ── Links and scripts ────────────────────────────────────────────────

#[test]
fn links_with_titles_and_other_schemes_are_not_missing_files() {
    let parent = tempdir().unwrap();
    let body = "See [guide](guide.md \"The guide\"), [mail](mailto:someone@example.com),\n\
                [call](tel:+123), [spaced](<my notes.md>) and [root](/etc/hosts).\n";
    let dir = skill_in(
        parent.path(),
        "processing-files",
        "processing-files",
        "",
        body,
    );
    fs::write(dir.join("guide.md"), "Guide\n").unwrap();
    fs::write(dir.join("my notes.md"), "Notes\n").unwrap();
    let json = stdout_json(
        aigent()
            .args(["validate", "--structure", "--format", "json"])
            .arg(&dir),
    );
    assert_eq!(codes(&json), ["S006"], "{json}");
    let message = json[0]["diagnostics"][0]["message"].as_str().unwrap();
    assert_eq!(message, "absolute path in reference link: '/etc/hosts'");
}

#[cfg(unix)]
#[test]
fn scripts_in_subfolders_need_execute_permission() {
    use std::os::unix::fs::PermissionsExt;

    let parent = tempdir().unwrap();
    let dir = skill_in(
        parent.path(),
        "processing-files",
        "processing-files",
        "",
        "Body\n",
    );
    fs::create_dir(dir.join("scripts")).unwrap();
    let script = dir.join("scripts/run.sh");
    fs::write(&script, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();
    let json = stdout_json(
        aigent()
            .args(["validate", "--structure", "--format", "json"])
            .arg(&dir),
    );
    assert_eq!(codes(&json), ["S002"], "{json}");
    let message = json[0]["diagnostics"][0]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "script missing execute permission: 'scripts/run.sh'"
    );
}

// ── The probe score ──────────────────────────────────────────────────

#[test]
fn probe_score_is_at_most_one() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("validating-skills");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: validating-skills\ndescription: Check, lint, verify and validate skill files. Use when you validate a skill.\n---\nBody\n",
    )
    .unwrap();
    let json = stdout_json(
        aigent()
            .args(["probe", "--query", "validate", "--format", "json"])
            .arg(&dir),
    );
    let score = json["score"].as_f64().unwrap();
    assert!(score <= 1.0, "score {score}");
    assert_eq!(json["lexical_match"], "Strong");
}

// ── A byte order mark ────────────────────────────────────────────────

#[test]
fn byte_order_mark_is_named() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-files");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        format!("\u{feff}---\nname: processing-files\ndescription: {DESCRIPTION}\n---\nBody\n"),
    )
    .unwrap();
    aigent()
        .arg("validate")
        .arg(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("byte order mark"));
}
