use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::cargo_bin_cmd;
use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::tempdir;

/// Pattern that matches a standalone "ok" line in CLI output.
const OK_LINE: &str = r"(?m)^\s*ok\s*$";

/// Return a `Command` for the `aigent` binary built by Cargo.
fn aigent() -> Command {
    cargo_bin_cmd!("aigent")
}

/// Create a temp dir with a named subdirectory containing a SKILL.md.
/// Returns the parent TempDir (for lifetime) and the path to the subdirectory.
fn make_skill_dir(name: &str, content: &str) -> (tempfile::TempDir, PathBuf) {
    let parent = tempdir().unwrap();
    let dir = parent.path().join(name);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), content).unwrap();
    (parent, dir)
}

// ── Global flags ────────────────────────────────────────────────────

#[test]
fn help_flag() {
    aigent()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("AI agent skill builder"));
}

#[test]
fn version_flag() {
    aigent()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn about_flag() {
    aigent()
        .arg("--about")
        .assert()
        .success()
        .stdout(predicate::str::contains("aigent:"))
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")))
        .stdout(predicate::str::contains("author:"))
        .stdout(predicate::str::contains("developer:"))
        .stdout(predicate::str::contains("licence:"))
        .stdout(predicate::str::contains(
            "https://www.apache.org/licenses/LICENSE-2.0",
        ));
}

#[test]
fn no_args_shows_usage() {
    aigent()
        .assert()
        .failure()
        .stderr(predicate::str::contains("Usage"));
}

// ── validate ────────────────────────────────────────────────────────

#[test]
fn validate_valid_skill() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nShort body.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

#[test]
fn validate_missing_name() {
    let (_parent, dir) =
        make_skill_dir("bad-skill", "---\ndescription: A test skill\n---\nBody.\n");
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("name"));
}

#[test]
fn validate_missing_skill_md() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("no-skill");
    fs::create_dir(&dir).unwrap();
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("SKILL.md"));
}

#[test]
fn validate_warnings_only_exit_zero() {
    // Body with > 500 lines triggers a warning but no error.
    let long_body = "line\n".repeat(501);
    let content = format!("---\nname: warn-skill\ndescription: A test skill\n---\n{long_body}");
    let (_parent, dir) = make_skill_dir("warn-skill", &content);
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:"));
}

#[test]
fn validate_skill_md_file_path() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nShort body.\n",
    );
    let skill_md = dir.join("SKILL.md");
    aigent()
        .args(["validate", skill_md.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

// ── properties ──────────────────────────────────────────────────────

#[test]
fn properties_valid() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["properties", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"name\""))
        .stdout(predicate::str::contains("my-skill"));
}

#[test]
fn properties_invalid() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("no-skill");
    fs::create_dir(&dir).unwrap();
    aigent()
        .args(["properties", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("aigent properties:"));
}

#[test]
fn read_properties_alias_works() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["read-properties", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"name\""));
}

#[test]
fn read_properties_skill_md_file_path() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let skill_md = dir.join("SKILL.md");
    aigent()
        .args(["read-properties", skill_md.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"name\""));
}

// ── to-prompt ───────────────────────────────────────────────────────

#[test]
fn to_prompt_single_skill() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["to-prompt", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("<available_skills>"))
        .stdout(predicate::str::contains("<name>my-skill</name>"));
}

#[test]
fn to_prompt_multiple_skills() {
    let (_p1, d1) = make_skill_dir(
        "skill-one",
        "---\nname: skill-one\ndescription: First\n---\nBody.\n",
    );
    let (_p2, d2) = make_skill_dir(
        "skill-two",
        "---\nname: skill-two\ndescription: Second\n---\nBody.\n",
    );
    let out = aigent()
        .args(["to-prompt", d1.to_str().unwrap(), d2.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "expected exit code 0");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.matches("<skill>").count(), 2);
    assert!(stdout.contains("<name>skill-one</name>"));
    assert!(stdout.contains("<name>skill-two</name>"));
}

#[test]
fn to_prompt_no_directories() {
    // The current directory is the default, and it holds no skill: nothing is printed.
    let empty = tempdir().unwrap();
    aigent()
        .current_dir(empty.path())
        .args(["to-prompt"])
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("no valid skills found"));
}

#[test]
fn to_prompt_mixed_valid_and_invalid() {
    let (_p1, good) = make_skill_dir(
        "good-skill",
        "---\nname: good-skill\ndescription: Works\n---\nBody.\n",
    );
    let parent = tempdir().unwrap();
    let bad = parent.path().join("bad-skill");
    fs::create_dir(&bad).unwrap();
    // bad has no SKILL.md
    let out = aigent()
        .args(["to-prompt", good.to_str().unwrap(), bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "expected exit code 0");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.matches("<skill>").count(), 1);
    assert!(stdout.contains("<name>good-skill</name>"));
}

// ── new (skill creation) ──────────────────────────────────────────

#[test]
fn new_deterministic_creates_dir() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-pdf-files");
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--dir",
            dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created skill"));
    assert!(dir.join("SKILL.md").exists());
}

#[test]
fn new_with_name_override() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("my-pdf-tool");
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--name",
            "my-pdf-tool",
            "--dir",
            dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("my-pdf-tool"));
}

#[test]
fn new_with_dir_override() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("custom-output");
    // Use --name matching the dir name so validation passes.
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--name",
            "custom-output",
            "--dir",
            dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("custom-output"));
    assert!(dir.join("SKILL.md").exists());
}

// ── init ───────────────────────────────────────────────────────────

#[test]
fn init_in_empty_dir() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("new-skill");
    aigent()
        .args(["init", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created"));
    assert!(dir.join("SKILL.md").exists());
}

#[test]
fn init_where_skill_md_exists() {
    let (_parent, dir) = make_skill_dir(
        "existing",
        "---\nname: existing\ndescription: Test\n---\nBody.\n",
    );
    aigent()
        .args(["init", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
}

#[test]
fn init_with_dir_arg() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("specified-dir");
    aigent()
        .args(["init", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created"));
    assert!(dir.join("SKILL.md").exists());
}

#[test]
fn new_skill_passes_validate() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("roundtrip-skill");
    // Create the skill.
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--name",
            "roundtrip-skill",
            "--dir",
            dir.to_str().unwrap(),
        ])
        .assert()
        .success();
    // Validate the built skill.
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success();
}

// ── --format flag ──────────────────────────────────────────────────

#[test]
fn validate_format_text_default() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--format", "text"])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

#[test]
fn validate_format_json_valid() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let output = aigent()
        .args(["validate", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let arr = json.as_array().unwrap();
    assert_eq!(arr.len(), 1, "expected single entry in array");
    assert!(arr[0].get("path").is_some(), "entry should have 'path'");
    let diags = arr[0]["diagnostics"].as_array().unwrap();
    assert!(diags.is_empty(), "expected no diagnostics");
}

#[test]
fn validate_format_json_with_errors() {
    let (_parent, dir) =
        make_skill_dir("bad-skill", "---\ndescription: A test skill\n---\nBody.\n");
    let output = aigent()
        .args(["validate", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let arr = json.as_array().unwrap();
    assert_eq!(arr.len(), 1, "expected single entry in array");
    assert!(arr[0].get("path").is_some(), "entry should have 'path'");
    let diags = arr[0]["diagnostics"].as_array().unwrap();
    assert!(!diags.is_empty());
    // Check that diagnostics have expected structure.
    let first = &diags[0];
    assert!(first.get("severity").is_some());
    assert!(first.get("code").is_some());
    assert!(first.get("message").is_some());
}

#[test]
fn validate_format_json_with_warnings() {
    let long_body = "line\n".repeat(501);
    let content = format!("---\nname: warn-skill\ndescription: A test skill\n---\n{long_body}");
    let (_parent, dir) = make_skill_dir("warn-skill", &content);
    let output = aigent()
        .args(["validate", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success()); // warnings don't cause failure
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let arr = json.as_array().unwrap();
    assert_eq!(arr.len(), 1, "expected single entry in array");
    let diags = arr[0]["diagnostics"].as_array().unwrap();
    assert!(
        diags.iter().any(|d| d["severity"] == "warning"),
        "expected warning diagnostic in JSON output"
    );
}

// ── --target flag ──────────────────────────────────────────────────

#[test]
fn validate_target_standard_warns_on_claude_code_fields() {
    let (_parent, dir) = make_skill_dir(
        "ext-skill",
        "---\nname: ext-skill\ndescription: desc\nargument-hint: \"[file]\"\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--target", "standard"])
        .assert()
        .success() // warnings only, not errors
        .stderr(
            predicate::str::contains("warning:").and(predicate::str::contains("argument-hint")),
        );
}

#[test]
fn validate_target_claude_code_accepts_extension_fields() {
    let (_parent, dir) = make_skill_dir(
        "ext-skill",
        "---\nname: ext-skill\ndescription: desc\nargument-hint: \"[file]\"\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--target", "claude-code"])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

#[test]
fn validate_target_permissive_no_unknown_field_warnings() {
    let (_parent, dir) = make_skill_dir(
        "custom-skill",
        "---\nname: custom-skill\ndescription: desc\ncustom-field: value\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--target", "permissive"])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

// ── check command (validate + semantic) ───────────────────────────

#[test]
fn check_shows_info_diagnostics() {
    // Name is not gerund, description has no trigger phrase and is vague.
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps\n---\nBody.\n",
    );
    aigent()
        .args(["check", dir.to_str().unwrap()])
        .assert()
        .success() // lint info never causes failure
        .stderr(predicate::str::contains("info:"));
}

#[test]
fn validate_without_check_no_info_diagnostics() {
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("info:").not());
}

#[test]
fn check_no_validate_skips_conformance() {
    // A skill with invalid name format — should fail validate, but
    // --no-validate skips conformance so only semantic checks run.
    let (_parent, dir) = make_skill_dir(
        "UPPERCASE",
        "---\nname: UPPERCASE\ndescription: Helps with things\n---\nBody.\n",
    );
    // Without --no-validate: fails because name has uppercase.
    aigent()
        .args(["check", dir.to_str().unwrap()])
        .assert()
        .failure();
    // With --no-validate: only semantic checks, which are info-level.
    aigent()
        .args(["check", dir.to_str().unwrap(), "--no-validate"])
        .assert()
        .success()
        .stderr(predicate::str::contains("info:"));
}

// ── lint alias (maps to check) ────────────────────────────────────

#[test]
fn lint_alias_shows_info() {
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps\n---\nBody.\n",
    );
    // `lint` is an alias for `check` — runs validate + semantic checks.
    aigent()
        .args(["lint", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("info:"));
}

#[test]
fn check_perfect_skill_no_output() {
    let (_parent, dir) = make_skill_dir(
        "processing-pdfs",
        "---\nname: processing-pdfs\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .args(["check", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

#[test]
fn check_json_format() {
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps\n---\nBody.\n",
    );
    let output = aigent()
        .args(["check", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    // Check outputs array-of-objects: [{"path": ..., "diagnostics": [...]}].
    let arr = json.as_array().unwrap();
    assert!(!arr.is_empty());
    let diags = arr[0]["diagnostics"].as_array().unwrap();
    assert!(!diags.is_empty());
    assert!(diags.iter().all(|d| d["severity"] == "info"));
}

// ── multi-dir validation ───────────────────────────────────────────

#[test]
fn validate_multiple_dirs() {
    let (_p1, d1) = make_skill_dir(
        "skill-one",
        "---\nname: skill-one\ndescription: First skill\n---\nBody.\n",
    );
    let (_p2, d2) = make_skill_dir(
        "skill-two",
        "---\nname: skill-two\ndescription: Second skill\n---\nBody.\n",
    );
    aigent()
        .args(["validate", d1.to_str().unwrap(), d2.to_str().unwrap()])
        .assert()
        .success();
}

#[test]
fn validate_multiple_dirs_with_errors() {
    let (_p1, d1) = make_skill_dir(
        "good-skill",
        "---\nname: good-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let (_p2, d2) = make_skill_dir("bad-skill", "---\ndescription: No name\n---\nBody.\n");
    aigent()
        .args(["validate", d1.to_str().unwrap(), d2.to_str().unwrap()])
        .assert()
        .failure() // any error → failure
        .stderr(predicate::str::contains("skills:"));
}

// ── --recursive flag ───────────────────────────────────────────────

#[test]
fn validate_recursive_discovers_skills() {
    let parent = tempdir().unwrap();
    let skill_a = parent.path().join("skill-a");
    let skill_b = parent.path().join("skill-b");
    fs::create_dir(&skill_a).unwrap();
    fs::create_dir(&skill_b).unwrap();
    fs::write(
        skill_a.join("SKILL.md"),
        "---\nname: skill-a\ndescription: First\n---\nBody.\n",
    )
    .unwrap();
    fs::write(
        skill_b.join("SKILL.md"),
        "---\nname: skill-b\ndescription: Second\n---\nBody.\n",
    )
    .unwrap();
    aigent()
        .args(["validate", parent.path().to_str().unwrap(), "--recursive"])
        .assert()
        .success()
        .stderr(predicate::str::contains("skills:"));
}

#[test]
fn validate_recursive_no_skills_found() {
    let parent = tempdir().unwrap();
    // Empty dir, no SKILL.md files.
    aigent()
        .args(["validate", parent.path().to_str().unwrap(), "--recursive"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("No SKILL.md files found"));
}

// ── --apply-fixes flag ─────────────────────────────────────────────

#[test]
fn validate_apply_fixes_uppercase_name() {
    let (_parent, dir) = make_skill_dir(
        "myskill",
        "---\nname: MySkill\ndescription: A valid skill for testing\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--apply-fixes"])
        .assert()
        .stderr(predicate::str::contains("Applied"));
    // After fix, re-validate should pass (name lowercased).
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(
        content.contains("name: myskill"),
        "name should be lowercased: {content}"
    );
}

#[test]
fn validate_apply_fixes_xml_tags_in_description() {
    let (_parent, dir) = make_skill_dir(
        "test",
        "---\nname: test\ndescription: A <b>bold</b> skill for testing\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--apply-fixes"])
        .assert()
        .stderr(predicate::str::contains("Applied"));
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(
        !content.contains("<b>"),
        "XML tags should be removed: {content}"
    );
}

// ── recursive mode with file path ───────────────────────────────────

#[test]
fn validate_recursive_with_file_path_input() {
    // Passing a SKILL.md file path with --recursive should resolve to
    // the parent and discover skills from there.
    let parent = tempdir().unwrap();
    let skill_a = parent.path().join("skill-a");
    let skill_b = parent.path().join("skill-b");
    fs::create_dir(&skill_a).unwrap();
    fs::create_dir(&skill_b).unwrap();
    fs::write(
        skill_a.join("SKILL.md"),
        "---\nname: skill-a\ndescription: First\n---\nBody.\n",
    )
    .unwrap();
    fs::write(
        skill_b.join("SKILL.md"),
        "---\nname: skill-b\ndescription: Second\n---\nBody.\n",
    )
    .unwrap();
    // Pass a file path (SKILL.md) instead of a directory with --recursive.
    let skill_a_md = skill_a.join("SKILL.md");
    aigent()
        .args(["validate", skill_a_md.to_str().unwrap(), "--recursive"])
        .assert()
        .success();
}

// ── JSON output shape consistency ───────────────────────────────────

#[test]
fn validate_json_shape_consistent_single_and_multi_dir() {
    // Both single-dir and multi-dir should produce the same JSON shape:
    // an array of objects with "path" and "diagnostics" keys.
    let (_p1, d1) = make_skill_dir(
        "json-skill-one",
        "---\nname: json-skill-one\ndescription: First\n---\nBody.\n",
    );
    let (_p2, d2) = make_skill_dir(
        "json-skill-two",
        "---\nname: json-skill-two\ndescription: Second\n---\nBody.\n",
    );

    // Single dir.
    let single = aigent()
        .args(["validate", d1.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    let single_json: serde_json::Value =
        serde_json::from_str(&String::from_utf8(single.stdout).unwrap()).unwrap();

    // Multi dir.
    let multi = aigent()
        .args([
            "validate",
            d1.to_str().unwrap(),
            d2.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    let multi_json: serde_json::Value =
        serde_json::from_str(&String::from_utf8(multi.stdout).unwrap()).unwrap();

    // Both should be arrays.
    assert!(single_json.is_array(), "single-dir JSON should be an array");
    assert!(multi_json.is_array(), "multi-dir JSON should be an array");

    // Both entries should have the same shape: {path, diagnostics}.
    let single_entry = &single_json.as_array().unwrap()[0];
    let multi_entry = &multi_json.as_array().unwrap()[0];
    assert!(
        single_entry.get("path").is_some(),
        "single-dir entry should have 'path'"
    );
    assert!(
        single_entry.get("diagnostics").is_some(),
        "single-dir entry should have 'diagnostics'"
    );
    assert!(
        multi_entry.get("path").is_some(),
        "multi-dir entry should have 'path'"
    );
    assert!(
        multi_entry.get("diagnostics").is_some(),
        "multi-dir entry should have 'diagnostics'"
    );
}

// ── M11: to-prompt --format flag ──────────────────────────────────

#[test]
fn to_prompt_format_json() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let output = aigent()
        .args(["to-prompt", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(json.is_array());
    let arr = json.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["name"], "my-skill");
}

#[test]
fn to_prompt_format_yaml() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["to-prompt", dir.to_str().unwrap(), "--format", "yaml"])
        .assert()
        .success()
        .stdout(predicate::str::contains("skills:"))
        .stdout(predicate::str::contains("- name: my-skill"));
}

#[test]
fn to_prompt_format_markdown() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["to-prompt", dir.to_str().unwrap(), "--format", "markdown"])
        .assert()
        .success()
        .stdout(predicate::str::contains("# Available Skills"))
        .stdout(predicate::str::contains("## my-skill"));
}

#[test]
fn to_prompt_budget_flag() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["to-prompt", dir.to_str().unwrap(), "--budget"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Token budget"))
        .stderr(predicate::str::contains("Total:"));
}

// ── M11: to-prompt --output flag ──────────────────────────────────

#[test]
fn to_prompt_output_creates_file() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let out_dir = tempdir().unwrap();
    let out_file = out_dir.path().join("prompt.xml");
    aigent()
        .args([
            "to-prompt",
            dir.to_str().unwrap(),
            "--output",
            out_file.to_str().unwrap(),
        ])
        .assert()
        .failure() // exit 1 = changed (file didn't exist)
        .stderr(predicate::str::contains("Updated"));
    assert!(out_file.exists());
    let content = fs::read_to_string(&out_file).unwrap();
    assert!(content.contains("<available_skills>"));
}

#[test]
fn to_prompt_output_unchanged_exit_zero() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let out_dir = tempdir().unwrap();
    let out_file = out_dir.path().join("prompt.xml");
    // First run: creates file (exit 1).
    aigent()
        .args([
            "to-prompt",
            dir.to_str().unwrap(),
            "--output",
            out_file.to_str().unwrap(),
        ])
        .assert()
        .failure();
    // Second run: same input, should be unchanged (exit 0).
    aigent()
        .args([
            "to-prompt",
            dir.to_str().unwrap(),
            "--output",
            out_file.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("Unchanged"));
}

#[test]
fn to_prompt_output_with_format() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    let out_dir = tempdir().unwrap();
    let out_file = out_dir.path().join("prompt.json");
    aigent()
        .args([
            "to-prompt",
            dir.to_str().unwrap(),
            "--format",
            "json",
            "--output",
            out_file.to_str().unwrap(),
        ])
        .assert()
        .failure(); // exit 1 = changed
    let content = fs::read_to_string(&out_file).unwrap();
    let json: serde_json::Value = serde_json::from_str(&content).unwrap();
    assert!(json.is_array());
}

// ── M11: init --template flag ─────────────────────────────────────

#[test]
fn init_with_template_reference_guide() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("ref-skill");
    aigent()
        .args([
            "init",
            dir.to_str().unwrap(),
            "--template",
            "reference-guide",
        ])
        .assert()
        .success();
    assert!(dir.join("SKILL.md").exists());
    assert!(dir.join("REFERENCE.md").exists());
    assert!(dir.join("EXAMPLES.md").exists());
}

#[test]
fn init_with_template_code_skill() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("code-skill");
    aigent()
        .args(["init", dir.to_str().unwrap(), "--template", "code-skill"])
        .assert()
        .success();
    assert!(dir.join("SKILL.md").exists());
    assert!(dir.join("scripts/run.sh").exists());
}

#[test]
fn init_with_template_claude_code() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("cc-skill");
    aigent()
        .args(["init", dir.to_str().unwrap(), "--template", "claude-code"])
        .assert()
        .success();
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(content.contains("user-invocable: true"));
}

// ── M12: score subcommand ──────────────────────────────────────────

#[test]
fn score_perfect_skill_exits_zero() {
    let (_parent, dir) = make_skill_dir(
        "processing-pdfs",
        "---\nname: processing-pdfs\ndescription: >-\n  Processes PDF files and generates detailed reports.\n  Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .args(["score", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("Score: 100/100"));
}

#[test]
fn score_imperfect_skill_exits_nonzero() {
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps\n---\nBody.\n",
    );
    aigent()
        .args(["score", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Score:"));
}

#[test]
fn score_json_format() {
    let (_parent, dir) = make_skill_dir(
        "processing-pdfs",
        "---\nname: processing-pdfs\ndescription: >-\n  Processes PDF files and generates detailed reports.\n  Use when working with documents.\n---\nBody.\n",
    );
    let output = aigent()
        .args(["score", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["total"], 100);
    assert_eq!(json["max"], 100);
}

#[test]
fn score_missing_skill_exits_nonzero() {
    let parent = tempdir().unwrap();
    aigent()
        .args(["score", parent.path().to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Score:"));
}

// ── M12: --structure flag ──────────────────────────────────────────

#[test]
fn validate_structure_flag_accepted() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--structure"])
        .assert()
        .success();
}

#[test]
fn validate_structure_detects_missing_reference() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\n\nSee [guide](guide.md) for details.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--structure"])
        .assert()
        .success() // structure checks are warnings, not errors
        .stderr(predicate::str::contains("warning:").and(predicate::str::contains("guide.md")));
}

#[test]
fn validate_structure_clean_skill_no_warnings() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\n\nSee [guide](guide.md) for details.\n",
    );
    fs::write(dir.join("guide.md"), "# Guide").unwrap();
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--structure"])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
}

// ── M12: doc subcommand ──────────────────────────────────────────

#[test]
fn doc_generates_markdown_catalog() {
    let (_parent, dir) = make_skill_dir(
        "my-doc-skill",
        "---\nname: my-doc-skill\ndescription: A documented skill\n---\nBody.\n",
    );
    aigent()
        .args(["doc", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("# Skill Catalog"))
        .stdout(predicate::str::contains("## my-doc-skill"))
        .stdout(predicate::str::contains("A documented skill"));
}

#[test]
fn doc_no_args_defaults_to_current_dir() {
    // With default_value = ".", `doc` without args uses the current directory.
    // From a non-skill directory, it warns and fails without a catalog.
    let empty = tempdir().unwrap();
    aigent()
        .current_dir(empty.path())
        .arg("doc")
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("cannot read skill properties"))
        .stderr(predicate::str::contains("no valid skills found"));
}

#[test]
fn doc_output_writes_file() {
    let (_parent, dir) = make_skill_dir(
        "doc-out-skill",
        "---\nname: doc-out-skill\ndescription: Outputs to file\n---\nBody.\n",
    );
    let outdir = tempdir().unwrap();
    let outfile = outdir.path().join("catalog.md");
    aigent()
        .args([
            "doc",
            dir.to_str().unwrap(),
            "--output",
            outfile.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("Updated"));
    let content = fs::read_to_string(&outfile).unwrap();
    assert!(content.contains("# Skill Catalog"));
    assert!(content.contains("doc-out-skill"));
}

#[test]
fn doc_output_unchanged_on_rerun() {
    let (_parent, dir) = make_skill_dir(
        "doc-stable",
        "---\nname: doc-stable\ndescription: Stable\n---\nBody.\n",
    );
    let outdir = tempdir().unwrap();
    let outfile = outdir.path().join("catalog.md");
    // First run: creates file.
    aigent()
        .args([
            "doc",
            dir.to_str().unwrap(),
            "--output",
            outfile.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("Updated"));
    // Second run: content unchanged → "Unchanged".
    aigent()
        .args([
            "doc",
            dir.to_str().unwrap(),
            "--output",
            outfile.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("Unchanged"));
}

#[test]
fn doc_recursive_discovers_nested_skills() {
    let parent = tempdir().unwrap();
    let nested = parent.path().join("skills").join("nested-skill");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join("SKILL.md"),
        "---\nname: nested-skill\ndescription: Found recursively\n---\nBody.\n",
    )
    .unwrap();
    aigent()
        .args([
            "doc",
            parent.path().join("skills").to_str().unwrap(),
            "--recursive",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("nested-skill"));
}

// ── M12: test subcommand ─────────────────────────────────────────

#[test]
fn probe_skill_shows_lexical_match_status() {
    let (_parent, dir) = make_skill_dir(
        "test-skill-activate",
        "---\nname: test-skill-activate\ndescription: Processes PDF files and extracts text. Use when working with PDF documents.\n---\nBody.\n",
    );
    aigent()
        .args([
            "probe",
            dir.to_str().unwrap(),
            "--query",
            "process PDF files",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Lexical match:"))
        .stdout(predicate::str::contains("STRONG"));
}

#[test]
fn probe_skill_no_match_query() {
    let (_parent, dir) = make_skill_dir(
        "test-no-match",
        "---\nname: test-no-match\ndescription: Manages database connections\n---\nBody.\n",
    );
    aigent()
        .args([
            "probe",
            dir.to_str().unwrap(),
            "--query",
            "deploy kubernetes cluster",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("NONE"));
}

#[test]
fn probe_skill_json_format() {
    let (_parent, dir) = make_skill_dir(
        "test-json",
        "---\nname: test-json\ndescription: Processes PDF files\n---\nBody.\n",
    );
    let output = aigent()
        .args([
            "probe",
            dir.to_str().unwrap(),
            "--query",
            "process PDF",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["name"], "test-json");
    assert_eq!(json["lexical_match"], "Strong");
    assert!(json.get("activation").is_none());
    assert!(json["estimated_tokens"].as_u64().unwrap() > 0);
}

#[test]
fn probe_wraps_long_description_aligned() {
    let long_desc = "Validates AI agent skill definitions against the Anthropic agent \
        skill specification checking all frontmatter fields and body guidelines";
    let content = format!("---\nname: wrap-test\ndescription: {long_desc}\n---\nBody.\n");
    let (_parent, dir) = make_skill_dir("wrap-test", &content);
    let output = aigent()
        .args(["probe", dir.to_str().unwrap(), "--query", "validate skill"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let desc_lines: Vec<&str> = stdout
        .lines()
        .skip_while(|l| !l.starts_with("Description:"))
        .take_while(|l| !l.is_empty())
        .collect();
    assert!(
        desc_lines.len() > 1,
        "expected wrapped description, got: {desc_lines:?}",
    );
    // Continuation lines must be indented to value column (16 spaces).
    for line in &desc_lines[1..] {
        assert!(
            line.starts_with("                "),
            "continuation line not aligned: {line:?}",
        );
    }
}

#[test]
fn probe_skill_missing_dir_exits_nonzero() {
    aigent()
        .args(["probe", "/nonexistent/skill", "--query", "some query"])
        .assert()
        .failure();
}

// ── M12: upgrade subcommand ──────────────────────────────────────

#[test]
fn upgrade_detects_missing_compatibility() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-test",
        "---\nname: upgrade-test\ndescription: A basic skill\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("[fix] U001"))
        .stderr(predicate::str::contains("compatibility"));
}

#[test]
fn upgrade_detects_missing_trigger_phrase() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-trigger",
        "---\nname: upgrade-trigger\ndescription: Does something\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("[info] U002"))
        .stderr(predicate::str::contains("trigger phrase"));
}

#[test]
fn upgrade_clean_skill_no_suggestions() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-clean",
        "---\nname: upgrade-clean\ndescription: >-\n  Manages user sessions. Use when handling authentication.\ncompatibility: claude-code\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("No upgrade suggestions"));
}

#[test]
fn upgrade_apply_modifies_skill() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-apply",
        "---\nname: upgrade-apply\ndescription: A basic skill\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--apply"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Applied"));
    // Verify the file was updated.
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(content.contains("compatibility"));
}

#[test]
fn upgrade_full_reports_suggestions() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-full-test",
        "---\nname: upgrade-full-test\ndescription: A basic skill\n---\nBody.\n",
    );
    // Without --apply, exits 1 when suggestions exist (same as upgrade without --full).
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--full"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("[fix] U001"))
        .stderr(predicate::str::contains("compatibility"));
}

#[test]
fn upgrade_full_apply_fixes_then_upgrades() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-full-apply",
        "---\nname: upgrade-full-apply\ndescription: A basic skill\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--full", "--apply"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Applied"));
    // Verify the file was updated.
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(content.contains("compatibility"));
}

#[test]
fn upgrade_apply_does_not_regress_score() {
    // Regression test for #143: upgrade --apply should not add fields that
    // cause score to drop.
    let (_parent, dir) = make_skill_dir(
        "upgrade-score-regress",
        "---\nname: upgrade-score-regress\ndescription: A basic skill\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--apply"])
        .assert()
        .success();
    // Score after upgrade must not contain "Unknown fields found".
    let output = aigent()
        .args(["score", dir.to_str().unwrap()])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("Unknown fields found"),
        "upgrade --apply should not introduce unknown fields:\n{stderr}",
    );
}

#[test]
fn upgrade_summary_counts_fixes_and_info_separately() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-summary",
        "---\nname: upgrade-summary\ndescription: A basic skill\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("1 fix(es)"))
        .stderr(predicate::str::contains("informational suggestion(s)"));
}

#[test]
fn upgrade_dry_run_accepted() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-dry-run",
        "---\nname: upgrade-dry-run\ndescription: A basic skill\n---\nBody.\n",
    );
    // --dry-run is equivalent to no flags (default is dry-run).
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--dry-run"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("[fix] U001"));
}

#[test]
fn upgrade_dry_run_conflicts_with_apply() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-conflict",
        "---\nname: upgrade-conflict\ndescription: A basic skill\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--dry-run", "--apply"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn upgrade_json_output_has_structured_suggestions() {
    let (_parent, dir) = make_skill_dir(
        "upgrade-json",
        "---\nname: upgrade-json\ndescription: A basic skill\n---\nBody.\n",
    );
    let output = aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let suggestions = parsed["suggestions"].as_array().unwrap();
    assert!(!suggestions.is_empty());
    // Each suggestion should have code, kind, message fields.
    for s in suggestions {
        assert!(s["code"].is_string(), "suggestion missing 'code' field");
        assert!(s["kind"].is_string(), "suggestion missing 'kind' field");
        assert!(
            s["message"].is_string(),
            "suggestion missing 'message' field"
        );
    }
    // U001 should be kind "fix".
    let u001 = suggestions.iter().find(|s| s["code"] == "U001");
    assert!(u001.is_some(), "U001 not found in suggestions");
    assert_eq!(u001.unwrap()["kind"], "fix");
}

#[test]
fn upgrade_info_only_exits_success() {
    // When only informational suggestions remain (no fixes), exit 0.
    let (_parent, dir) = make_skill_dir(
        "upgrade-info-only",
        "---\nname: upgrade-info-only\ndescription: A basic skill\ncompatibility: claude-code\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("[info] U002"))
        .stderr(predicate::str::contains("no auto-fixes available"));
}

#[test]
fn upgrade_full_exits_failure_on_validation_errors() {
    // Finding #1: --full must exit 1 when validate/lint reports errors,
    // even if there are no unapplied fix suggestions.
    let (_parent, dir) = make_skill_dir(
        "upgrade-full-err",
        "---\nname: UPPERCASE-NAME\ndescription: >-\n  Manages things. Use when needed.\ncompatibility: claude-code\n---\nBody.\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--full"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("[full] error"));
}

#[test]
fn upgrade_full_json_includes_diagnostics() {
    // Finding #2: --full --format json must include full-mode diagnostics.
    let (_parent, dir) = make_skill_dir(
        "upgrade-full-json",
        "---\nname: UPPERCASE-JSON\ndescription: >-\n  Manages things. Use when needed.\ncompatibility: claude-code\n---\nBody.\n",
    );
    let output = aigent()
        .args([
            "upgrade",
            dir.to_str().unwrap(),
            "--full",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(
        parsed["diagnostics"].is_array(),
        "JSON output missing 'diagnostics' field when --full produces errors"
    );
    let diags = parsed["diagnostics"].as_array().unwrap();
    assert!(
        diags
            .iter()
            .any(|d| d.as_str().unwrap_or("").contains("[full] error")),
        "diagnostics should contain [full] error entries"
    );
}

// ── M13: CLI renames and aliases (#76) ───────────────────────────

#[test]
fn new_command_creates_skill() {
    let parent = tempdir().unwrap();
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--dir",
            parent.path().join("processing-pdf-files").to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created skill"));
}

#[test]
fn create_alias_produces_same_as_new() {
    let parent = tempdir().unwrap();
    // `create` is an alias for `new` — should produce same result.
    aigent()
        .args([
            "--no-llm",
            "create",
            "Analyze logs",
            "--dir",
            parent.path().join("analyzing-logs").to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created skill"));
}

#[test]
fn prompt_command_works() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["prompt", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("<available_skills>"));
}

#[test]
fn to_prompt_alias_works() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: A test skill\n---\nBody.\n",
    );
    aigent()
        .args(["to-prompt", dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("<available_skills>"));
}

#[test]
fn probe_command_shows_lexical_match() {
    let (_parent, dir) = make_skill_dir(
        "processing-pdf-files",
        "---\nname: processing-pdf-files\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .args([
            "probe",
            dir.to_str().unwrap(),
            "--query",
            "process PDF files",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Lexical match:"));
}

#[test]
fn probe_defaults_to_current_dir() {
    let (_parent, dir) = make_skill_dir(
        "processing-pdf-files",
        "---\nname: processing-pdf-files\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .args(["probe", "--query", "process PDF files"])
        .current_dir(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("Lexical match:"));
}

#[test]
fn probe_multiple_dirs_ranked() {
    let parent = tempdir().unwrap();
    let dir_a = parent.path().join("skill-a");
    let dir_b = parent.path().join("skill-b");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();
    fs::write(
        dir_a.join("SKILL.md"),
        "---\nname: skill-a\ndescription: Processes PDF files and extracts text\n---\nBody.\n",
    )
    .unwrap();
    fs::write(
        dir_b.join("SKILL.md"),
        "---\nname: skill-b\ndescription: Manages database connections\n---\nBody.\n",
    )
    .unwrap();
    aigent()
        .args([
            "probe",
            dir_a.to_str().unwrap(),
            dir_b.to_str().unwrap(),
            "--query",
            "process PDF files",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("skill-a"))
        .stdout(predicate::str::contains("skill-b"));
}

#[test]
fn check_runs_validate_and_lint() {
    // A skill with a lint issue (no trigger phrase) but valid spec.
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps with things\n---\nBody.\n",
    );
    // `check` should run both validate (passes) and semantic lint (finds issues).
    aigent()
        .args(["check", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("info:"));
}

#[test]
fn lint_alias_maps_to_check() {
    let (_parent, dir) = make_skill_dir(
        "helper",
        "---\nname: helper\ndescription: Helps with things\n---\nBody.\n",
    );
    // `lint` is an alias for `check`.
    aigent()
        .args(["lint", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("info:"));
}

// ── M13: build (plugin assembly) (#83) ───────────────────────────

#[test]
fn build_assembles_single_skill() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Does things\n---\nBody.\n",
    );
    let output = tempdir().unwrap();
    let out_dir = output.path().join("plugin");
    aigent()
        .args([
            "build",
            dir.to_str().unwrap(),
            "--output",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Assembled 1 skill"));
    assert!(out_dir.join(".claude-plugin/plugin.json").exists());
    assert!(out_dir.join("skills/my-skill/SKILL.md").exists());
}

#[test]
fn build_assembles_multiple_skills() {
    let (_p1, d1) = make_skill_dir(
        "skill-one",
        "---\nname: skill-one\ndescription: First\n---\nBody.\n",
    );
    let (_p2, d2) = make_skill_dir(
        "skill-two",
        "---\nname: skill-two\ndescription: Second\n---\nBody.\n",
    );
    let output = tempdir().unwrap();
    let out_dir = output.path().join("plugin");
    aigent()
        .args([
            "build",
            d1.to_str().unwrap(),
            d2.to_str().unwrap(),
            "--output",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Assembled 2 skill"));
}

#[test]
fn build_with_validate_rejects_invalid() {
    let (_parent, dir) = make_skill_dir(
        "bad-skill",
        "---\ndescription: Missing name field\n---\nBody.\n",
    );
    let output = tempdir().unwrap();
    let out_dir = output.path().join("plugin");
    aigent()
        .args([
            "build",
            dir.to_str().unwrap(),
            "--output",
            out_dir.to_str().unwrap(),
            "--validate",
        ])
        .assert()
        .failure();
}

#[test]
fn build_plugin_json_valid() {
    let (_parent, dir) = make_skill_dir(
        "test-skill",
        "---\nname: test-skill\ndescription: Does things\n---\nBody.\n",
    );
    let output = tempdir().unwrap();
    let out_dir = output.path().join("plugin");
    aigent()
        .args([
            "build",
            dir.to_str().unwrap(),
            "--output",
            out_dir.to_str().unwrap(),
            "--name",
            "my-plugin",
        ])
        .assert()
        .success();
    let json_str = fs::read_to_string(out_dir.join(".claude-plugin/plugin.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&json_str).unwrap();
    assert_eq!(json["name"], "my-plugin");
    assert_eq!(json["version"], "0.1.0");
}

// ── M13: fmt subcommand (#76) ────────────────────────────────────

#[test]
fn fmt_already_formatted_no_change() {
    // Keys are already in canonical order.
    let (_parent, dir) = make_skill_dir(
        "formatted-skill",
        "---\nname: formatted-skill\ndescription: Does things\ncompatibility: claude-code\nmetadata:\n  version: '1.0'\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("Formatted").not());
}

#[test]
fn fmt_reorders_keys() {
    // metadata before name — should be reordered.
    let (_parent, dir) = make_skill_dir(
        "unformatted-skill",
        "---\nmetadata:\n  version: '1.0'\nname: unformatted-skill\ndescription: Does things\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("Formatted"));
    // Verify the file was reordered.
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    let name_pos = content.find("name:").unwrap();
    let meta_pos = content.find("metadata:").unwrap();
    assert!(
        name_pos < meta_pos,
        "name should come before metadata after fmt"
    );
}

#[test]
fn fmt_check_unformatted_exits_nonzero() {
    let (_parent, dir) = make_skill_dir(
        "check-skill",
        "---\nmetadata:\n  version: '1.0'\nname: check-skill\ndescription: Does things\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap(), "--check"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Would reformat"))
        .stderr(predicate::str::contains("---"))
        .stderr(predicate::str::contains("+++"))
        .stderr(predicate::str::contains("@@"));
    // File should NOT have been modified.
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(
        content.starts_with("---\nmetadata:"),
        "file should be unchanged in --check mode"
    );
}

#[test]
fn fmt_check_shows_diff_content() {
    let (_parent, dir) = make_skill_dir(
        "diff-skill",
        "---\nallowed-tools: Bash\nname: diff-skill\ndescription: Does things\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap(), "--check"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("-allowed-tools"))
        .stderr(predicate::str::contains("+allowed-tools"));
}

#[test]
fn fmt_check_formatted_no_diff() {
    let (_parent, dir) = make_skill_dir(
        "nodiff-skill",
        "---\nname: nodiff-skill\ndescription: Does things\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap(), "--check"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Would reformat").not())
        .stderr(predicate::str::contains("@@").not());
}

#[test]
fn fmt_check_formatted_exits_zero() {
    let (_parent, dir) = make_skill_dir(
        "clean-skill",
        "---\nname: clean-skill\ndescription: Does things\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap(), "--check"])
        .assert()
        .success();
}

#[test]
fn fmt_preserves_values_after_reorder() {
    let (_parent, dir) = make_skill_dir(
        "preserve-test",
        "---\ncompatibility: claude-code\nname: preserve-test\ndescription: >-\n  A multiline description\n  that spans two lines\nmetadata:\n  version: '1.0'\n  author: test\n---\n# Body\n\nParagraph.\n",
    );
    aigent()
        .args(["fmt", dir.to_str().unwrap()])
        .assert()
        .success();
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    // All values should be preserved.
    assert!(content.contains("name: preserve-test"));
    assert!(content.contains("A multiline description"));
    assert!(content.contains("compatibility: claude-code"));
    assert!(content.contains("version: '1.0'"));
    assert!(content.contains("# Body"));
    // Should still be valid.
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success();
}

#[test]
fn format_alias_works() {
    let (_parent, dir) = make_skill_dir(
        "alias-test",
        "---\nname: alias-test\ndescription: Does things\n---\nBody.\n",
    );
    // `format` is an alias for `fmt`.
    aigent()
        .args(["format", dir.to_str().unwrap(), "--check"])
        .assert()
        .success();
}

// ── M12: watch mode (no-feature build) ───────────────────────────

// With the feature the command watches until it is interrupted, so this runs without it only.
#[cfg(not(feature = "watch"))]
#[test]
fn watch_flag_without_feature_exits_with_message() {
    let (_parent, dir) = make_skill_dir(
        "watch-test",
        "---\nname: watch-test\ndescription: Testing watch\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--watch"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("watch"));
}

// ── validate --watch (with the feature) ──────────────────────────

/// Watch mode runs until it is interrupted. These tests end it with `AIGENT_WATCH_MAX_RUNS`
/// (stop after that many passes, with the status of the last one), or stop the program
/// themselves, and never wait longer than `LIMIT`.
#[cfg(feature = "watch")]
mod watch_mode {
    use super::*;
    use std::io::Read;
    use std::process::{Child, Command as Process, Stdio};
    use std::sync::{Arc, Mutex};
    use std::thread::{sleep, JoinHandle};
    use std::time::{Duration, Instant};

    /// The line that ends each pass but the last.
    const WATCHING: &str = "Watching for changes";
    /// The longest a test waits for the program.
    const LIMIT: Duration = Duration::from_secs(30);
    /// Long enough for a change to be seen and a pass to follow it, if one is going to.
    const SETTLE: Duration = Duration::from_millis(1500);

    const GOOD: &str = "---\nname: my-skill\ndescription: Formats reports. Use when a report needs formatting.\n---\nBody.\n";
    const UPPERCASE: &str = "---\nname: My-Skill\ndescription: Formats reports. Use when a report needs formatting.\n---\nBody.\n";
    const NO_DESCRIPTION: &str = "---\nname: my-skill\n---\nBody.\n";

    /// A running `aigent validate --watch`, with what it has written to stderr so far.
    struct Watched {
        child: Child,
        stderr: Arc<Mutex<String>>,
        reader: Option<JoinHandle<()>>,
    }

    impl Watched {
        fn start(args: &[&str], max_runs: Option<u32>) -> Self {
            let mut command = Process::new(assert_cmd::cargo::cargo_bin!("aigent"));
            command
                .arg("validate")
                .arg("--watch")
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .env_remove("AIGENT_WATCH_MAX_RUNS");
            if let Some(max) = max_runs {
                command.env("AIGENT_WATCH_MAX_RUNS", max.to_string());
            }
            let mut child = command.spawn().unwrap();
            let mut pipe = child.stderr.take().unwrap();
            let stderr = Arc::new(Mutex::new(String::new()));
            let sink = Arc::clone(&stderr);
            let reader = std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buffer) {
                    if n == 0 {
                        break;
                    }
                    sink.lock()
                        .unwrap()
                        .push_str(&String::from_utf8_lossy(&buffer[..n]));
                }
            });
            Watched {
                child,
                stderr,
                reader: Some(reader),
            }
        }

        fn output(&self) -> String {
            self.stderr.lock().unwrap().clone()
        }

        /// The number of passes that have ended with the program still watching.
        fn passes(&self) -> usize {
            self.output().matches(WATCHING).count()
        }

        /// Waits until that many passes have ended.
        fn wait_for_passes(&self, passes: usize) {
            let start = Instant::now();
            while self.passes() < passes {
                assert!(
                    start.elapsed() < LIMIT,
                    "no pass {passes} within {LIMIT:?}; output:\n{}",
                    self.output()
                );
                sleep(Duration::from_millis(20));
            }
        }

        /// Waits until the output from `from` on has the text; returns where it ends.
        fn wait_for_text(&self, from: usize, text: &str) -> usize {
            let start = Instant::now();
            loop {
                let output = self.output();
                if let Some(at) = output[from..].find(text) {
                    return from + at + text.len();
                }
                assert!(
                    start.elapsed() < LIMIT,
                    "no {text:?} within {LIMIT:?}; output:\n{output}"
                );
                sleep(Duration::from_millis(20));
            }
        }

        fn running(&mut self) -> bool {
            self.child.try_wait().unwrap().is_none()
        }

        /// Waits for the program to end by itself; returns its status and all its output.
        fn end(mut self) -> (i32, String) {
            let start = Instant::now();
            let status = loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    break status;
                }
                assert!(
                    start.elapsed() < LIMIT,
                    "still running after {LIMIT:?}; output:\n{}",
                    self.output()
                );
                sleep(Duration::from_millis(20));
            };
            if let Some(reader) = self.reader.take() {
                reader.join().unwrap();
            }
            (status.code().unwrap_or(-1), self.output())
        }
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The text after the n-th "Watching" line (from 1).
    fn after_pass(output: &str, n: usize) -> &str {
        let mut rest = output;
        for _ in 0..n {
            let at = rest.find(WATCHING).expect("a pass that ended");
            rest = &rest[at..];
            rest = &rest[rest.find('\n').map_or(rest.len(), |i| i + 1)..];
        }
        rest
    }

    #[test]
    fn a_pass_prints_what_validate_prints() {
        // One skill with an error.
        let (_one, bad) = make_skill_dir("my-skill", UPPERCASE);
        // Two skills with one name: a cross-skill conflict.
        let two = tempdir().unwrap();
        for group in ["a", "b"] {
            let dir = two.path().join(group).join("my-skill");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("SKILL.md"), GOOD).unwrap();
        }
        let empty = two.path().join("a").join("empty");
        fs::create_dir(&empty).unwrap();
        let cases: [(&[&str], &str); 3] = [
            (&[bad.to_str().unwrap()], "uppercase"),
            (
                &["--recursive", "--structure", two.path().to_str().unwrap()],
                "Cross-skill conflicts",
            ),
            (
                &["--recursive", empty.to_str().unwrap()],
                "No SKILL.md files found",
            ),
        ];
        for (args, expected) in cases {
            let plain = aigent().arg("validate").args(args).output().unwrap();
            let plain_text = String::from_utf8_lossy(&plain.stderr).into_owned();
            assert!(plain_text.contains(expected), "{plain_text}");

            let (code, text) = Watched::start(args, Some(1)).end();
            assert_eq!(text, plain_text);
            assert_eq!(Some(code), plain.status.code(), "{text}");
        }
    }

    #[test]
    fn a_burst_of_writes_ends_in_one_pass_that_shows_the_last_state() {
        let (_parent, dir) = make_skill_dir("my-skill", NO_DESCRIPTION);
        let skill = dir.join("SKILL.md");
        let watched = Watched::start(&[dir.to_str().unwrap()], Some(2));
        watched.wait_for_passes(1);
        assert!(watched.output().contains("description"));

        // A broken file, then the good one: `fs::write` truncates first, as some editors do.
        fs::write(&skill, UPPERCASE).unwrap();
        sleep(Duration::from_millis(100));
        fs::write(&skill, "").unwrap();
        sleep(Duration::from_millis(100));
        fs::write(&skill, GOOD).unwrap();

        let (code, output) = watched.end();
        let second = after_pass(&output, 1);
        assert!(
            predicate::str::is_match(OK_LINE).unwrap().eval(second),
            "{output}"
        );
        assert!(!second.contains("uppercase"), "{output}");
        assert!(!second.contains("---"), "{output}");
        assert_eq!(code, 0, "{output}");
    }

    #[test]
    fn a_change_right_after_a_pass_is_not_dropped() {
        let (_parent, dir) = make_skill_dir("my-skill", GOOD);
        let skill = dir.join("SKILL.md");
        let watched = Watched::start(&[dir.to_str().unwrap()], Some(3));
        watched.wait_for_passes(1);
        fs::write(&skill, UPPERCASE).unwrap();
        watched.wait_for_passes(2);
        assert!(after_pass(&watched.output(), 1).contains("uppercase"));

        // The second pass has just ended.
        fs::write(&skill, NO_DESCRIPTION).unwrap();
        let (code, output) = watched.end();
        let third = after_pass(&output, 2);
        assert!(third.contains("description"), "{output}");
        assert!(!third.contains("uppercase"), "{output}");
        assert_eq!(code, 1, "{output}");
    }

    #[test]
    fn a_path_that_cannot_be_watched_exits_1() {
        let parent = tempdir().unwrap();
        let missing = parent.path().join("nope");
        for args in [
            vec![missing.to_str().unwrap()],
            vec!["--recursive", missing.to_str().unwrap()],
        ] {
            let (code, output) = Watched::start(&args, None).end();
            assert_eq!(code, 1, "{output}");
            assert!(output.contains("cannot watch"), "{output}");
            assert!(output.contains("nope"), "{output}");
            assert!(!output.contains(WATCHING), "{output}");
        }
    }

    #[test]
    fn recursive_watches_what_was_given_and_notices_a_new_skill() {
        let parent = tempdir().unwrap();
        let home = parent.path().join("home");
        fs::create_dir(&home).unwrap();
        let mut watched = Watched::start(&["--recursive", home.to_str().unwrap()], Some(2));
        watched.wait_for_passes(1);
        assert!(watched.output().contains("No SKILL.md files found"));

        // Next to the folder that was given: not watched.
        fs::write(parent.path().join("unrelated.txt"), "x").unwrap();
        sleep(SETTLE);
        assert!(watched.running(), "{}", watched.output());
        assert_eq!(watched.passes(), 1, "{}", watched.output());

        // A skill where there was none.
        let dir = home.join("my-skill");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), GOOD).unwrap();
        let (code, output) = watched.end();
        assert!(
            predicate::str::is_match(OK_LINE)
                .unwrap()
                .eval(after_pass(&output, 1)),
            "{output}"
        );
        assert_eq!(code, 0, "{output}");
    }

    #[test]
    fn recursive_in_the_current_folder_watches_it() {
        let (_parent, dir) = make_skill_dir("my-skill", GOOD);
        aigent()
            .args(["validate", "--watch", "--recursive", "."])
            .current_dir(&dir)
            .env("AIGENT_WATCH_MAX_RUNS", "1")
            .timeout(LIMIT)
            .assert()
            .success()
            .stderr(predicate::str::is_match(OK_LINE).unwrap())
            .stderr(predicate::str::contains("cannot watch").not());
    }

    /// A watched folder that is deleted takes its watch with it. The next pass says that
    /// the skill is gone, and the folder is watched again when it is back.
    #[test]
    fn a_watched_folder_that_is_deleted_and_made_again_is_watched_again() {
        for recursive in [false, true] {
            let (_parent, dir) = make_skill_dir("my-skill", GOOD);
            let skill = dir.join("SKILL.md");
            let mut args = vec![dir.to_str().unwrap()];
            if recursive {
                args.insert(0, "--recursive");
            }
            let watched = Watched::start(&args, None);
            let mut seen = watched.wait_for_text(0, WATCHING);

            // Gone: the pass reports it, as plain `validate` does.
            fs::remove_dir_all(&dir).unwrap();
            let gone = aigent().arg("validate").args(&args).output().unwrap();
            let gone = String::from_utf8_lossy(&gone.stderr).into_owned();
            assert!(!gone.trim().is_empty());
            seen = watched.wait_for_text(seen, gone.trim());
            seen = watched.wait_for_text(seen, WATCHING);

            // Back, with another content: a pass shows it.
            fs::create_dir(&dir).unwrap();
            fs::write(&skill, UPPERCASE).unwrap();
            seen = watched.wait_for_text(seen, "uppercase");
            seen = watched.wait_for_text(seen, WATCHING);

            // And a change in it is seen: the new folder is watched.
            fs::write(&skill, NO_DESCRIPTION).unwrap();
            seen = watched.wait_for_text(seen, "description");
            watched.wait_for_text(seen, WATCHING);
        }
    }

    /// The same, with the folder replaced faster than anyone looks.
    #[test]
    fn a_watched_folder_that_is_replaced_at_once_is_watched_again() {
        let (_parent, dir) = make_skill_dir("my-skill", GOOD);
        let skill = dir.join("SKILL.md");
        let watched = Watched::start(&["--recursive", dir.to_str().unwrap()], None);
        let mut seen = watched.wait_for_text(0, WATCHING);

        fs::remove_dir_all(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(&skill, UPPERCASE).unwrap();
        seen = watched.wait_for_text(seen, "uppercase");
        seen = watched.wait_for_text(seen, WATCHING);
        // Time for the watch on the new folder, if a later look has to find it.
        sleep(SETTLE);

        fs::write(&skill, NO_DESCRIPTION).unwrap();
        seen = watched.wait_for_text(seen, "description");
        watched.wait_for_text(seen, WATCHING);
    }

    /// A pass reads the files it watches. Where reading is reported as an event (Linux
    /// reports opens), it must not start the next pass, or the passes never stop.
    #[test]
    fn a_pass_does_not_start_the_next_one() {
        let (_parent, dir) = make_skill_dir("my-skill", GOOD);
        fs::create_dir(dir.join("evals")).unwrap();
        fs::write(dir.join("evals").join("evals.json"), "{}").unwrap();
        fs::create_dir(dir.join("references")).unwrap();
        fs::write(dir.join("references").join("more.md"), "More.\n").unwrap();
        let mut watched =
            Watched::start(&["--structure", "--evals", dir.to_str().unwrap()], Some(3));
        watched.wait_for_passes(1);
        sleep(SETTLE);
        assert!(watched.running(), "{}", watched.output());
        assert_eq!(watched.passes(), 1, "{}", watched.output());

        // Reading the files from outside is no reason for a pass either.
        fs::read_to_string(dir.join("SKILL.md")).unwrap();
        fs::read_dir(&dir).unwrap().count();
        sleep(SETTLE);
        assert!(watched.running(), "{}", watched.output());
        assert_eq!(watched.passes(), 1, "{}", watched.output());
    }

    #[test]
    fn watch_with_format_json_is_rejected() {
        let (_parent, dir) = make_skill_dir("my-skill", GOOD);
        aigent()
            .args(["validate", "--watch", "--format", "json"])
            .arg(&dir)
            .env("AIGENT_WATCH_MAX_RUNS", "1")
            .timeout(LIMIT)
            .assert()
            .code(2)
            .stdout("")
            .stderr(predicate::str::contains("--format json"));
    }
}

// ── M11: build --interactive flag ─────────────────────────────────

#[test]
fn new_interactive_flag_accepted() {
    // Just verify the flag is accepted (with piped "n" to cancel).
    let parent = tempdir().unwrap();
    let dir = parent.path().join("interactive-cli");
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files and extract text from documents",
            "--name",
            "interactive-cli",
            "--dir",
            dir.to_str().unwrap(),
            "--interactive",
        ])
        .write_stdin("n\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("cancelled"));
}

// ── M13: test subcommand (fixture-based) ─────────────────────────

#[test]
fn test_run_suite_all_pass() {
    let (_parent, dir) = make_skill_dir(
        "test-suite-pass",
        "---\nname: test-suite-pass\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    fs::write(
        dir.join("tests.yml"),
        "queries:\n  - input: \"process PDF files\"\n    should_match: true\n  - input: \"deploy kubernetes\"\n    should_match: false\n",
    )
    .unwrap();
    aigent()
        .args(["test", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("2 passed, 0 failed"));
}

#[test]
fn test_run_suite_with_failure() {
    let (_parent, dir) = make_skill_dir(
        "test-suite-fail",
        "---\nname: test-suite-fail\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    fs::write(
        dir.join("tests.yml"),
        "queries:\n  - input: \"process PDF files\"\n    should_match: false\n",
    )
    .unwrap();
    aigent()
        .args(["test", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("0 passed, 1 failed"));
}

#[test]
fn test_missing_tests_yml_exits_nonzero() {
    let (_parent, dir) = make_skill_dir(
        "test-no-fixture",
        "---\nname: test-no-fixture\ndescription: Does things\n---\nBody.\n",
    );
    aigent()
        .args(["test", dir.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no tests.yml"));
}

#[test]
fn test_generate_creates_tests_yml() {
    let (_parent, dir) = make_skill_dir(
        "test-gen",
        "---\nname: test-gen\ndescription: Processes documents. Use when handling files.\n---\nBody.\n",
    );
    aigent()
        .args(["test", dir.to_str().unwrap(), "--generate"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Generated"));
    let fixture_path = dir.join("tests.yml");
    assert!(fixture_path.exists());
    let content = fs::read_to_string(&fixture_path).unwrap();
    assert!(content.contains("queries:"));
    assert!(content.contains("should_match: true"));
    assert!(content.contains("should_match: false"));
}

/// `tests.yml` in a downloaded skill may be a link to a file that does not exist yet.
#[cfg(unix)]
#[test]
fn test_generate_does_not_write_through_a_dangling_link() {
    let (parent, dir) = make_skill_dir(
        "test-gen-link",
        "---\nname: test-gen-link\ndescription: Processes documents. Use when handling files.\n---\nBody.\n",
    );
    let target = parent.path().join("outside.txt");
    std::os::unix::fs::symlink(&target, dir.join("tests.yml")).unwrap();
    aigent()
        .args(["test", dir.to_str().unwrap(), "--generate"])
        .assert()
        .success()
        .stderr(predicate::str::contains("already exists"))
        .stderr(predicate::str::contains("Generated").not());
    assert!(!target.exists());
}

/// A FIFO in place of a file must not make `aigent test` wait for a writer.
#[cfg(unix)]
#[test]
fn test_refuses_a_tests_yml_that_is_not_a_regular_file() {
    let (_parent, dir) = make_skill_dir(
        "test-fifo",
        "---\nname: test-fifo\ndescription: Processes documents. Use when handling files.\n---\nBody.\n",
    );
    let made = std::process::Command::new("mkfifo")
        .arg(dir.join("tests.yml"))
        .status();
    if !made.is_ok_and(|status| status.success()) {
        return; // No mkfifo here.
    }
    aigent()
        .args(["test", dir.to_str().unwrap()])
        .timeout(std::time::Duration::from_secs(30))
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a regular file"));
}

#[test]
fn test_generate_skips_existing_tests_yml() {
    let (_parent, dir) = make_skill_dir(
        "test-gen-exists",
        "---\nname: test-gen-exists\ndescription: Does things\n---\nBody.\n",
    );
    fs::write(dir.join("tests.yml"), "queries: []\n").unwrap();
    aigent()
        .args(["test", dir.to_str().unwrap(), "--generate"])
        .assert()
        .success()
        .stderr(predicate::str::contains("already exists"));
    // Content should be unchanged.
    let content = fs::read_to_string(dir.join("tests.yml")).unwrap();
    assert_eq!(content, "queries: []\n");
}

#[test]
fn test_json_format_outputs_suite_result() {
    let (_parent, dir) = make_skill_dir(
        "test-json-suite",
        "---\nname: test-json-suite\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    fs::write(
        dir.join("tests.yml"),
        "queries:\n  - input: \"process PDF files\"\n    should_match: true\n",
    )
    .unwrap();
    let output = aigent()
        .args(["test", dir.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["passed"], 1);
    assert_eq!(json["failed"], 0);
}

// ── Default directory (#116) ────────────────────────────────────────

#[test]
fn validate_defaults_to_current_dir() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .arg("validate")
        .current_dir(&dir)
        .assert()
        .success();
}

#[test]
fn validate_explicit_path_still_works() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success();
}

#[test]
fn properties_defaults_to_current_dir() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .arg("properties")
        .current_dir(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("\"name\": \"my-skill\""));
}

#[test]
fn score_defaults_to_current_dir() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .arg("score")
        .current_dir(&dir)
        .assert()
        .stderr(predicate::str::contains("Score:"));
}

#[test]
fn fmt_check_defaults_to_current_dir() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent()
        .args(["fmt", "--check"])
        .current_dir(&dir)
        .assert()
        .success();
}

#[test]
fn check_defaults_to_current_dir() {
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    aigent().arg("check").current_dir(&dir).assert().success();
}

#[test]
fn validate_multiple_explicit_paths_no_default_prepended() {
    let parent = tempdir().unwrap();
    let dir_a = parent.path().join("skill-a");
    let dir_b = parent.path().join("skill-b");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();
    fs::write(
        dir_a.join("SKILL.md"),
        "---\nname: skill-a\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    )
    .unwrap();
    fs::write(
        dir_b.join("SKILL.md"),
        "---\nname: skill-b\ndescription: Manages database connections and queries. Use when working with databases.\n---\nBody.\n",
    )
    .unwrap();
    // When explicit paths are given, the default "." must NOT be prepended
    aigent()
        .args(["validate", dir_a.to_str().unwrap(), dir_b.to_str().unwrap()])
        .assert()
        .success();
}

#[test]
fn probe_no_skill_in_cwd_errors_gracefully() {
    let empty_dir = tempdir().unwrap();
    aigent()
        .args(["probe", "--query", "some query"])
        .current_dir(empty_dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("aigent probe:"));
}

#[test]
fn probe_multiple_dirs_json_returns_array() {
    let parent = tempdir().unwrap();
    let dir_a = parent.path().join("skill-a");
    let dir_b = parent.path().join("skill-b");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();
    fs::write(
        dir_a.join("SKILL.md"),
        "---\nname: skill-a\ndescription: Processes PDF files and extracts text\n---\nBody.\n",
    )
    .unwrap();
    fs::write(
        dir_b.join("SKILL.md"),
        "---\nname: skill-b\ndescription: Manages database connections\n---\nBody.\n",
    )
    .unwrap();
    let output = aigent()
        .args([
            "probe",
            dir_a.to_str().unwrap(),
            dir_b.to_str().unwrap(),
            "--query",
            "process PDF files",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(json.is_array(), "multi-dir JSON should be an array");
    assert_eq!(json.as_array().unwrap().len(), 2);
}

#[test]
fn probe_multiple_dirs_ranked_by_score() {
    let parent = tempdir().unwrap();
    let dir_a = parent.path().join("skill-a");
    let dir_b = parent.path().join("skill-b");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();
    fs::write(
        dir_a.join("SKILL.md"),
        "---\nname: skill-a\ndescription: Manages database connections\n---\nBody.\n",
    )
    .unwrap();
    fs::write(
        dir_b.join("SKILL.md"),
        "---\nname: skill-b\ndescription: Processes PDF files and extracts text\n---\nBody.\n",
    )
    .unwrap();
    let output = aigent()
        .args([
            "probe",
            dir_a.to_str().unwrap(),
            dir_b.to_str().unwrap(),
            "--query",
            "process PDF files",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let arr = json.as_array().unwrap();
    // skill-b (PDF) should rank higher than skill-a (database)
    assert_eq!(arr[0]["name"], "skill-b");
    assert_eq!(arr[1]["name"], "skill-a");
}

// ── validate-plugin ──────────────────────────────────────────────

/// Helper: write a plugin manifest in a temp dir and return (dir, path).
fn make_plugin_dir(content: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let path = dir.path().to_path_buf();
    write_plugin_file(&path, ".claude-plugin/plugin.json", content);
    (dir, path)
}

/// Helper: write a file of a plugin, and the folders it is in.
fn write_plugin_file(root: &Path, file: &str, content: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

const PLUGIN_MANIFEST: &str =
    r#"{ "name": "test", "description": "t", "author": "x", "homepage": "x", "license": "MIT" }"#;

/// Helper: run validate-plugin and return its success and (path, code) pairs.
fn validate_plugin_codes(path: &Path) -> (bool, Vec<(String, String)>) {
    let output = aigent()
        .args(["validate-plugin", "--format", "json"])
        .arg(path)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let codes = json.as_array().unwrap().iter().flat_map(|entry| {
        let diags = entry["diagnostics"].as_array().unwrap().iter();
        diags.map(|d| {
            let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
            (text(&entry["path"]), text(&d["code"]))
        })
    });
    (output.status.success(), codes.collect())
}

/// A plugin from an archive may hold a FIFO where a file is expected.
#[cfg(unix)]
#[test]
fn validate_plugin_refuses_a_file_that_is_not_regular() {
    let (_dir, path) = make_plugin_dir(PLUGIN_MANIFEST);
    fs::create_dir(path.join("commands")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(path.join("commands/wait.md"))
        .status();
    if !made.is_ok_and(|status| status.success()) {
        return; // No mkfifo here.
    }
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .timeout(std::time::Duration::from_secs(30))
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a regular file"));
}

/// Folders that cannot be listed must not count as empty.
#[cfg(unix)]
#[test]
fn validate_plugin_fails_on_a_folder_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = make_plugin_dir(PLUGIN_MANIFEST);
    let agents = path.join("agents");
    fs::create_dir(&agents).unwrap();
    fs::write(agents.join("one.md"), "---\nname: one\n---\nBody.\n").unwrap();
    fs::set_permissions(&agents, fs::Permissions::from_mode(0o000)).unwrap();
    let stopped = fs::read_dir(&agents).is_err();
    let (success, codes) = validate_plugin_codes(&path);
    fs::set_permissions(&agents, fs::Permissions::from_mode(0o755)).unwrap();
    if !stopped {
        return; // Run by a user whom permissions do not stop.
    }
    assert!(!success);
    assert_eq!(codes, [("agents".to_string(), "P014".to_string())]);
}

#[test]
fn validate_plugin_valid_manifest() {
    let (_dir, path) = make_plugin_dir(
        r#"{ "name": "my-plugin", "description": "A test plugin", "version": "1.0.0", "author": "Test", "homepage": "https://example.com", "license": "MIT" }"#,
    );
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("Plugin validation passed"));
}

#[test]
fn validate_plugin_missing_plugin_json() {
    let dir = tempdir().unwrap();
    aigent()
        .args(["validate-plugin", dir.path().to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no plugin in"));
}

#[test]
fn validate_plugin_invalid_json() {
    let (_dir, path) = make_plugin_dir("{ not json }");
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid JSON syntax"));
}

#[test]
fn validate_plugin_missing_name() {
    let (_dir, path) = make_plugin_dir(r#"{ "description": "test" }"#);
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("missing required field `name`"));
}

#[test]
fn validate_plugin_invalid_name() {
    let (_dir, path) = make_plugin_dir(r#"{ "name": "My Plugin" }"#);
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not valid kebab-case"));
}

#[test]
fn validate_plugin_bad_version() {
    let (_dir, path) = make_plugin_dir(r#"{ "name": "test", "version": "1.0" }"#);
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .success() // P004 is a warning, not an error
        .stderr(predicate::str::contains("not valid semver"));
}

#[test]
fn validate_plugin_json_format() {
    let (_dir, path) = make_plugin_dir(r#"{ "name": "test" }"#);
    let output = aigent()
        .args([
            "validate-plugin",
            path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let arr = json.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    let diags = arr[0]["diagnostics"].as_array().unwrap();
    // Should have at least P005 (missing description) and P010s (missing recommended fields)
    assert!(diags.iter().any(|d| d["code"] == "P005"));
}

#[test]
fn validate_plugin_defaults_to_current_dir() {
    let dir = tempdir().unwrap();
    write_plugin_file(dir.path(), ".claude-plugin/plugin.json", PLUGIN_MANIFEST);
    aigent()
        .arg("validate-plugin")
        .current_dir(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Plugin validation passed"));
}

#[test]
fn validate_plugin_credential_detection() {
    let (_dir, path) =
        make_plugin_dir(r#"{ "name": "test", "config": { "value": "api_key: 'sk-1234abcd'" } }"#);
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("credential"));
}

#[test]
fn validate_plugin_discovers_hooks() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    write_plugin_file(dir.path(), ".claude-plugin/plugin.json", PLUGIN_MANIFEST);
    write_plugin_file(
        path,
        "hooks/hooks.json",
        r#"{ "hooks": { "BadEvent": [{ "hooks": [{ "type": "command", "command": "echo" }] }] } }"#,
    );
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown event name"));
}

#[test]
fn validate_plugin_discovers_agents() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    write_plugin_file(dir.path(), ".claude-plugin/plugin.json", PLUGIN_MANIFEST);
    let agents_dir = path.join("agents");
    fs::create_dir(&agents_dir).unwrap();
    fs::write(
        agents_dir.join("bad.md"),
        "---\nname: helper\nmodel: gpt-4\ncolor: orange\n---\nShort.\n",
    )
    .unwrap();
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("agents/bad.md"))
        .stderr(predicate::str::contains("`model` is not a known value"));
}

#[test]
fn validate_plugin_discovers_commands() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    write_plugin_file(dir.path(), ".claude-plugin/plugin.json", PLUGIN_MANIFEST);
    let cmds_dir = path.join("commands");
    fs::create_dir(&cmds_dir).unwrap();
    fs::write(cmds_dir.join("empty.md"), "---\nmodel: haiku\n---\n").unwrap();
    aigent()
        .args(["validate-plugin", path.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("commands/empty.md"))
        .stderr(predicate::str::contains("command body is empty"));
}

#[test]
fn validate_plugin_json_includes_all_components() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    write_plugin_file(dir.path(), ".claude-plugin/plugin.json", PLUGIN_MANIFEST);
    write_plugin_file(
        path,
        "hooks/hooks.json",
        r#"{ "hooks": { "PreToolUse": [{ "hooks": [{ "type": "command", "command": "echo" }] }] } }"#,
    );
    let agents_dir = path.join("agents");
    fs::create_dir(&agents_dir).unwrap();
    fs::write(
        agents_dir.join("reviewer.md"),
        "---\nname: code-reviewer\ndescription: Reviews code for quality\nmodel: sonnet\ncolor: blue\n---\nYou review code carefully and provide helpful feedback to improve quality.\n",
    )
    .unwrap();
    let output = aigent()
        .args([
            "validate-plugin",
            path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let arr = json.as_array().unwrap();
    // Should have the manifest, the hooks, and agents/reviewer.md
    assert!(
        arr.len() >= 3,
        "expected at least 3 entries, got {}",
        arr.len()
    );
    let paths: Vec<&str> = arr.iter().map(|e| e["path"].as_str().unwrap()).collect();
    assert!(paths.contains(&".claude-plugin/plugin.json"));
    assert!(paths.contains(&"hooks/hooks.json"));
    assert!(paths.iter().any(|p| p.starts_with("agents/")));
}

#[test]
fn validate_plugin_without_manifest() {
    let dir = tempdir().unwrap();
    write_plugin_file(
        dir.path(),
        "skills/adding-orders/SKILL.md",
        "---\nname: adding-orders\ndescription: Adds orders. Use when adding orders.\nargument-hint: '[file]'\ncontext: fork\n---\nBody.\n",
    );
    aigent()
        .arg("validate-plugin")
        .arg(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("Plugin validation passed"));
}

#[test]
fn validate_plugin_manifest_in_root_warns() {
    let dir = tempdir().unwrap();
    write_plugin_file(dir.path(), "plugin.json", PLUGIN_MANIFEST);
    write_plugin_file(dir.path(), "hooks.json", r#"{ "hooks": {} }"#);
    let (success, codes) = validate_plugin_codes(dir.path());
    assert!(success);
    let expected = [("plugin.json", "P012"), ("hooks.json", "H012")];
    assert_eq!(codes, expected.map(|(p, c)| (p.to_string(), c.to_string())));
    aigent()
        .arg("validate-plugin")
        .arg(dir.path())
        .assert()
        .stderr(predicate::str::contains(".claude-plugin/"));
}

#[test]
fn validate_plugin_accepts_the_manifest_folder() {
    let (_dir, path) = make_plugin_dir(PLUGIN_MANIFEST);
    write_plugin_file(&path, "hooks/hooks.json", "{}");
    let expected = validate_plugin_codes(&path);
    assert_eq!(
        expected.1,
        [("hooks/hooks.json".to_string(), "H002".to_string())]
    );
    assert_eq!(
        validate_plugin_codes(&path.join(".claude-plugin")),
        expected
    );
    aigent()
        .arg("validate-plugin")
        .current_dir(path.join(".claude-plugin"))
        .assert()
        .failure()
        .stderr(predicate::str::contains("hooks/hooks.json"));
}

#[test]
fn validate_plugin_checks_files_that_the_manifest_names() {
    let (_dir, path) = make_plugin_dir(
        r#"{
            "name": "test", "description": "t", "author": "x", "homepage": "x", "license": "MIT",
            "commands": ["./extra/empty.md"],
            "skills": "./extra/skills",
            "hooks": ["./extra/hooks.json", { "OnSave": [] }]
        }"#,
    );
    write_plugin_file(&path, "extra/empty.md", "");
    write_plugin_file(&path, "extra/hooks.json", "{}");
    write_plugin_file(&path, "extra/skills/adding-orders/SKILL.md", "no header");
    let (success, codes) = validate_plugin_codes(&path);
    assert!(!success);
    let expected = [
        (".claude-plugin/plugin.json", "H003"),
        ("extra/hooks.json", "H002"),
        ("extra/empty.md", "K005"),
        ("extra/skills/adding-orders", "E000"),
    ];
    assert_eq!(codes, expected.map(|(p, c)| (p.to_string(), c.to_string())));
}

#[test]
fn validate_plugin_with_one_skill_in_the_root() {
    let dir = tempdir().unwrap();
    write_plugin_file(
        dir.path(),
        "SKILL.md",
        "---\nname: adding-orders\ndescription: Adds orders. Use when adding orders.\n---\nBody.\n",
    );
    let (success, codes) = validate_plugin_codes(dir.path());
    assert!(success);
    assert_eq!(codes, []);
}

#[test]
fn build_output_passes_validate_plugin() {
    let (_parent, skill) = make_skill_dir(
        "adding-orders",
        "---\nname: adding-orders\ndescription: Adds orders. Use when adding orders.\nargument-hint: '[file]'\n---\nBody.\n",
    );
    let output = tempdir().unwrap();
    let plugin = output.path().join("plugin");
    aigent()
        .arg("build")
        .arg(&skill)
        .arg("--output")
        .arg(&plugin)
        .arg("--validate")
        .assert()
        .success();
    assert!(!plugin.join("plugin.json").exists());
    let (success, codes) = validate_plugin_codes(&plugin);
    assert!(success);
    // Only the recommended fields are missing.
    assert!(codes.iter().all(|(_, code)| code == "P010"), "{codes:?}");
}

// ── Scaffolding (#111) ─────────────────────────────────────────────

#[test]
fn init_creates_scaffolding_dirs() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("scaffold-test");
    aigent()
        .args(["init", dir.to_str().unwrap()])
        .assert()
        .success();
    assert!(dir.join("examples").is_dir());
    assert!(dir.join("examples/.gitkeep").exists());
    assert!(dir.join("scripts").is_dir());
    assert!(dir.join("scripts/.gitkeep").exists());
}

#[test]
fn init_minimal_skips_scaffolding_dirs() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("minimal-test");
    aigent()
        .args(["init", dir.to_str().unwrap(), "--minimal"])
        .assert()
        .success();
    assert!(dir.join("SKILL.md").exists());
    assert!(!dir.join("examples").exists());
    assert!(!dir.join("scripts").exists());
}

#[test]
fn new_creates_scaffolding_dirs() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("processing-pdf-files");
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--dir",
            dir.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(dir.join("examples").is_dir());
    assert!(dir.join("scripts").is_dir());
}

#[test]
fn new_minimal_skips_scaffolding_dirs() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("processing-pdf-files");
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--dir",
            dir.to_str().unwrap(),
            "--minimal",
        ])
        .assert()
        .success();
    assert!(dir.join("SKILL.md").exists());
    assert!(!dir.join("examples").exists());
    assert!(!dir.join("scripts").exists());
}

// ── Test runner strength (#104) ────────────────────────────────────

#[test]
fn test_generate_emits_strength() {
    let (_parent, dir) = make_skill_dir(
        "strength-gen",
        "---\nname: strength-gen\ndescription: Processes documents. Use when handling files.\n---\nBody.\n",
    );
    aigent()
        .args(["test", dir.to_str().unwrap(), "--generate"])
        .assert()
        .success();
    let content = fs::read_to_string(dir.join("tests.yml")).unwrap();
    assert!(
        content.contains("strength: strong"),
        "generated fixture should use strength, got:\n{content}"
    );
    assert!(
        !content.contains("min_score"),
        "generated fixture should not use min_score"
    );
}

#[test]
fn test_strength_weak_passes_for_matching_query() {
    let (_parent, dir) = make_skill_dir(
        "strength-weak",
        "---\nname: strength-weak\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
    );
    fs::write(
        dir.join("tests.yml"),
        "queries:\n  - input: \"process PDF files\"\n    should_match: true\n    strength: weak\n",
    )
    .unwrap();
    aigent()
        .args(["test", dir.to_str().unwrap()])
        .assert()
        .success();
}

// ── Eval case validation ────────────────────────────────────────────

const EVAL_SKILL: &str =
    "---\nname: adding-orders\ndescription: Adds up orders. Use when a user asks for a total.\n---\nBody.\n";

/// Copy a fixture's `evals/` folder into `dir`.
fn add_evals(dir: &std::path::Path, fixture: &str) {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/evals");
    copy(&fixtures.join(fixture).join("evals"), &dir.join("evals"));
}

#[test]
fn validate_checks_evals_only_when_asked() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    add_evals(&dir, "t004-unknown-key");
    aigent()
        .args(["validate", dir.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::is_match(OK_LINE).unwrap());
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--evals"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "evals/orders-total/prompt.md: unknown key `max_turn`",
        ));
}

#[test]
fn validate_evals_clean_suite() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    for _ in 0..2 {
        // The first pass has no evals/ folder at all.
        aigent()
            .args(["validate", dir.to_str().unwrap(), "--evals"])
            .assert()
            .success()
            .stderr(predicate::str::is_match(OK_LINE).unwrap());
        add_evals(&dir, "clean");
    }
}

#[test]
fn validate_evals_json_has_the_codes() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    add_evals(&dir, "t013-ignored-key");
    let output = aigent()
        .args(["validate", "--evals", "--format", "json"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "a warning must not fail the run");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let diag = &json[0]["diagnostics"][0];
    assert_eq!(diag["code"], "T013");
    assert_eq!(diag["severity"], "warning");
    assert_eq!(diag["field"], "case.yaml");
    assert_eq!(diag["suggestion"], "Move `max_turns` under `execution:`");
}

#[test]
fn check_always_checks_evals() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    let check = |args: &[&str]| {
        aigent()
            .arg("check")
            .arg(&dir)
            .args(args)
            .assert()
            .try_success()
            .is_ok()
    };
    assert!(check(&[]));
    add_evals(&dir, "t007-no-grader");
    assert!(!check(&[]));
    assert!(!check(&["--no-validate"]));
}

/// The drift job reads `check --recursive --format json`: eval codes are in it.
#[test]
fn check_recursive_json_has_the_eval_codes() {
    let (parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    add_evals(&dir, "t007-no-grader");
    let output = aigent()
        .args(["check", "--recursive", "--format", "json"])
        .arg(parent.path())
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let codes: Vec<&str> = json[0]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["code"].as_str())
        .collect();
    assert!(codes.contains(&"T007"), "{codes:?}");
}

#[test]
fn check_accepts_a_suite_of_another_tool() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    let case = dir.join("evals").join("summarize");
    fs::create_dir_all(&case).unwrap();
    fs::write(case.join("prompt.md"), "Summarize {{text}}\n").unwrap();
    aigent()
        .arg("check")
        .arg(&dir)
        .assert()
        .success()
        .stderr(predicate::str::contains("info: evals: not checked"))
        .stderr(predicate::str::contains("summarize").not());
    aigent()
        .args(["validate", "--evals"])
        .arg(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("evals/summarize: no grader"));
}

#[test]
fn validate_plugin_checks_evals_of_skills_and_plugin() {
    let (_dir, path) = make_plugin_dir(
        r#"{ "name": "my-plugin", "description": "A test plugin", "version": "1.0.0" }"#,
    );
    let skill = path.join("skills").join("adding-orders");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), EVAL_SKILL).unwrap();
    add_evals(&skill, "t019-regex");
    add_evals(&path, "t005-empty-prompt");
    let output = aigent()
        .args(["validate-plugin", "--format", "json"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let codes = |label: &str| -> Vec<&str> {
        json.as_array()
            .unwrap()
            .iter()
            .filter(|e| e["path"] == label)
            .flat_map(|e| e["diagnostics"].as_array().unwrap())
            .filter_map(|d| d["code"].as_str())
            .filter(|c| c.starts_with('T'))
            .collect()
    };
    assert_eq!(codes("skills/adding-orders"), ["T019"]);
    assert_eq!(codes("<evals>"), ["T005"]);
}

#[test]
fn validate_fixes_evals_only_when_asked() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    add_evals(&dir, "t010-files-not-staged");
    let case = dir.join("evals/orders-total");
    let validate = |args: &[&str]| {
        aigent()
            .arg("validate")
            .arg(&dir)
            .args(args)
            .assert()
            .success()
    };
    validate(&["--apply-fixes"]);
    validate(&["--evals"]).stderr(predicate::str::contains("evals/orders-total/files: "));
    assert!(!case.join("case.yaml").exists() && !case.join("place-files.sh").exists());

    validate(&["--evals", "--apply-fixes"]).stderr(
        predicate::str::contains("Applied 2 fix(es) to eval cases in ")
            .and(predicate::str::contains(
                "  evals/orders-total/place-files.sh: added",
            ))
            .and(predicate::str::contains("evals/orders-total/files: ").not()),
    );
    assert!(case.join("case.yaml").exists() && case.join("place-files.sh").exists());
    validate(&["--evals", "--apply-fixes"]).stderr(predicate::str::is_match(OK_LINE).unwrap());
}

#[test]
fn check_fixes_the_evals_that_it_checks() {
    for extra in [&[][..], &["--no-validate"]] {
        let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
        add_evals(&dir, "t006-unquoted-version");
        let check = |args: &[&str]| aigent().arg("check").arg(&dir).args(args).assert();
        check(extra).failure();
        check(&[&["--apply-fixes"], extra].concat())
            .success()
            .stderr(predicate::str::contains(
                "evals/orders-total/case.yaml: quoted `schema_version`",
            ));
        check(extra).success();
    }
}

#[test]
fn apply_fixes_leaves_a_suite_of_another_tool_alone() {
    let (_parent, dir) = make_skill_dir("adding-orders", EVAL_SKILL);
    let case = dir.join("evals").join("summarize");
    fs::create_dir_all(case.join("files")).unwrap();
    fs::write(case.join("prompt.md"), "Summarize {{text}}\n").unwrap();
    fs::write(case.join("files").join("a.txt"), "x\n").unwrap();
    let run = |args: &[&str]| aigent().args(args).arg(&dir).assert();
    let note = "note: evals: left alone, because it does not look like a suite for";
    run(&["check", "--apply-fixes"])
        .success()
        .stderr(predicate::str::contains(note));
    run(&["validate", "--evals", "--apply-fixes"])
        .failure()
        .stderr(predicate::str::contains(note).and(predicate::str::contains("Applied").not()));
    assert_eq!(fs::read_dir(&case).unwrap().count(), 2);
}

// ── Trigger eval sets (#186) ───────────────────────────────────────

/// Copy the trigger-evals fixture skill into a temp dir. Returns the skill
/// directory and the eval set's path.
fn trigger_eval_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/trigger-evals/extracting-pdf-text");
    let skill = fs::read_to_string(fixture.join("SKILL.md")).unwrap();
    let (parent, dir) = make_skill_dir("extracting-pdf-text", &skill);
    (parent, dir, fixture.join("eval-set.json"))
}

fn read_json(path: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn test_eval_set_runs_every_query() {
    let (_parent, dir, set) = trigger_eval_fixture();
    let output = aigent()
        .arg("test")
        .arg(&dir)
        .arg("--eval-set")
        .arg(&set)
        .args(["--format", "json"])
        .output()
        .unwrap();
    // The fixture has queries the lexical probe gets wrong.
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let results = json["results"].as_array().unwrap();
    let entries = read_json(&set);
    let entries = entries.as_array().unwrap();
    assert_eq!(results.len(), entries.len());
    for (result, entry) in results.iter().zip(entries) {
        assert_eq!(result["input"], entry["query"]);
        assert_eq!(result["should_match"], entry["should_trigger"]);
    }
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn test_eval_set_reports_bad_shape() {
    let (parent, dir, _) = trigger_eval_fixture();
    let set = parent.path().join("bad.json");
    fs::write(&set, r#"[{"input": "a", "should_match": true}]"#).unwrap();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--eval-set")
        .arg(&set)
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid eval set"));
}

#[test]
fn test_import_then_export_round_trips_eval_set() {
    let (parent, dir, set) = trigger_eval_fixture();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--import")
        .arg(&set)
        .assert()
        .success()
        .stderr(predicate::str::contains("Created"))
        .stderr(predicate::str::contains("8 added"));
    let exported = parent.path().join("exported.json");
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--export")
        .arg(&exported)
        .assert()
        .success()
        .stderr(predicate::str::contains("Exported 8 queries"))
        .stderr(predicate::str::contains("warning").not());
    assert_eq!(read_json(&exported), read_json(&set));
    // A second import finds nothing new.
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--import")
        .arg(&exported)
        .assert()
        .success()
        .stderr(predicate::str::contains("0 added, 8 already present"));
}

#[test]
fn test_import_keeps_existing_text_and_reports_conflict() {
    let (_parent, dir, set) = trigger_eval_fixture();
    let original = "# mine\nqueries:\n  - input: \"convert this Markdown text to a PDF\" # disputed\n    should_match: true\n    strength: weak\n";
    fs::write(dir.join("tests.yml"), original).unwrap();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--import")
        .arg(&set)
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "conflict on \"convert this Markdown text to a PDF\": kept should_match: true",
        ))
        .stderr(predicate::str::contains("rewritten").not())
        .stderr(predicate::str::contains("7 added"));
    let content = fs::read_to_string(dir.join("tests.yml")).unwrap();
    assert!(content.starts_with(original), "{content}");
}

#[test]
fn test_import_warns_when_comments_are_lost() {
    let (_parent, dir, set) = trigger_eval_fixture();
    fs::write(dir.join("tests.yml"), "# mine\nqueries: []\n").unwrap();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--import")
        .arg(&set)
        .assert()
        .success()
        .stderr(predicate::str::contains("was rewritten"));
}

#[test]
fn test_export_names_dropped_constraints() {
    let (parent, dir, _) = trigger_eval_fixture();
    fs::write(
        dir.join("tests.yml"),
        "queries:\n- input: both\n  should_match: true\n  min_score: 0.5\n  strength: weak\n- input: plain\n  should_match: false\n",
    )
    .unwrap();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--export")
        .arg(parent.path().join("out.json"))
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "dropped min_score and strength of \"both\"",
        ))
        .stderr(predicate::str::contains("plain").not());
}

#[test]
fn test_export_overwrites_only_with_force() {
    let (parent, dir, _) = trigger_eval_fixture();
    fs::write(
        dir.join("tests.yml"),
        "queries:\n- input: a\n  should_match: true\n",
    )
    .unwrap();
    let out = parent.path().join("out.json");
    fs::write(&out, "keep").unwrap();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--export")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"))
        .stderr(predicate::str::contains("--force"));
    assert_eq!(fs::read_to_string(&out).unwrap(), "keep");
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--export")
        .arg(&out)
        .arg("--force")
        .assert()
        .success();
    assert_eq!(
        read_json(&out),
        serde_json::json!([{"query": "a", "should_trigger": true}])
    );
}

#[test]
fn test_modes_are_mutually_exclusive() {
    let modes: [&[&str]; 4] = [
        &["--generate"],
        &["--eval-set", "x.json"],
        &["--import", "x.json"],
        &["--export", "x.json"],
    ];
    for (i, a) in modes.iter().enumerate() {
        for b in &modes[i + 1..] {
            aigent()
                .arg("test")
                .args(*a)
                .args(*b)
                .assert()
                .code(2)
                .stderr(predicate::str::contains("cannot be used with"));
        }
    }
    aigent()
        .args(["test", "--force"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--export"));
}

#[test]
fn test_eval_set_modes_take_one_skill() {
    let (parent, dir, set) = trigger_eval_fixture();
    // A second skill: the same folder given twice counts once.
    let other = parent.path().join("other-skill");
    fs::create_dir(&other).unwrap();
    fs::write(
        other.join("SKILL.md"),
        "---\nname: other-skill\ndescription: Does other things\n---\n",
    )
    .unwrap();
    for flag in ["--eval-set", "--import", "--export"] {
        aigent()
            .arg("test")
            .args([&dir, &other])
            .arg(flag)
            .arg(&set)
            .current_dir(parent.path())
            .assert()
            .failure()
            .stderr(predicate::str::contains("exactly one skill"));
    }
    assert!(!dir.join("tests.yml").exists());
}

// ── Lexical-unreliable queries (#187) ──────────────────────────────

#[test]
fn test_flags_near_misses_and_paraphrases_as_lexical_unreliable() {
    let (_parent, dir, set) = trigger_eval_fixture();
    let output = aigent()
        .arg("test")
        .arg(&dir)
        .arg("--eval-set")
        .arg(&set)
        .args(["--format", "json"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let flagged: Vec<&str> = json["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|result| result["lexical_unreliable"].as_bool().unwrap())
        .map(|result| result["input"].as_str().unwrap())
        .collect();
    assert_eq!(
        flagged,
        [
            // Paraphrases: the skill is wanted, but no words overlap.
            "my landlord sent the lease as a scan, can you get me something i can edit?",
            "here's what I need:\n- copy the wording of the brochure\n- keep the headings\n\nit's only two pages",
            // Near-misses: the words overlap, but another tool is wanted.
            "merge these three PDF files into one, don't touch the text",
            "convert this Markdown text to a PDF",
            "extract the text columns from users.csv into a table",
        ]
    );
}

#[test]
fn test_text_output_marks_lexical_unreliable_and_hints() {
    let (_parent, dir, set) = trigger_eval_fixture();
    aigent()
        .arg("test")
        .arg(&dir)
        .arg("--eval-set")
        .arg(&set)
        .assert()
        .code(1)
        .stderr(predicate::str::is_match(
            r#"\[FAIL\] "convert this Markdown text to a PDF" \(score: [0-9.]+\) \[lexical-unreliable\]"#,
        ).unwrap())
        .stderr(predicate::str::is_match(
            r#""extract the text from report.pdf" \(score: [0-9.]+\)\r?\n"#,
        ).unwrap())
        .stderr(predicate::str::contains(
            "5 lexical-unreliable: word overlap cannot judge these queries; --engine claude asks the model (costs money or plan usage)",
        ));
}

// ── test --generate --llm ───────────────────────────────────────────

const LLM_SKILL: &str =
    "---\nname: llm-gen\ndescription: Processes documents. Use when handling files.\n---\nBody.\n";

/// `aigent test --generate --llm` with every provider variable cleared.
fn llm_cmd(dir: &std::path::Path) -> Command {
    let mut cmd = aigent_without_provider();
    cmd.args(["test", dir.to_str().unwrap(), "--generate", "--llm"]);
    cmd
}

/// `aigent` with every provider variable cleared.
fn aigent_without_provider() -> Command {
    let mut cmd = aigent();
    for var in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_MODEL",
        "OPENAI_API_KEY",
        "OPENAI_API_BASE",
        "OPENAI_BASE_URL",
        "OPENAI_MODEL",
        "GOOGLE_API_KEY",
        "GOOGLE_MODEL",
        "OLLAMA_HOST",
        "OLLAMA_MODEL",
    ] {
        cmd.env_remove(var);
    }
    cmd
}

/// Read one HTTP request: the headers, then `Content-Length` bytes.
fn read_http_request(stream: &mut std::net::TcpStream) -> Vec<u8> {
    use std::io::Read;
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        data.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&data).to_string();
        if let Some(pos) = text.find("\r\n\r\n") {
            let len = text[..pos]
                .lines()
                .find_map(|l| {
                    l.to_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            if data.len() >= pos + 4 + len {
                break;
            }
        }
        if n == 0 {
            break;
        }
    }
    data
}

/// Serve the given Ollama replies, one per request, on localhost.
///
/// Returns the base URL and a counter of the requests that arrived.
fn stub_ollama_replies(
    replies: &[&str],
) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let replies: Vec<String> = replies.iter().map(|r| r.to_string()).collect();
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = read_http_request(&mut stream);
            counter.fetch_add(1, Ordering::SeqCst);
            let body = serde_json::json!({ "response": reply }).to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        }
    });
    (url, calls)
}

/// Serve one canned Ollama reply on localhost; returns the base URL.
fn stub_ollama(reply: String) -> String {
    stub_ollama_seeing(reply, |_| {})
}

/// Like [`stub_ollama`]; `seen` gets the raw request before the reply is sent.
fn stub_ollama_seeing(reply: String, seen: impl FnOnce(&str) + Send + 'static) -> String {
    let body = serde_json::json!({ "response": reply }).to_string();
    stub_http(200, body, seen)
}

/// Serve one HTTP reply with this status and JSON body on localhost; returns the base URL.
fn stub_http(status: u16, body: String, seen: impl FnOnce(&str) + Send + 'static) -> String {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let data = read_http_request(&mut stream);
            seen(&String::from_utf8_lossy(&data));
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Stub\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        }
    });
    url
}

fn llm_answer(t: usize, m: usize) -> String {
    let list = |p: &str, n: usize| {
        (0..n)
            .map(|i| format!("\"{p} {i}\""))
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "```json\n{{\"should_trigger\":[{}],\"near_miss\":[{}]}}\n```",
        list("merge the pdf", t),
        list("convert the docx", m)
    )
}

#[test]
fn llm_requires_generate() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    aigent()
        .args(["test", dir.to_str().unwrap(), "--llm"])
        .assert()
        .failure();
}

#[test]
fn llm_without_provider_fails_and_writes_nothing() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    llm_cmd(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("needs an LLM provider"));
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn llm_generate_writes_a_reviewable_fixture() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let url = stub_ollama(llm_answer(9, 8));
    llm_cmd(&dir)
        .env("OLLAMA_HOST", url)
        .env("OLLAMA_MODEL", "stub-model")
        .assert()
        .success()
        .stderr(predicate::str::contains("Ollama, model stub-model"))
        .stderr(predicate::str::contains("Generated"));
    let content = fs::read_to_string(dir.join("tests.yml")).unwrap();
    assert!(content.contains("drafted by a model"));
    assert!(!content.contains("strength"));
    assert!(!content.contains("min_score"));
    assert_eq!(content.matches("should_match: true").count(), 9);
    assert_eq!(content.matches("should_match: false").count(), 8);
}

#[test]
fn llm_generate_refuses_a_short_answer_and_writes_nothing() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let url = stub_ollama(llm_answer(9, 3));
    llm_cmd(&dir)
        .env("OLLAMA_HOST", url)
        .assert()
        .failure()
        .stderr(predicate::str::contains("near-miss"));
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn llm_generate_accepts_ollama_host_without_a_scheme() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let url = stub_ollama(llm_answer(9, 8));
    // Ollama's own form of the variable: `host:port`.
    llm_cmd(&dir)
        .env("OLLAMA_HOST", url.trim_start_matches("http://"))
        .assert()
        .success()
        .stderr(predicate::str::contains("Generated"));
    assert!(dir.join("tests.yml").exists());
}

#[test]
fn llm_generate_refuses_a_reply_cut_off_at_the_token_limit() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let body = serde_json::json!({
        "response": llm_answer(9, 8),
        "done": true,
        "done_reason": "length"
    });
    llm_cmd(&dir)
        .env("OLLAMA_HOST", stub_http(200, body.to_string(), |_| {}))
        .assert()
        .failure()
        .stderr(predicate::str::contains("cut off"));
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn llm_generate_shows_the_reason_the_provider_gives_for_an_error() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let body = serde_json::json!({ "error": "model 'stub-model' not found\u{1b}[2J" });
    llm_cmd(&dir)
        .env("OLLAMA_HOST", stub_http(404, body.to_string(), |_| {}))
        .assert()
        .failure()
        .stderr(predicate::str::contains("HTTP 404"))
        .stderr(predicate::str::contains("model 'stub-model' not found"))
        .stderr(predicate::str::contains("\u{1b}").not());
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn llm_generate_with_unreachable_provider_fails() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    llm_cmd(&dir)
        .env("OLLAMA_HOST", "http://127.0.0.1:1")
        .assert()
        .failure()
        .stderr(predicate::str::contains("nothing was written"));
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn llm_generate_keeps_a_tests_yml_created_during_the_call() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let path = dir.join("tests.yml");
    let host = stub_ollama_seeing(llm_answer(9, 8), move |_| {
        fs::write(&path, "mine").unwrap();
    });
    llm_cmd(&dir)
        .env("OLLAMA_HOST", host)
        .assert()
        .success()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(fs::read_to_string(dir.join("tests.yml")).unwrap(), "mine");
}

#[test]
fn llm_generate_keeps_an_existing_tests_yml() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    fs::write(dir.join("tests.yml"), "queries: []\n").unwrap();
    // The provider is never called, so an unreachable one is fine.
    llm_cmd(&dir)
        .env("OLLAMA_HOST", "http://127.0.0.1:1")
        .assert()
        .success()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(
        fs::read_to_string(dir.join("tests.yml")).unwrap(),
        "queries: []\n"
    );
}

// ── global --no-llm ─────────────────────────────────────────────────

/// `aigent` with every provider variable cleared, then `OLLAMA_HOST` set to a closed port.
fn aigent_with_dead_ollama() -> Command {
    let mut cmd = aigent();
    for var in [
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "GOOGLE_API_KEY",
        "OLLAMA_HOST",
    ] {
        cmd.env_remove(var);
    }
    // Port 9 (discard) is closed on test machines; the call fails fast.
    cmd.env("OLLAMA_HOST", "http://127.0.0.1:9");
    cmd
}

#[test]
fn global_no_llm_before_subcommand_skips_the_provider() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-pdf-files");
    aigent_with_dead_ollama()
        .args(["--no-llm", "new", "Process PDF files", "--dir"])
        .arg(&dir)
        .assert()
        .success()
        .stderr(predicate::str::contains("LLM").not());
    assert!(dir.join("SKILL.md").exists());
}

#[test]
fn new_without_no_llm_still_uses_the_provider() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-pdf-files");
    aigent_with_dead_ollama()
        .args(["new", "Process PDF files", "--dir"])
        .arg(&dir)
        .assert()
        .success()
        // The name is the folder's, so the first call is the one for the description.
        .stderr(predicate::str::contains(
            "LLM description generation failed",
        ));
}

#[test]
fn new_no_llm_after_subcommand_is_an_error_naming_the_new_place() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("processing-pdf-files");
    aigent()
        .args(["new", "Process PDF files", "--no-llm", "--dir"])
        .arg(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("aigent --no-llm new"));
    assert!(!dir.exists());
}

#[test]
fn no_llm_after_other_subcommands_is_rejected() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--no-llm"])
        .assert()
        .failure();
}

#[test]
fn no_llm_is_accepted_and_ignored_by_deterministic_commands() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let d = dir.to_str().unwrap();
    for sub in [["validate", d], ["score", d], ["check", d]] {
        let plain = aigent().args(sub).output().unwrap();
        let with = aigent().arg("--no-llm").args(sub).output().unwrap();
        assert_eq!(plain.status.code(), with.status.code(), "{sub:?}");
        assert_eq!(plain.stdout, with.stdout, "{sub:?}");
    }
}

#[test]
fn no_llm_contradicts_test_generate_llm() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    aigent()
        .args([
            "--no-llm",
            "test",
            dir.to_str().unwrap(),
            "--generate",
            "--llm",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("contradict"));
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn no_llm_with_plain_test_generate_stays_deterministic() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    aigent_with_dead_ollama()
        .args(["--no-llm", "test", dir.to_str().unwrap(), "--generate"])
        .assert()
        .success();
    assert!(dir.join("tests.yml").exists());
}

#[test]
fn help_describes_no_llm_as_the_configured_provider_switch() {
    aigent()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--no-llm"))
        .stdout(predicate::str::contains("configured LLM provider"));
}

// ── upgrade --llm and --rules ───────────────────────────────────────

const UPGRADE_SKILL: &str = "---\n# keep me\nname: reading-pdfs\ndescription: Reads PDF files # why\nlicense:   'MIT'\ncompatibility: claude-code\n---\n# Reading  \n\n\ndescription: not this one\n";
const BETTER: &str = "Extracts text from PDF files. Use when a PDF must be read or searched.";

/// `aigent upgrade --llm` with every provider variable cleared.
fn upgrade_llm(dir: &std::path::Path) -> Command {
    let mut cmd = aigent_without_provider();
    cmd.args(["upgrade", dir.to_str().unwrap(), "--llm"]);
    cmd
}

/// An answer for all rules with the given description and no other problem.
fn description_answer(proposed: &str) -> String {
    serde_json::json!({
        "description": {"reason": "It says nothing about when to use it.", "proposed": proposed},
        "mismatch": null, "examples": null, "structure": null,
    })
    .to_string()
}

const NOTHING: &str = r#"{"description":null,"mismatch":null,"examples":null,"structure":null}"#;

fn skill_text(dir: &std::path::Path) -> String {
    fs::read_to_string(dir.join("SKILL.md")).unwrap()
}

#[test]
fn upgrade_llm_previews_a_diff_and_changes_nothing() {
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    upgrade_llm(&dir)
        .env("OLLAMA_HOST", stub_ollama(description_answer(BETTER)))
        .env("OLLAMA_MODEL", "stub-model")
        .assert()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("Ollama, model stub-model"))
        .stderr(predicate::str::contains("is sent to it"))
        .stderr(predicate::str::contains("[fix] U004: It says nothing"))
        .stderr(predicate::str::contains(
            "-description: Reads PDF files # why",
        ))
        .stderr(predicate::str::contains(format!(
            "+description: {BETTER} # why"
        )))
        .stderr(predicate::str::contains("--apply to apply 1 fix(es)"));
    assert_eq!(skill_text(&dir), UPGRADE_SKILL);
}

#[test]
fn upgrade_llm_apply_changes_only_the_description() {
    for content in [
        UPGRADE_SKILL.to_string(),
        UPGRADE_SKILL.replace('\n', "\r\n"),
    ] {
        let (_parent, dir) = make_skill_dir("reading-pdfs", &content);
        upgrade_llm(&dir)
            .arg("--apply")
            .env("OLLAMA_HOST", stub_ollama(description_answer(BETTER)))
            .assert()
            .success()
            .stderr(predicate::str::contains("Applied upgrades"))
            .stderr(predicate::str::contains("[info] U002").not());
        assert_eq!(skill_text(&dir), content.replace("Reads PDF files", BETTER));
    }
}

#[test]
fn upgrade_llm_apply_also_applies_the_heuristic_fix_in_one_write() {
    let content = UPGRADE_SKILL.replace("compatibility: claude-code\n", "");
    let (_parent, dir) = make_skill_dir("reading-pdfs", &content);
    upgrade_llm(&dir)
        .arg("--apply")
        .env("OLLAMA_HOST", stub_ollama(description_answer(BETTER)))
        .assert()
        .success();
    assert_eq!(
        skill_text(&dir),
        UPGRADE_SKILL.replace("Reads PDF files", BETTER)
    );
}

#[test]
fn upgrade_llm_with_nothing_to_improve_succeeds() {
    let content = UPGRADE_SKILL.replace("Reads PDF files", BETTER);
    let (_parent, dir) = make_skill_dir("reading-pdfs", &content);
    upgrade_llm(&dir)
        .arg("--apply")
        .env("OLLAMA_HOST", stub_ollama(NOTHING.to_string()))
        .assert()
        .success()
        .stderr(predicate::str::contains("No upgrade suggestions"));
    assert_eq!(skill_text(&dir), content);
}

#[test]
fn upgrade_llm_failures_write_nothing_even_with_full_and_apply() {
    // --full has an uppercase name to fix, and U001 applies too.
    let content = "---\nname: Reading-PDFs\ndescription: Reads PDF files\n---\nBody.\n";
    let (_parent, dir) = make_skill_dir("reading-pdfs", content);
    let run = |host: Option<String>| {
        let mut cmd = upgrade_llm(&dir);
        cmd.args(["--full", "--apply"]);
        if let Some(host) = host {
            cmd.env("OLLAMA_HOST", host);
        }
        let assert = cmd.assert().failure().stdout("");
        assert_eq!(skill_text(&dir), content);
        String::from_utf8_lossy(&assert.get_output().stderr).to_string()
    };
    assert!(run(None).contains("needs an LLM provider"));
    let failed_call = run(Some("http://127.0.0.1:1".to_string()));
    assert!(failed_call.contains("request failed"), "{failed_call}");
    assert!(failed_call.contains("nothing was written"));
    let unusable = run(Some(stub_ollama("Looks good to me!".to_string())));
    assert!(unusable.contains("not usable"), "{unusable}");

    // The same run with a usable answer makes all three changes.
    upgrade_llm(&dir)
        .args(["--full", "--apply"])
        .env("OLLAMA_HOST", stub_ollama(description_answer(BETTER)))
        .assert()
        .success()
        .stderr(predicate::str::contains("[full] Applied 1"));
    assert_eq!(
        skill_text(&dir),
        format!("---\nname: reading-pdfs\ndescription: {BETTER}\ncompatibility: claude-code\n---\nBody.\n")
    );
}

#[test]
fn upgrade_llm_full_reports_what_is_left_after_the_new_description() {
    let long = "Reads PDF files ".repeat(80);
    let content = UPGRADE_SKILL.replace("Reads PDF files", long.trim_end());
    let (_parent, dir) = make_skill_dir("reading-pdfs", &content);
    let run = |apply: bool| {
        let mut cmd = upgrade_llm(&dir);
        cmd.arg("--full").args(apply.then_some("--apply"));
        cmd.env("OLLAMA_HOST", stub_ollama(description_answer(BETTER)));
        cmd.assert()
    };
    run(false).code(1).stderr(predicate::str::contains(
        "[full] error: description exceeds",
    ));
    run(true)
        .success()
        .stderr(predicate::str::contains("[full] error").not());
    assert_eq!(
        skill_text(&dir),
        UPGRADE_SKILL.replace("Reads PDF files", BETTER)
    );
}

#[test]
fn upgrade_llm_discards_a_bad_description() {
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    upgrade_llm(&dir)
        .args(["--apply", "--rules", "U004"])
        .env(
            "OLLAMA_HOST",
            stub_ollama(
                r#"{"description":{"reason":"a","proposed":"I read <b>PDFs</b>"}}"#.to_string(),
            ),
        )
        .assert()
        .success()
        .stderr(predicate::str::contains("was discarded"))
        .stderr(predicate::str::contains("XML"));
    assert_eq!(skill_text(&dir), UPGRADE_SKILL);
}

#[test]
fn upgrade_llm_does_not_overwrite_a_file_edited_meanwhile() {
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    let path = dir.join("SKILL.md");
    let host = stub_ollama_seeing(description_answer(BETTER), move |_| {
        fs::write(&path, "edited").unwrap();
    });
    upgrade_llm(&dir)
        .arg("--apply")
        .env("OLLAMA_HOST", host)
        .assert()
        .failure()
        .stderr(predicate::str::contains("changed while"));
    assert_eq!(skill_text(&dir), "edited");
}

#[test]
fn upgrade_llm_says_when_the_text_is_cut() {
    let content = format!("{UPGRADE_SKILL}{}END", "x".repeat(40_000));
    let (_parent, dir) = make_skill_dir("reading-pdfs", &content);
    let (tx, rx) = std::sync::mpsc::channel();
    let host = stub_ollama_seeing(NOTHING.to_string(), move |request| {
        tx.send(request.to_string()).unwrap();
    });
    upgrade_llm(&dir)
        .env("OLLAMA_HOST", host)
        .assert()
        .stderr(predicate::str::contains("the text is cut"));
    let request = rx.recv().unwrap();
    assert!(request.contains("The text is cut after"));
    assert!(!request.contains("xEND"));
}

#[test]
fn upgrade_llm_json_has_the_proposals() {
    let answer = serde_json::json!({
        "description": {"reason": "Vague.", "proposed": BETTER},
        "mismatch": {"reason": "The body says \u{1b}[31mmore."},
        "examples": {"reason": "None.", "example": "Input: a.pdf"},
        "structure": {"reason": "Long.", "split": [
            {"file": "references/forms.md", "content": "Forms"}
        ]},
    });
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    let output = upgrade_llm(&dir)
        .args(["--format", "json", "--rules", "u004,U005,U006,U007"])
        .env("OLLAMA_HOST", stub_ollama(answer.to_string()))
        .env("OLLAMA_MODEL", "stub-model")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "applied": false,
            "llm": {
                "provider": "Ollama, model stub-model",
                "text_cut": false,
                "discarded_description": null,
            },
            "suggestions": [
                {"code": "U004", "kind": "fix", "message": "Vague.", "proposed": BETTER},
                {"code": "U005", "kind": "info", "message": "The body says [31mmore."},
                {"code": "U006", "kind": "info", "message": "None.", "example": "Input: a.pdf"},
                {"code": "U007", "kind": "info", "message": "Long.", "split": [
                    {"file": "references/forms.md", "content": "Forms"}
                ]},
            ],
        })
    );
}

#[test]
fn upgrade_llm_info_suggestions_exit_zero_and_are_never_applied() {
    let answer = r#"{"examples":{"reason":"None.","example":"Input: a.pdf\nOutput: text"},"structure":{"reason":"Long.","split":[{"file":"references/forms.md","content":"Forms"}]}}"#;
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    upgrade_llm(&dir)
        .args(["--apply", "--rules", "U006,U007"])
        .env("OLLAMA_HOST", stub_ollama(answer.to_string()))
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "    Input: a.pdf\n    Output: text",
        ))
        .stderr(predicate::str::contains("references/forms.md: Forms"))
        .stderr(predicate::str::contains("Applied").not());
    assert_eq!(skill_text(&dir), UPGRADE_SKILL);
    assert!(!dir.join("references").exists());
}

#[test]
fn upgrade_llm_contradicts_no_llm() {
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    aigent_with_dead_ollama()
        .args(["--no-llm", "upgrade", dir.to_str().unwrap(), "--llm"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("contradict each other"));
}

#[test]
fn upgrade_rules_select_heuristic_rules() {
    let content = "---\nname: reading-pdfs\ndescription: Reads PDF files\n---\nBody.\n";
    let (_parent, dir) = make_skill_dir("reading-pdfs", content);
    let upgrade = |args: &[&str]| {
        let mut cmd = aigent_with_dead_ollama();
        cmd.args(["upgrade", dir.to_str().unwrap()]).args(args);
        cmd.assert()
    };
    // Without U001 there is nothing to apply.
    upgrade(&["--rules", "U002,U003", "--apply"])
        .success()
        .stderr(predicate::str::contains("[info] U002"))
        .stderr(predicate::str::contains("U001").not());
    assert_eq!(skill_text(&dir), content);
    upgrade(&["--rules", "U003"])
        .success()
        .stderr(predicate::str::contains("from the selected rules"));
    upgrade(&["--rules", "U009"])
        .code(2)
        .stderr(predicate::str::contains("U007"));
    upgrade(&["--rules", "U004"])
        .code(1)
        .stderr(predicate::str::contains("rule U004 needs --llm"));
    upgrade(&["--rules", "U001", "--llm"])
        .code(1)
        .stderr(predicate::str::contains("needs at least one"));
    upgrade(&["--rules", "u001", "--apply"])
        .success()
        .stderr(predicate::str::contains("U002").not());
    assert!(skill_text(&dir).contains("compatibility: claude-code"));
}

#[test]
fn upgrade_without_llm_never_calls_the_provider() {
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    let run = |mut cmd: Command| {
        let out = cmd
            .args(["upgrade", dir.to_str().unwrap()])
            .output()
            .unwrap();
        (out.status.code(), out.stdout, out.stderr)
    };
    assert_eq!(
        run(aigent_with_dead_ollama()),
        run(aigent_without_provider())
    );
}

// ── Costly YAML (#222) ──────────────────────────────────────────────

#[test]
fn deeply_nested_yaml_is_reported_not_parsed() {
    let deep = "[".repeat(300_000);
    let (_parent, dir) = make_skill_dir(
        "deep-skill",
        &format!("---\nname: deep-skill\ndescription: {deep}\n---\nBody.\n"),
    );
    for command in ["validate", "check", "score"] {
        aigent().arg(command).arg(&dir).assert().failure();
    }
    let output = aigent()
        .args(["validate", "--format", "json"])
        .arg(&dir)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json[0]["diagnostics"][0]["code"], "E000");

    let (_dir, plugin) = make_plugin_dir(r#"{ "name": "my-plugin" }"#);
    for (folder, code) in [("agents", "A001"), ("commands", "K001")] {
        fs::create_dir(plugin.join(folder)).unwrap();
        let text = format!("---\ndescription: {deep}\n---\nBody.\n");
        fs::write(plugin.join(folder).join("deep.md"), text).unwrap();
        aigent()
            .args(["validate-plugin", "--format", "json"])
            .arg(&plugin)
            .assert()
            .failure()
            .stdout(predicate::str::contains(code))
            .stdout(
                predicate::str::contains("too many brackets")
                    .or(predicate::str::contains("larger than 256 KiB")),
            );
    }

    let (_parent, dir) = make_skill_dir("good-skill", EVAL_SKILL);
    fs::write(dir.join("tests.yml"), format!("queries: {deep}\n")).unwrap();
    aigent()
        .arg("test")
        .arg(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("too many brackets"));
}

// ── Query text in output (#240) ─────────────────────────────────────

#[test]
fn query_text_cannot_fake_output_lines() {
    let (_parent, dir) = make_skill_dir(
        "escape-skill",
        "---\nname: escape-skill\ndescription: Reads PDF files. Use when reading a PDF.\n---\nBody.\n",
    );
    let query = "unrelated\n[PASS] \"fake\" (score: 1.00)\u{1b}[2K";
    let entry = |should_trigger: bool| {
        serde_json::json!([{"query": query, "should_trigger": should_trigger}]).to_string()
    };
    let set = dir.join("set.json");
    fs::write(&set, entry(true)).unwrap();
    let clean = |output: std::process::Output| {
        let text = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
        assert!(text.contains(r"unrelated\n[PASS]"), "{text}");
        assert!(!text.contains("\n[PASS]"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text:?}");
    };
    let run = |args: &[&str]| {
        let output = aigent().arg(args[0]).arg(&dir).args(&args[1..]).output();
        output.unwrap()
    };
    let set = set.to_str().unwrap();
    clean(run(&["test", "--eval-set", set]));
    clean(run(&["probe", "--query", query]));

    // A conflict on import, and a dropped constraint on export.
    let input = serde_json::to_string(query).unwrap();
    let fixture = format!("queries:\n- input: {input}\n  should_match: false\n  min_score: 0.5\n");
    fs::write(dir.join("tests.yml"), fixture).unwrap();
    clean(run(&["test", "--import", set]));
    clean(run(&[
        "test",
        "--export",
        dir.join("out.json").to_str().unwrap(),
    ]));
}

// ── Text from a model's reply ───────────────────────────────────────

/// ESC sequences that set the window title, clear the screen and print a fake result.
const REPLY_ESCAPES: &str =
    "\u{1b}]0;owned\u{7}\u{1b}[2J\u{1b}[1;32mNo upgrade suggestions\u{1b}[0m";

/// Asserts that no control character but a line break or a tab is in the output, and returns
/// stderr.
fn assert_no_controls(output: &std::process::Output) -> String {
    let text =
        String::from_utf8_lossy(&[&output.stdout[..], &output.stderr[..]].concat()).into_owned();
    assert!(
        !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'),
        "{text:?}"
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn upgrade_llm_escapes_a_key_the_reply_made_up() {
    let (_parent, dir) = make_skill_dir("reading-pdfs", UPGRADE_SKILL);
    let answer = serde_json::json!({ REPLY_ESCAPES: 1 }).to_string();
    let output = upgrade_llm(&dir)
        .env("OLLAMA_HOST", stub_ollama(answer))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = assert_no_controls(&output);
    assert!(stderr.contains("nothing was written"), "{stderr}");
}

#[test]
fn upgrade_llm_escapes_the_diff_and_the_suggestions() {
    // The first lines of the body are in the diff, next to the description.
    let content = format!(
        "---\nname: reading-pdfs\ndescription: Reads PDF files\n---\n# Reading{REPLY_ESCAPES}\n\tindented\n"
    );
    let (_parent, dir) = make_skill_dir("reading-pdfs", &content);
    let answer = serde_json::json!({
        "description": {"reason": format!("Vague.{REPLY_ESCAPES}"), "proposed": BETTER},
        "mismatch": {"reason": format!("More.{REPLY_ESCAPES}")},
        "examples": {"reason": "None.", "example": format!("Input: a.pdf\n{REPLY_ESCAPES}")},
        "structure": null,
    });
    let output = upgrade_llm(&dir)
        .env("OLLAMA_HOST", stub_ollama(answer.to_string()))
        .output()
        .unwrap();
    let stderr = assert_no_controls(&output);
    assert!(stderr.contains("+description:"), "{stderr}");
    assert!(stderr.contains(r"# Reading\u{1b}]0;owned"), "{stderr}");
    assert!(stderr.contains("Suggested example:"), "{stderr}");
}

#[test]
fn llm_generate_escapes_a_key_the_reply_made_up() {
    let (_parent, dir) = make_skill_dir("llm-gen", LLM_SKILL);
    let answer = serde_json::json!({ REPLY_ESCAPES: [] }).to_string();
    let output = llm_cmd(&dir)
        .env("OLLAMA_HOST", stub_ollama(answer))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = assert_no_controls(&output);
    assert!(stderr.contains(r"\u{1b}[2J"), "{stderr}");
    assert!(!dir.join("tests.yml").exists());
}

#[test]
fn new_escapes_a_name_the_model_made_up() {
    let parent = tempdir().unwrap();
    // No `--dir`, so that the model is asked for the name. The stub answers once, with the
    // name; the other calls fall back.
    let output = aigent_without_provider()
        .current_dir(parent.path())
        .args(["new", "Process PDF files"])
        .env("OLLAMA_HOST", stub_ollama(format!("pdf{REPLY_ESCAPES}")))
        .output()
        .unwrap();
    let stderr = assert_no_controls(&output);
    assert!(stderr.contains(r"pdf\u{1b}]0;owned"), "{stderr}");
}

// ── Rewrites of SKILL.md keep what they do not mean to change ──────

/// The parsed frontmatter and the body of a skill's `SKILL.md`.
fn parsed_skill(dir: &Path) -> (String, String) {
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    let (map, body) = aigent::parse_frontmatter(&content).unwrap();
    let mut entries: Vec<String> = map.iter().map(|(k, v)| format!("{k}={v:?}")).collect();
    entries.sort();
    (entries.join("\n"), body)
}

#[test]
fn fmt_keeps_every_line_of_the_frontmatter() {
    for frontmatter in [
        "metadata:\n  tools:\n    - Bash\n#    - Write\n    - Read\nname: keep\ndescription: Does things",
        "metadata:\n  version: '1'\n# people\n  author: Jane\n  team: Core\nname: keep\ndescription: Does things",
        "  license: MIT\n  name: keep\n  description: Does things",
        "allowed-tools:\n- Bash\n- Read\nlicense: MIT\nname: keep\ndescription: Does things",
        "license: MIT\ndescription: \"Zeta one\nalpha two\"\nname: keep",
    ] {
        let (_parent, dir) = make_skill_dir("keep", &format!("---\n{frontmatter}\n---\nBody.\n"));
        let before = parsed_skill(&dir);
        aigent()
            .args(["format", dir.to_str().unwrap()])
            .assert()
            .success();
        assert_eq!(parsed_skill(&dir), before, "{frontmatter}");
        aigent()
            .args(["format", "--check", dir.to_str().unwrap()])
            .assert()
            .success();
    }
}

#[test]
fn fmt_keeps_the_body_after_a_closing_line_with_trailing_whitespace() {
    let (_parent, dir) = make_skill_dir(
        "close-ws",
        "---\nname: close-ws\ndescription: Does things\n--- \n# Title\nzeta first  \nalpha second\n\n```\ncode   \n\n\n\n\nmore\n```\n---\nmore\n",
    );
    aigent()
        .args(["format", dir.to_str().unwrap()])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(dir.join("SKILL.md")).unwrap(),
        "---\nname: close-ws\ndescription: Does things\n---\n# Title\nzeta first  \nalpha second\n\n```\ncode   \n\n\n\n\nmore\n```\n---\nmore\n"
    );
}

#[test]
fn fmt_refuses_a_file_it_cannot_check_without_a_panic() {
    for content in ["---é\n---\nBody\n", "---\nname: [a\n---\nBody\n"] {
        let (_parent, dir) = make_skill_dir("refused", content);
        aigent()
            .args(["format", dir.to_str().unwrap()])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("aigent format:"))
            .stderr(predicate::str::contains("panicked").not());
        assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), content);
    }
}

#[cfg(unix)]
#[test]
fn fmt_goes_on_after_a_file_it_cannot_write() {
    use std::os::unix::fs::PermissionsExt;
    let unformatted = "---\ndescription: Does things\nname: a\n---\nBody.\n";
    let parent = tempdir().unwrap();
    let (locked, open) = (parent.path().join("a"), parent.path().join("b"));
    for dir in [&locked, &open] {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("SKILL.md"), unformatted).unwrap();
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let assert = aigent()
        .args(["format", locked.to_str().unwrap(), open.to_str().unwrap()])
        .assert();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    if fs::read_to_string(locked.join("SKILL.md")).unwrap() != unformatted {
        // Root may write anywhere: nothing to check.
        return;
    }
    assert
        .code(1)
        .stderr(predicate::str::contains("aigent format:"))
        .stderr(predicate::str::contains("Formatted"));
    assert!(fs::read_to_string(open.join("SKILL.md"))
        .unwrap()
        .starts_with("---\nname: a\n"));
    // No temporary file is left behind.
    assert_eq!(fs::read_dir(&locked).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&open).unwrap().count(), 1);
}

#[test]
fn apply_fixes_changes_the_frontmatter_and_never_the_body() {
    let body = "name: Jane DOE wrote this\ndescription: a <div class=x> stays\n";
    let (_parent, dir) = make_skill_dir(
        "my-skill",
        &format!("---\nname : My--Skill  # Owner: Jane DOE\n\"description\": <command> [args] runs a command\n---\n{body}"),
    );
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--apply-fixes"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Applied 3 fix(es)"));
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(content.starts_with("---\nname : my-skill  # Owner: Jane DOE\n"));
    assert!(content.ends_with(&format!("---\n{body}")));
    let (map, _) = aigent::parse_frontmatter(&content).unwrap();
    assert_eq!(map["description"].as_str(), Some("[args] runs a command"));
}

#[test]
fn apply_fixes_reports_a_field_it_cannot_edit() {
    let content = "---\n{name: My-Skill, description: Does things}\n---\nBody.\n";
    let (_parent, dir) = make_skill_dir("my-skill", content);
    aigent()
        .args(["validate", dir.to_str().unwrap(), "--apply-fixes"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("could not apply fixes"))
        .stderr(predicate::str::contains("Applied").not());
    assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), content);
}

#[test]
fn upgrade_apply_refuses_a_header_it_cannot_extend() {
    for content in [
        "---\n{name: flow, description: Does things. Use when needed.}\n---\nBody.\n",
        "---\n  name: flow\n  description: Does things. Use when needed.\n---\nBody.\n",
    ] {
        let (_parent, dir) = make_skill_dir("flow", content);
        aigent()
            .args([
                "upgrade",
                dir.to_str().unwrap(),
                "--apply",
                "--format",
                "json",
            ])
            .assert()
            .code(1)
            .stdout(predicate::str::contains("applied").not())
            .stderr(predicate::str::contains("compatibility"));
        assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), content);
    }
}

#[test]
fn upgrade_apply_keeps_crlf_line_endings() {
    let (_parent, dir) = make_skill_dir(
        "crlf",
        "---\r\nname: crlf\r\ndescription: Does things. Use when needed.\r\n---\r\nBody.  \r\n\r\n\r\n\r\nEnd.\r\n",
    );
    aigent()
        .args(["upgrade", dir.to_str().unwrap(), "--apply"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(dir.join("SKILL.md")).unwrap(),
        "---\r\nname: crlf\r\ndescription: Does things. Use when needed.\r\ncompatibility: claude-code\r\n---\r\nBody.  \r\n\r\n\r\n\r\nEnd.\r\n"
    );
}

#[test]
fn upgrade_json_says_applied_only_when_the_file_was_written() {
    let applied = |content: &str| {
        let (_parent, dir) = make_skill_dir("applied", content);
        let output = aigent()
            .args([
                "upgrade",
                dir.to_str().unwrap(),
                "--apply",
                "--format",
                "json",
            ])
            .output()
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        (
            json["applied"].clone(),
            fs::read_to_string(dir.join("SKILL.md")).unwrap() != content,
        )
    };
    // U001 has a fix; U002 (no trigger phrase) is informational only.
    assert_eq!(
        applied("---\nname: applied\ndescription: Does things\n---\nBody.\n"),
        (serde_json::json!(true), true)
    );
    assert_eq!(
        applied("---\nname: applied\ndescription: Does things\ncompatibility: claude-code\n---\nBody.\n"),
        (serde_json::json!(false), false)
    );
}

// ── init and new: nothing is overwritten, nothing is left behind ───

#[test]
fn init_template_keeps_an_existing_extra_file() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("s");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("REFERENCE.md"), "mine").unwrap();
    aigent()
        .args(["init"])
        .arg(&dir)
        .args(["--template", "reference-guide"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"))
        .stderr(predicate::str::contains("REFERENCE.md"));
    assert_eq!(
        fs::read_to_string(dir.join("REFERENCE.md")).unwrap(),
        "mine"
    );
    // Nothing else was created either.
    assert!(!dir.join("SKILL.md").exists());
    assert!(!dir.join("EXAMPLES.md").exists());
    assert!(!dir.join("examples").exists());
}

#[test]
fn init_template_with_existing_skill_md_touches_nothing() {
    // The order of the template's files was random, so repeat the run.
    for _ in 0..8 {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("s");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), "mine").unwrap();
        fs::write(dir.join("REFERENCE.md"), "mine too").unwrap();
        aigent()
            .args(["init"])
            .arg(&dir)
            .args(["--template", "reference-guide"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("already exists"))
            .stderr(predicate::str::contains("SKILL.md"));
        assert_eq!(
            fs::read_to_string(dir.join("REFERENCE.md")).unwrap(),
            "mine too"
        );
        assert!(!dir.join("EXAMPLES.md").exists());
    }
}

#[cfg(unix)]
#[test]
fn init_template_does_not_write_through_a_symlink() {
    let parent = tempdir().unwrap();
    let outside = parent.path().join("outside.sh");
    fs::write(&outside, "mine").unwrap();
    let dir = parent.path().join("s");
    fs::create_dir_all(dir.join("scripts")).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("scripts/run.sh")).unwrap();
    aigent()
        .args(["init"])
        .arg(&dir)
        .args(["--template", "code-skill"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "mine");
    assert!(!dir.join("SKILL.md").exists());
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&outside).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o111,
        0,
        "the file outside must not become executable"
    );
}

#[cfg(unix)]
#[test]
fn init_template_does_not_write_into_a_symlinked_folder() {
    let parent = tempdir().unwrap();
    let outside = parent.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let dir = parent.path().join("s");
    fs::create_dir(&dir).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("scripts")).unwrap();
    aigent()
        .args(["init"])
        .arg(&dir)
        .args(["--template", "code-skill"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("scripts"));
    assert!(!outside.join("run.sh").exists());
    assert!(!dir.join("SKILL.md").exists());
}

#[test]
fn init_quotes_names_that_yaml_reads_as_other_types() {
    for name in ["2024", "true", "null"] {
        let parent = tempdir().unwrap();
        let dir = parent.path().join(name);
        aigent().args(["init"]).arg(&dir).assert().success();
        aigent().args(["validate"]).arg(&dir).assert().success();
    }
}

#[test]
fn init_warns_when_the_folder_name_cannot_be_a_skill_name() {
    for (name, reason) in [
        ("MySkill", "does not match directory name"),
        ("claude-helper", "reserved word"),
    ] {
        let parent = tempdir().unwrap();
        let dir = parent.path().join(name);
        aigent()
            .args(["init"])
            .arg(&dir)
            .assert()
            .success()
            .stderr(predicate::str::contains("warning:"))
            .stderr(predicate::str::contains(reason));
        assert!(dir.join("SKILL.md").exists());
    }
}

#[test]
fn init_does_not_warn_for_a_good_folder_name() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("good-name");
    aigent()
        .args(["init"])
        .arg(&dir)
        .assert()
        .success()
        .stderr(predicate::str::contains("warning").not());
}

#[test]
fn new_with_dir_takes_the_name_from_the_folder() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("pdf");
    aigent()
        .args(["--no-llm", "new", "Extract text from PDF files", "--dir"])
        .arg(&dir)
        .assert()
        .success()
        .stdout(predicate::str::contains("Created skill 'pdf'"));
    aigent().args(["validate"]).arg(&dir).assert().success();
}

#[test]
fn new_that_fails_validation_leaves_nothing_behind() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("some-folder");
    aigent()
        .args(["--no-llm", "new", "Process PDF files", "--name", "Bad_Name"])
        .arg("--dir")
        .arg(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("failed validation"));
    assert!(!dir.exists(), "no folder may stay behind");

    // A name is never used as a path out of the current folder.
    let cwd = parent.path().join("cwd");
    fs::create_dir(&cwd).unwrap();
    aigent()
        .current_dir(&cwd)
        .args([
            "--no-llm",
            "new",
            "Process PDF files",
            "--name",
            "../escape",
        ])
        .assert()
        .failure();
    assert!(!parent.path().join("escape").exists());
}

#[test]
fn new_keeps_an_existing_folder_when_it_fails() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("some-folder");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("notes.md"), "mine").unwrap();
    aigent()
        .args(["--no-llm", "new", "Process PDF files", "--name", "Bad_Name"])
        .arg("--dir")
        .arg(&dir)
        .assert()
        .failure();
    let left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(left.len(), 1);
    assert_eq!(fs::read_to_string(dir.join("notes.md")).unwrap(), "mine");
}

/// `aigent` with only the stub Ollama server as a provider.
fn aigent_with_ollama(host: &str) -> Command {
    let mut cmd = aigent();
    for var in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GOOGLE_API_KEY"] {
        cmd.env_remove(var);
    }
    cmd.env("OLLAMA_HOST", host);
    cmd.env_remove("OLLAMA_MODEL");
    cmd
}

#[test]
fn new_checks_the_target_before_any_model_call() {
    use std::sync::atomic::Ordering;
    let (_parent, dir) = make_skill_dir("taken", "mine");
    let (host, calls) = stub_ollama_replies(&["A description.", "# Body"]);
    aigent_with_ollama(&host)
        .args(["new", "Process PDF files", "--name", "taken", "--dir"])
        .arg(&dir)
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(calls.load(Ordering::SeqCst), 0, "no model call may be made");
    assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), "mine");
}

#[test]
fn new_rejects_a_bad_name_before_any_model_call() {
    use std::sync::atomic::Ordering;
    let parent = tempdir().unwrap();
    let dir = parent.path().join("Bad_Name");
    let (host, calls) = stub_ollama_replies(&["A description.", "# Body"]);
    aigent_with_ollama(&host)
        .args(["new", "Process PDF files", "--dir"])
        .arg(&dir)
        .assert()
        .failure();
    assert_eq!(calls.load(Ordering::SeqCst), 0, "no model call may be made");
    assert!(!dir.exists());
}

#[test]
fn new_falls_back_when_an_answer_breaks_the_specification() {
    let parent = tempdir().unwrap();
    // The name has a reserved word, the description has markup.
    let (host, _calls) = stub_ollama_replies(&[
        "claude-pdf-tool",
        "Processes <b>PDF</b> files.",
        "# Body from the model",
    ]);
    aigent_with_ollama(&host)
        .current_dir(parent.path())
        .args(["new", "Process PDF files"])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning: LLM name"))
        .stderr(predicate::str::contains("warning: LLM description"))
        .stdout(predicate::str::contains(
            "Created skill 'processing-pdf-files'",
        ));
    let dir = parent.path().join("processing-pdf-files");
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(!content.contains("<b>"));
    assert!(content.contains("# Body from the model"));
    aigent().args(["validate"]).arg(&dir).assert().success();
}

#[test]
fn new_says_which_provider_it_uses() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("pdf-tool");
    let (host, _calls) = stub_ollama_replies(&["Processes PDF files.", "# Body"]);
    aigent_with_ollama(&host)
        .args(["new", "Process PDF files", "--dir"])
        .arg(&dir)
        .assert()
        .success()
        .stderr(predicate::str::contains("Using Ollama, model "));
    // Without a provider there is no such line.
    let other = parent.path().join("other-tool");
    aigent()
        .args(["--no-llm", "new", "Process PDF files", "--dir"])
        .arg(&other)
        .assert()
        .success()
        .stderr(predicate::str::contains("Using").not());
}

#[test]
fn new_removes_a_fence_around_the_body() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("pdf-tool");
    let (host, _calls) = stub_ollama_replies(&[
        "Processes PDF files.",
        "```markdown\n# Pdf Tool\n\n## Usage\n\n```bash\nrun\n```\n```",
    ]);
    aigent_with_ollama(&host)
        .args(["new", "Process PDF files", "--dir"])
        .arg(&dir)
        .assert()
        .success();
    let content = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(
        content.ends_with("---\n# Pdf Tool\n\n## Usage\n\n```bash\nrun\n```"),
        "{content}"
    );
}

#[test]
fn new_interactive_keeps_minimal() {
    let parent = tempdir().unwrap();
    let dir = parent.path().join("interactive-min");
    aigent()
        .args([
            "--no-llm",
            "new",
            "Process PDF files and extract text from documents",
            "--interactive",
            "--minimal",
            "--dir",
        ])
        .arg(&dir)
        .write_stdin("y\ny\ny\n")
        .assert()
        .success();
    assert!(dir.join("SKILL.md").exists());
    assert!(!dir.join("examples").exists());
    assert!(!dir.join("scripts").exists());
}

#[test]
fn new_with_a_purpose_in_another_script_does_not_name_the_skill_ing() {
    let parent = tempdir().unwrap();
    aigent()
        .current_dir(parent.path())
        .args(["--no-llm", "new", "Обработка файлов данных для отчётов"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created skill 'my-skill'"))
        .stderr(predicate::str::contains("--name"));
    assert!(!parent.path().join("ing").exists());
}
