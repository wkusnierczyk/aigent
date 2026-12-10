//! Eval case validation against the fixtures in `tests/fixtures/evals/`: one fault
//! per folder, named after the code it must give, and a clean suite.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aigent::Severity::{Error, Info, Warning};

const EXPECTED: &[(&str, &[(&str, aigent::Severity)])] = &[
    ("clean", &[]),
    ("t001-folder-name", &[("T001", Warning)]),
    ("t002-reserved-files", &[("T002", Warning)]),
    ("t002-reserved-mocks", &[("T002", Error)]),
    ("t002-reserved-results", &[("T002", Error)]),
    ("t003-no-prompt", &[("T003", Error)]),
    ("t003-no-settings", &[("T003", Warning)]),
    ("t003-unclosed-settings", &[("T003", Error)]),
    ("t004-unknown-key", &[("T004", Error)]),
    ("t005-empty-prompt", &[("T005", Error)]),
    ("t006-invalid-yaml", &[("T006", Error)]),
    ("t006-name-differs", &[("T006", Warning)]),
    ("t006-unquoted-version", &[("T006", Error)]),
    ("t007-no-grader", &[("T007", Error)]),
    ("t008-no-header", &[("T008", Warning)]),
    ("t008-unknown-type", &[("T008", Error)]),
    ("t009-placeholder", &[("T009", Info)]),
    ("t010-files-not-staged", &[("T010", Warning)]),
    ("t010-script-missing", &[("T010", Error)]),
    ("t011-no-input-line", &[("T011", Info)]),
    ("t012-legacy-json", &[("T012", Info)]),
    ("t013-ignored-key", &[("T013", Warning)]),
    ("t014-dashes-in-value", &[("T014", Warning)]),
    ("t014-late-block", &[("T014", Warning)]),
    ("t015-nested-case", &[("T015", Warning)]),
    ("t016-env-name", &[("T016", Error)]),
    ("t016-missing-name", &[("T016", Error)]),
    ("t016-range", &[("T016", Error)]),
    ("t017-duplicate-name", &[("T017", Error)]),
    ("t017-unknown-option", &[("T017", Error)]),
    ("t018-missing-path", &[("T018", Error)]),
    ("t018-outside-case", &[("T018", Error)]),
    ("t019-regex", &[("T019", Error)]),
    ("t020-blank-template", &[("T020", Error)]),
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/evals")
}

#[test]
fn each_fixture_gives_exactly_its_codes() {
    for (name, expected) in EXPECTED {
        let diags = aigent::validate_cases(&fixtures().join(name));
        let found: Vec<_> = diags.iter().map(|d| (d.code, d.severity)).collect();
        assert_eq!(found, *expected, "{name}: {diags:#?}");
    }
}

#[test]
fn every_fixture_is_listed() {
    let on_disk: BTreeSet<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let listed: BTreeSet<String> = EXPECTED.iter().map(|(n, _)| n.to_string()).collect();
    assert_eq!(on_disk, listed);
}

#[test]
fn messages_start_with_the_file() {
    let message = |fixture: &str| {
        let diags = aigent::validate_cases(&fixtures().join(fixture));
        diags[0].message.clone()
    };
    for (fixture, file) in [
        ("t001-folder-name", "evals/Orders_Total: "),
        ("t004-unknown-key", "evals/orders-total/prompt.md: "),
        ("t013-ignored-key", "evals/orders-total/case.yaml: "),
        ("t019-regex", "evals/orders-total/graders/gives-total.md: "),
        ("t015-nested-case", "evals/orders-total/empty-order: "),
    ] {
        let message = message(fixture);
        assert!(message.starts_with(file), "{message}");
    }
}

#[test]
fn legacy_file_lists_replaced_entries() {
    let diags = aigent::validate_cases(&fixtures().join("t012-legacy-json"));
    assert!(diags[0].message.contains("entries: 2"), "{diags:?}");
    assert!(
        diags[0].message.ends_with("replaces: orders-empty-input"),
        "{diags:?}"
    );
}

#[test]
fn discovers_cases_in_groups() {
    let root = fixtures().join("clean");
    let found: Vec<PathBuf> = aigent::discover_cases(&root)
        .iter()
        .map(|dir| dir.strip_prefix(root.join("evals")).unwrap().to_path_buf())
        .collect();
    assert_eq!(
        found,
        [
            Path::new("questions").join("in-yaml"),
            Path::new("questions").join("plain-question"),
            PathBuf::from("totals-orders"),
        ]
    );
}

#[test]
fn parsed_case_resolves_settings() {
    let cases = fixtures().join("clean").join("evals");
    let case = aigent::parse_case(&cases.join("totals-orders")).unwrap();
    assert_eq!(case.label, "evals/totals-orders");
    assert_eq!(case.name(), "totals-orders");
    assert!(case.has_files);
    assert_eq!(case.graders.len(), 2);
    assert_eq!(case.setting("max_turns").and_then(|v| v.as_u64()), Some(15));
    assert_eq!(
        case.context("scaffold_script").and_then(|v| v.as_str()),
        Some("place-files.sh")
    );

    let case = aigent::parse_case(&cases.join("questions").join("in-yaml")).unwrap();
    assert!(case.prompt.is_none());
    assert_eq!(case.prompt_text(), Some("What is 10 plus 20?"));
    assert_eq!(case.setting("max_turns").and_then(|v| v.as_u64()), Some(3));

    assert!(aigent::parse_case(&cases.join("questions")).is_err());
}

/// The claude-api skill keeps guides on evals in an `evals/` folder of its own.
#[test]
fn upstream_guides_are_not_cases() {
    let skill = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/anthropics-skills")
        .join("claude-api");
    let shared = skill.join("shared");
    assert!(shared.join("evals").is_dir());
    for dir in [skill, shared] {
        let diags = aigent::validate_cases(&dir);
        assert!(diags.is_empty(), "{diags:?}");
    }
}

/// The clean eval suite gives no S-code: its `evals/<case>/graders/` layout is the
/// one `claude plugin eval` requires.
#[test]
fn clean_suite_gives_no_structure_diagnostic() {
    let diags = aigent::validate_structure(&fixtures().join("clean"));
    assert!(diags.is_empty(), "{diags:#?}");
}
