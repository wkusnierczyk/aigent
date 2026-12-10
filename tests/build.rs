//! `aigent build`: what it refuses, what it keeps and what it reports.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::cargo_bin_cmd;
use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::tempdir;

fn aigent() -> Command {
    cargo_bin_cmd!("aigent")
}

fn skill_md(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\nBody.\n")
}

/// Writes a skill named `name` into `parent/folder` and returns that folder.
fn make_skill(parent: &Path, folder: &str, name: &str) -> PathBuf {
    let dir = parent.join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), skill_md(name, "Does things")).unwrap();
    dir
}

// ── The source is never damaged ─────────────────────────────────────

#[test]
fn build_refuses_a_destination_that_is_its_own_source() {
    let root = tempdir().unwrap();
    let skill = make_skill(&root.path().join("skills"), "foo", "foo");
    fs::write(skill.join("run.sh"), "echo hi\n").unwrap();
    fs::create_dir(skill.join("ref")).unwrap();
    fs::write(skill.join("ref/x.md"), "notes").unwrap();

    aigent()
        .current_dir(root.path())
        .args(["build", "skills/foo", "--output", "."])
        .assert()
        .failure()
        .stderr(predicate::str::contains("skills/foo").or(predicate::str::contains("skills\\foo")))
        .stderr(predicate::str::contains("its own source"));

    assert_eq!(
        fs::read_to_string(skill.join("SKILL.md")).unwrap(),
        skill_md("foo", "Does things")
    );
    assert_eq!(
        fs::read_to_string(skill.join("run.sh")).unwrap(),
        "echo hi\n"
    );
    assert_eq!(fs::read_to_string(skill.join("ref/x.md")).unwrap(), "notes");
    assert!(!root.path().join(".claude-plugin").exists());
}

#[test]
fn build_with_defaults_skips_its_own_output() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "foo", "foo");
    fs::write(skill.join("notes.md"), "notes").unwrap();

    for _ in 0..2 {
        aigent()
            .current_dir(&skill)
            .arg("build")
            .assert()
            .success()
            .stdout(predicate::str::contains("Assembled 1 skill"));
    }

    let built = skill.join("dist/skills/foo");
    assert!(built.join("SKILL.md").is_file());
    assert_eq!(fs::read_to_string(built.join("notes.md")).unwrap(), "notes");
    assert!(!built.join("dist").exists());
}

#[test]
fn build_names_the_path_that_is_too_deep() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "foo", "foo");
    let mut deep = skill.clone();
    for i in 0..15 {
        deep = deep.join(format!("l{i}"));
    }
    fs::create_dir_all(&deep).unwrap();
    let out = root.path().join("out");

    aigent()
        .args(["build", skill.to_str().unwrap(), "--output"])
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicate::str::contains("maximum directory depth"))
        .stderr(predicate::str::contains("l10"));
    assert!(!out.join("skills/foo").exists());
}

// ── An existing plugin ──────────────────────────────────────────────

#[test]
fn build_keeps_an_existing_manifest_and_says_so() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "bar", "bar");
    let out = root.path().join("out");
    let manifest = out.join(".claude-plugin/plugin.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    let precious = r#"{"name":"precious","version":"3.2.1"}"#;
    fs::write(&manifest, precious).unwrap();

    aigent()
        .args(["build", skill.to_str().unwrap(), "--output"])
        .arg(&out)
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:"))
        .stderr(predicate::str::contains("plugin.json"))
        .stderr(predicate::str::contains("kept"));

    assert_eq!(fs::read_to_string(&manifest).unwrap(), precious);
    assert!(out.join("skills/bar/SKILL.md").is_file());
}

#[test]
fn build_replaces_a_skill_folder_as_a_whole() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "foo", "foo");
    fs::write(skill.join("old.md"), "old").unwrap();
    let out = root.path().join("out");
    let build = || {
        let mut cmd = aigent();
        cmd.args(["build", skill.to_str().unwrap(), "--output"])
            .arg(&out);
        cmd
    };

    build().assert().success();
    assert!(out.join("skills/foo/old.md").is_file());

    fs::remove_file(skill.join("old.md")).unwrap();
    fs::write(skill.join("new.md"), "new").unwrap();
    build().assert().success();

    assert!(!out.join("skills/foo/old.md").exists());
    assert!(out.join("skills/foo/new.md").is_file());
}

#[test]
fn build_warns_about_skills_left_from_an_earlier_build() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "src", "foo");
    let out = root.path().join("out");
    let build = || {
        let mut cmd = aigent();
        cmd.args(["build", skill.to_str().unwrap(), "--output"])
            .arg(&out);
        cmd
    };

    build().assert().success();
    fs::write(skill.join("SKILL.md"), skill_md("bar", "Does things")).unwrap();
    build()
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:"))
        .stderr(predicate::str::contains("foo"))
        .stderr(predicate::str::contains("not part of this build"));

    // Nothing is deleted on a guess: the folder stays, the user is told.
    assert!(out.join("skills/foo/SKILL.md").is_file());
    assert!(out.join("skills/bar/SKILL.md").is_file());
}

// ── Names ───────────────────────────────────────────────────────────

#[test]
fn build_refuses_two_skills_with_the_same_name() {
    let root = tempdir().unwrap();
    let mine = make_skill(root.path(), "mine", "helper");
    let theirs = make_skill(root.path(), "theirs", "Helper");
    let out = root.path().join("out");

    aigent()
        .args(["build", mine.to_str().unwrap(), theirs.to_str().unwrap()])
        .arg("--output")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicate::str::contains("same name"))
        .stderr(predicate::str::contains("mine"))
        .stderr(predicate::str::contains("theirs"));
    assert!(!out.exists());
}

#[test]
fn build_refuses_a_name_that_is_unsafe_as_a_folder_name() {
    let root = tempdir().unwrap();
    let out = root.path().join("out");
    for (i, name) in ["\"a\\e[2Jb\"", "\"C:evil\"", "\".hidden\"", "nul"]
        .iter()
        .enumerate()
    {
        let skill = make_skill(root.path(), &format!("s{i}"), name);
        aigent()
            .args(["build", skill.to_str().unwrap(), "--output"])
            .arg(&out)
            .assert()
            .failure()
            .stderr(predicate::str::contains(format!("s{i}")))
            .stderr(predicate::str::contains("folder name"))
            .stderr(predicate::str::contains('\u{1b}').not());
    }
    assert!(!out.exists());
}

#[test]
fn build_accepts_a_name_that_is_only_invalid_by_the_specification() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "src", "claude-Helper");
    let out = root.path().join("out");
    let build = || {
        let mut cmd = aigent();
        cmd.args(["build", skill.to_str().unwrap(), "--output"])
            .arg(&out);
        cmd
    };

    build()
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:"))
        .stderr(predicate::str::contains("uppercase"))
        .stderr(predicate::str::contains("reserved word"));
    assert!(out.join("skills/claude-Helper/SKILL.md").is_file());

    build()
        .arg("--validate")
        .assert()
        .failure()
        .stderr(predicate::str::contains("uppercase"));
}

// ── Nothing is left out without a word ──────────────────────────────

#[test]
fn build_fails_when_a_requested_skill_is_skipped() {
    let root = tempdir().unwrap();
    let good = make_skill(root.path(), "good", "good");
    let broken = root.path().join("broken");
    fs::create_dir(&broken).unwrap();
    fs::write(broken.join("SKILL.md"), "no frontmatter\n").unwrap();
    let missing = root.path().join("missing");
    let out = root.path().join("out");

    aigent()
        .args([
            "build",
            good.to_str().unwrap(),
            broken.to_str().unwrap(),
            missing.to_str().unwrap(),
        ])
        .arg("--output")
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicate::str::contains("broken"))
        .stderr(predicate::str::contains("missing"))
        .stderr(predicate::str::contains("no SKILL.md found"));
    assert!(!out.exists());
}

#[test]
fn build_says_which_folder_has_no_skill() {
    let root = tempdir().unwrap();
    aigent()
        .current_dir(root.path())
        .args(["build", "nope", "--output", "out"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("nope"))
        .stderr(predicate::str::contains("no SKILL.md found"));
}

#[test]
fn build_validate_reports_the_skill_and_the_reason() {
    let root = tempdir().unwrap();
    let skill = root.path().join("foo");
    fs::create_dir(&skill).unwrap();
    // A valid name, but a description that the validator refuses.
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: foo\ndescription: Uses <b>tags</b>\n---\nBody.\n",
    )
    .unwrap();
    let out = root.path().join("out");

    aigent()
        .args(["build", skill.to_str().unwrap(), "--validate", "--output"])
        .arg(&out)
        .assert()
        .failure()
        .stderr(predicate::str::contains("foo"))
        .stderr(predicate::str::contains("description"));

    // A build that fails validation leaves nothing half-built.
    assert!(!out.join("skills/foo").exists());
    assert!(!out.join(".claude-plugin").exists());
}

#[test]
fn build_warns_for_each_entry_it_does_not_copy() {
    let root = tempdir().unwrap();
    let skill = make_skill(root.path(), "foo", "foo");
    fs::write(skill.join(".hidden"), "x").unwrap();
    fs::write(skill.join(".gitignore"), "x").unwrap();
    fs::write(skill.join(".DS_Store"), "x").unwrap();
    fs::create_dir(skill.join(".git")).unwrap();
    fs::create_dir(skill.join("target")).unwrap();
    fs::write(skill.join("kept.md"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(skill.join("kept.md"), skill.join("link.md")).unwrap();
    let out = root.path().join("out");

    let assert = aigent()
        .args(["build", skill.to_str().unwrap(), "--output"])
        .arg(&out)
        .assert()
        .success()
        .stderr(predicate::str::contains(".hidden"))
        .stderr(predicate::str::contains("not copied"))
        .stderr(predicate::str::contains(".git").not())
        .stderr(predicate::str::contains(".DS_Store").not())
        .stderr(predicate::str::contains("target").not());
    #[cfg(unix)]
    assert.stderr(predicate::str::contains("link.md"));
    #[cfg(not(unix))]
    drop(assert);

    assert!(out.join("skills/foo/kept.md").is_file());
    assert!(!out.join("skills/foo/.hidden").exists());
    assert!(!out.join("skills/foo/.git").exists());
    assert!(!out.join("skills/foo/.gitignore").exists());
    assert!(!out.join("skills/foo/.DS_Store").exists());
    assert!(!out.join("skills/foo/target").exists());
    assert!(!out.join("skills/foo/link.md").exists());
}
