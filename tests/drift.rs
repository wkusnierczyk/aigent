//! The report of `scripts/drift.sh`, with a stand-in for aigent.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use serde_json::json;
use tempfile::tempdir;

/// Runs the script on one skill with these recorded and reported codes. Returns the
/// exit status and the report.
fn drift(recorded: &[&str], reported: &[&str]) -> (i32, String) {
    let root = tempdir().unwrap();
    let path = |name: &str| root.path().join(name);
    let expected = json!({ "skills": { "pdf": recorded } });
    fs::write(path("expected.json"), expected.to_string()).unwrap();
    fs::write(path("PIN"), "").unwrap();
    fs::create_dir(path("clone")).unwrap();

    let diagnostics: Vec<_> = reported
        .iter()
        .map(|code| json!({ "code": code }))
        .collect();
    let output = json!([{ "path": "skills/pdf", "diagnostics": diagnostics }]);
    let aigent = path("aigent");
    fs::write(&aigent, format!("#!/bin/sh\necho '{output}'\n")).unwrap();
    fs::set_permissions(&aigent, fs::Permissions::from_mode(0o755)).unwrap();

    let result = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/drift.sh"))
        .args([&aigent, &path("clone"), root.path()])
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&result.stderr);
    let code = result.status.code().unwrap();
    assert!(code < 2, "{errors}");
    (code, String::from_utf8(result.stdout).unwrap())
}

// One test, so that nothing else starts a process while the stand-in is written.
#[test]
fn codes_are_compared_one_to_one() {
    if Command::new("jq").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "jq is missing");
        eprintln!("skipping: jq is not installed");
        return;
    }
    for (recorded, reported, line) in [
        (&["W1"][..], &["W1", "W1"][..], "+W1"),
        (&["W1", "W1", "W1"], &["W1"], "-W1 -W1"),
        (&["E1", "W1", "W1"], &["W1", "W2", "W2"], "+W2 +W2 -E1 -W1"),
        (&["E1"], &[], "-E1"),
    ] {
        let (code, report) = drift(recorded, reported);
        assert_eq!(code, 1, "{report}");
        let line = format!("- `pdf`: {line}\n");
        assert!(report.contains(&line), "{line}{report}");
    }
    let (code, report) = drift(&["W1", "W1"], &["W1", "W1"]);
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("**no drift**"), "{report}");
}
