//! Fixes of eval cases. Every case goes through [`Suite::fix`], which also checks
//! that a second run changes nothing and that only the reported files change.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use tempfile::{tempdir, TempDir};

const PROMPT: &str = "---\nmax_turns: 5\n---\n\nAdd 10 and 20.\n";
const GRADER: &str = "---\ntype: llm\n---\n\nThe reply says 30.\n";
const CONFIG: &str = "schema_version: \"1.1\"\nname: c\n";
const SCRIPT: &str = "c/place-files.sh";
const PLACEHOLDER: &str = "c/graders/01-expected-output.md";

/// A skill folder with files under `evals/`.
struct Suite {
    root: TempDir,
}

impl Suite {
    fn new(files: &[(&str, &str)]) -> Self {
        let suite = Self {
            root: tempdir().unwrap(),
        };
        for (path, content) in files {
            suite.write(path, content);
        }
        suite
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let path = self.root.path().join("evals").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.path().join("evals").join(path)).unwrap()
    }

    /// Every file under the skill folder, with its bytes.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), &format!("{name}/"), out);
                } else {
                    out.insert(name, fs::read(entry.path()).unwrap_or_default());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(self.root.path(), "", &mut out);
        out
    }

    /// Expects the suite to be taken for another tool's, and left as it is.
    fn assert_skipped(&self) {
        let before = self.files();
        let fixes = aigent::fix_cases(self.root.path());
        assert!(fixes.applied.is_empty() && fixes.failed.is_empty());
        assert!(fixes.skipped.unwrap().starts_with("evals: left alone"));
        assert_eq!(self.files(), before);
    }

    /// Applies the fixes and returns the changed files, relative to `evals/`.
    fn fix(&self) -> Vec<String> {
        let before = self.files();
        let fixes = aigent::fix_cases(self.root.path());
        assert!(fixes.failed.is_empty(), "{fixes:?}");
        assert_eq!(fixes.skipped, None);
        let after = self.files();

        let changed: Vec<&String> = after
            .iter()
            .filter(|(name, content)| before.get(*name) != Some(content))
            .map(|(name, _)| name)
            .collect();
        for name in before.keys() {
            assert!(after.contains_key(name), "{name} is gone");
        }
        for name in &changed {
            let reported = |fix: &String| fix.starts_with(&format!("{name}: "));
            assert!(fixes.applied.iter().any(reported), "{name}: {fixes:?}");
        }
        assert_eq!(changed.is_empty(), fixes.applied.is_empty(), "{fixes:?}");

        let again = aigent::fix_cases(self.root.path());
        assert_eq!(again, aigent::CaseFixes::default(), "second run");
        assert_eq!(self.files(), after, "second run");
        changed
            .iter()
            .map(|name| name.strip_prefix("evals/").unwrap().to_string())
            .collect()
    }

    /// The codes, each followed by the first letter of its severity.
    fn codes(&self) -> Vec<String> {
        aigent::validate_cases(self.root.path())
            .iter()
            .map(|d| format!("{}{}", d.code, &format!("{:?}", d.severity)[..1]))
            .collect()
    }
}

const NONE: [&str; 0] = [];

/// A case with a grader, this `case.yaml` and, if `staged` is false, input files
/// that nothing copies.
fn with_config(config: &str, staged: bool) -> Suite {
    let suite = Suite::new(&[
        (
            "c/prompt.md",
            "---\nmax_turns: 5\n---\nAdd up.\n\nInput files: a.csv\n",
        ),
        ("c/graders/a.md", GRADER),
        ("c/sums/b.csv", "2\n"),
        ("c/case.yaml", config),
    ]);
    if !staged {
        suite.write("c/files/a.csv", "1\n");
    }
    suite
}

#[test]
fn a_clean_suite_is_left_alone() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/evals/clean");
    assert_eq!(aigent::fix_cases(&fixture), aigent::CaseFixes::default());
    let no_suite = Suite::new(&[]);
    assert_eq!(no_suite.fix(), NONE);
}

#[test]
fn quotes_the_version_and_keeps_the_rest() {
    for (before, after) in [
        (
            "# Orders\nschema_version: 1.1   # quoted?\n\nname:   c\ntags: [ a,b ]\n",
            "# Orders\nschema_version: \"1.1\"   # quoted?\n\nname:   c\ntags: [ a,b ]\n",
        ),
        (
            "schema_version: 1\nname: c",
            "schema_version: \"1\"\nname: c",
        ),
        // The text is quoted as written, not as the number reads.
        (
            "name: c\nschema_version: 1.10\n",
            "name: c\nschema_version: \"1.10\"\n",
        ),
        (
            "schema_version: 1.1\r\nname: c\r\n",
            "schema_version: \"1.1\"\r\nname: c\r\n",
        ),
        (
            "\u{feff}schema_version: 1.1\nname: c\n",
            "\u{feff}schema_version: \"1.1\"\nname: c\n",
        ),
        (
            "{ \"schema_version\": 1.1, name: c }\n",
            "{ \"schema_version\": \"1.1\", name: c }\n",
        ),
        // Only the setting itself, not what looks like it.
        (
            "# schema_version: 1.0\nname: c\ndescription: |\n  schema_version: 1.0\nschema_version: 1.1\n",
            "# schema_version: 1.0\nname: c\ndescription: |\n  schema_version: 1.0\nschema_version: \"1.1\"\n",
        ),
    ] {
        let suite = with_config(before, true);
        assert_eq!(suite.codes(), ["T006E"], "{before}");
        assert_eq!(suite.fix(), ["c/case.yaml"], "{before}");
        assert_eq!(suite.read("c/case.yaml"), after);
        assert_eq!(suite.codes(), NONE, "{before}");
    }
}

#[test]
fn quotes_the_version_in_the_prompt() {
    let prompt = |version: &str| {
        format!("---\nschema_version: {version}\nmax_turns: 5\n---\nFix `schema_version: 1.0`.\n")
    };
    let suite = Suite::new(&[
        ("c/prompt.md", prompt("1.1").as_str()),
        ("c/graders/a.md", GRADER),
        // Has no effect, because the one in prompt.md wins.
        ("c/case.yaml", "schema_version: 1.0\nname: c\n"),
    ]);
    assert_eq!(suite.fix(), ["c/prompt.md"]);
    assert_eq!(suite.read("c/prompt.md"), prompt("\"1.1\""));
    assert_eq!(suite.codes(), NONE);
}

#[test]
fn does_not_guess_a_version() {
    for config in [
        "name: c\n",
        "schema_version:\nname: c\n",
        "schema_version: latest\nname: c\n",
        "schema_version: true\nname: c\n",
        "schema_version: [1.1]\nname: c\n",
        // Quoted, it would still be too new.
        "schema_version: 2.0\nname: c\n",
        // Not written as digits.
        "schema_version: 0x1\nname: c\n",
        "schema_version: +1.1\nname: c\n",
        "version: &v 1.1\nschema_version: *v\nname: c\n",
    ] {
        let suite = with_config(config, true);
        assert!(suite.codes().contains(&"T006E".to_string()), "{config}");
        assert_eq!(suite.fix(), NONE, "{config}");
    }
}

#[test]
fn other_faults_are_left_alone() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/evals");
    let fixable = [
        "t006-unquoted-version",
        "t007-no-grader",
        "t010-files-not-staged",
        "t014-late-block",
    ];
    for entry in fs::read_dir(fixtures).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let suite = Suite::new(&[]);
        copy(&entry.path(), suite.root.path());
        let before = suite.codes();
        let changed = suite.fix();
        assert_eq!(!changed.is_empty(), fixable.contains(&&*name), "{name}");
        let after = suite.codes();
        match name.as_str() {
            "t007-no-grader" => assert_eq!(after, ["T009I"]),
            _ if fixable.contains(&&*name) => assert_eq!(after, NONE, "{name}"),
            _ => assert_eq!(after, before, "{name}"),
        }
    }
}

fn copy(from: &Path, to: &Path) {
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

#[test]
fn stages_input_files() {
    let line = "scaffold_script: place-files.sh";
    for (before, after) in [
        (
            format!("{CONFIG}# end\n"),
            format!("{CONFIG}# end\ncontext:\n  {line}\n"),
        ),
        (
            CONFIG.trim_end().to_string(),
            format!("{CONFIG}context:\n  {line}\n"),
        ),
        (
            CONFIG.replace('\n', "\r\n"),
            format!("{CONFIG}context:\n  {line}\n").replace('\n', "\r\n"),
        ),
        // A block that is there gets the setting, indented as its other settings.
        (
            format!("{CONFIG}context: # setup\n    # dirs\n    add_dirs: [sums]\ntags: [a]\n"),
            format!(
                "{CONFIG}context: # setup\n    {line}\n    # dirs\n    add_dirs: [sums]\ntags: [a]\n"
            ),
        ),
        (
            format!("{CONFIG}context:\n  # scaffold_script: setup.sh\ntags: [a]\n"),
            format!("{CONFIG}context:\n  {line}\n  # scaffold_script: setup.sh\ntags: [a]\n"),
        ),
        (
            format!("{CONFIG}context:"),
            format!("{CONFIG}context:\n  {line}\n"),
        ),
        // `context:` in a text is not the setting.
        (
            format!("description: |\n  a\n\n  context:\n{CONFIG}context:\n  add_dirs: []\n"),
            format!("description: |\n  a\n\n  context:\n{CONFIG}context:\n  {line}\n  add_dirs: []\n"),
        ),
        // Only a comment: the CLI takes such a file as missing.
        (
            "# later\n".to_string(),
            format!("# later\n{CONFIG}context:\n  {line}\n").replace("name: c", "name: \"c\""),
        ),
    ] {
        let suite = with_config(&before, false);
        assert_eq!(suite.fix(), ["c/case.yaml", SCRIPT], "{before}");
        assert_eq!(suite.read("c/case.yaml"), after);
        assert_eq!(suite.codes(), NONE, "{before}");
        let script = suite.read(SCRIPT);
        assert!(script.starts_with("#!/bin/sh\n") && !script.contains('\r'));
    }
}

#[test]
fn adds_case_yaml_only_when_there_is_none() {
    let suite = Suite::new(&[
        // Names that YAML would not read as text.
        ("true/prompt.md", PROMPT),
        ("true/graders/a.md", GRADER),
        ("true/files/a.csv", "1\n"),
        ("d/prompt.md", "---\nname: other\n---\nAdd.\n"),
        ("d/graders/a.md", GRADER),
        ("d/files/a.csv", "1\n"),
    ]);
    assert_eq!(
        suite.fix(),
        [
            "d/case.yaml",
            "d/place-files.sh",
            "true/case.yaml",
            "true/place-files.sh"
        ]
    );
    assert_eq!(
        suite.read("true/case.yaml"),
        "schema_version: \"1.1\"\nname: \"true\"\ncontext:\n  scaffold_script: place-files.sh\n"
    );
    assert!(suite.read("d/case.yaml").contains("name: \"other\"\n"));
    assert_eq!(suite.codes(), ["T006W", "T011I", "T002W", "T011I"]);
}

#[test]
fn does_not_stage_files_when_unsure() {
    let refused = |config: &str, extra: &[(&str, &str)]| {
        let suite = with_config(config, false);
        for (path, content) in extra {
            suite.write(path, content);
        }
        let before = suite.codes();
        assert_eq!(suite.fix(), NONE, "{config} {extra:?}");
        assert_eq!(suite.codes(), before);
        before
    };
    for context in [
        "context: { add_dirs: [sums] }\n",
        "context: {}\n",
        "context: &c\n  add_dirs: [sums]\n",
        "context:\n  scaffold_script: ''\n",
        // Appending would add a line break to the text.
        "description: |\n  no line break here",
        // The end of the document.
        "...\n",
    ] {
        let codes = refused(&format!("{CONFIG}{context}"), &[]);
        assert!(codes.contains(&"T010W".to_string()), "{context}");
    }
    refused("{ schema_version: \"1.1\", name: c }\n", &[]);
    refused("a: [", &[]);
    let partly = format!("{CONFIG}context:\n  add_dirs: [files/in]\n");
    let codes = refused(&partly, &[("c/files/in/b.csv", "1\n")]);
    assert!(codes.contains(&"T010W".to_string()));
    // The files are readable, or copied by a script of the author.
    refused(&format!("{CONFIG}context:\n  add_dirs: [files]\n"), &[]);
    let named = format!("{CONFIG}context:\n  scaffold_script: setup.sh\n");
    refused(&named, &[("c/setup.sh", "cp x y\n")]);
    refused(&named, &[]);
    // A script that the author wrote, but did not name.
    refused(CONFIG, &[("c/setup.sh", "cp x y\n")]);
    refused(CONFIG, &[(SCRIPT, "cp x y\n")]);
}

#[test]
fn misnamed_case_yaml_is_not_joined_by_another() {
    let suite = Suite::new(&[
        ("c/prompt.md", PROMPT),
        ("c/graders/a.md", GRADER),
        ("c/files/a.csv", "1\n"),
        ("c/case.yml", CONFIG),
    ]);
    assert_eq!(suite.fix(), NONE);
}

#[test]
fn finishes_an_interrupted_fix() {
    let suite = with_config(CONFIG, false);
    suite.fix();
    suite.write("c/case.yaml", CONFIG);
    assert_eq!(suite.fix(), ["c/case.yaml"]);
    assert_eq!(suite.codes(), NONE);
}

#[cfg(unix)]
#[test]
fn the_script_copies_every_file() {
    use std::os::unix::fs::PermissionsExt;

    let suite = Suite::new(&[
        ("a 'b' $c/prompt.md", PROMPT),
        ("a 'b' $c/files/with space.csv", "1\n"),
        ("a 'b' $c/files/.hidden", "2\n"),
        ("a 'b' $c/files/sub/b.csv", "3\n"),
    ]);
    suite.fix();
    let script = suite.root.path().join("evals/a 'b' $c/place-files.sh");
    let mode = fs::metadata(&script).unwrap().permissions().mode();
    assert_eq!(mode & 0o100, 0o100);

    for shell in ["sh", "bash"] {
        let workspace = tempdir().unwrap();
        let status = std::process::Command::new(shell)
            .arg(&script)
            .current_dir(workspace.path())
            .status()
            .unwrap();
        assert!(status.success(), "{shell}");
        for (path, content) in [
            ("with space.csv", "1\n"),
            (".hidden", "2\n"),
            ("sub/b.csv", "3\n"),
        ] {
            let copied = fs::read_to_string(workspace.path().join(path)).unwrap();
            assert_eq!(copied, content, "{shell}: {path}");
        }
    }
}

#[test]
fn adds_a_placeholder_grader() {
    let outcome = "expected_outcome: |\n  The total --- 30.\n\n  Nothing: else.\n";
    for (config, criteria) in [
        (
            CONFIG.to_string(),
            "The result does everything that the prompt asks for.\n",
        ),
        (
            format!("{CONFIG}graders: []\n"),
            "The result does everything that the prompt asks for.\n",
        ),
        (
            format!("{CONFIG}{outcome}"),
            "The total --- 30.\n\nNothing: else.\n",
        ),
    ] {
        let suite = Suite::new(&[("c/prompt.md", PROMPT), ("c/case.yaml", config.as_str())]);
        assert_eq!(suite.codes(), ["T007E"]);
        assert_eq!(suite.fix(), [PLACEHOLDER]);
        let grader = suite.read(PLACEHOLDER);
        assert!(grader.contains("PLACEHOLDER"), "{grader}");
        assert!(grader.ends_with(criteria), "{grader}");
        assert_eq!(suite.codes(), ["T009I"], "{config}");
    }
}

#[test]
fn no_placeholder_beside_the_graders_of_the_author() {
    for (path, content, expected) in [
        ("c/graders/a.md", "Just text\n", "T008W"),
        ("c/graders/a.txt", GRADER, "T007E"),
        ("c/graders/sub/a.md", GRADER, "T007E"),
        ("c/graders", "a file\n", "T007E"),
        // With an unknown type, the header would stop the case from loading.
        (
            "c/graders/a.md",
            "\n---\ntype: judge\n---\n\nSays 30.\n",
            "T014W",
        ),
        (
            "c/case.yaml",
            "schema_version: '1.1'\nname: c\ngraders: none\n",
            "T007E",
        ),
    ] {
        let suite = Suite::new(&[("c/prompt.md", PROMPT), (path, content)]);
        let before = suite.codes();
        assert_eq!(before[0], expected, "{path}");
        assert_eq!(suite.fix(), NONE, "{path}");
        assert_eq!(suite.codes(), before);
    }
}

#[test]
fn moves_a_late_block_to_the_top() {
    for (before, after) in [
        (format!("\n  \n\t\n{PROMPT}"), PROMPT.to_string()),
        (
            format!("\n\n{PROMPT}").replace('\n', "\r\n"),
            PROMPT.replace('\n', "\r\n"),
        ),
        (format!("\u{feff}\n{PROMPT}"), format!("\u{feff}{PROMPT}")),
        (
            "\n---\n# Limits\nmax_turns: 5 # low\n---\nAdd.\n\n---\n\nMore.\n".to_string(),
            "---\n# Limits\nmax_turns: 5 # low\n---\nAdd.\n\n---\n\nMore.\n".to_string(),
        ),
        // The block then shows an unquoted version.
        (
            "\n---\nschema_version: 1.1\n---\nAdd.\n".to_string(),
            "---\nschema_version: \"1.1\"\n---\nAdd.\n".to_string(),
        ),
    ] {
        let suite = Suite::new(&[("c/prompt.md", before.as_str()), ("c/graders/a.md", GRADER)]);
        assert_eq!(suite.codes(), ["T014W"], "{before}");
        assert_eq!(suite.fix(), ["c/prompt.md"], "{before}");
        assert_eq!(suite.read("c/prompt.md"), after);
        assert_eq!(suite.codes(), NONE, "{before}");
    }
}

#[test]
fn suites_of_other_tools_are_never_written_to() {
    let prompt = "Summarize {{text}}\n";
    let foreign = [
        ("a/prompt.md", prompt),
        ("a/files/a.csv", "1\n"),
        ("b/prompt.md", prompt),
        ("b/run.sh", "exit 1\n"),
    ];
    Suite::new(&foreign).assert_skipped();
    // One mark of the format is enough.
    let suite = Suite::new(&foreign);
    suite.write("c/prompt.md", PROMPT);
    assert!(suite.fix().contains(&"a/place-files.sh".to_string()));
}

#[test]
fn a_fixed_error_does_not_pay_for_a_new_one() {
    let late = |header: &str| format!("\n---\n{header}\n---\n");
    let no_pattern = late("type: regex");
    let fix = |grader: &str, config: &str, others: &[(&str, &str)]| {
        let mut files = vec![("c/prompt.md", PROMPT), ("c/graders/b.md", grader)];
        files.push(("c/case.yaml", config));
        files.extend(others);
        let suite = Suite::new(&files);
        (suite.fix(), suite.codes())
    };
    let good = [("c/graders/a.md", GRADER)];
    // The version error is about to go, the missing pattern would stay.
    let unquoted = "schema_version: 1.1\nname: c\n";
    let (changed, codes) = fix(&no_pattern, unquoted, &good);
    assert_eq!(changed, ["c/case.yaml"]);
    assert_eq!(codes, ["T014W"]);
    // A version that is not fixed does not count either way.
    for version in ["1.1", "2.0"] {
        let config = format!("schema_version: {version}\nname: c\n");
        let (changed, _) = fix(&format!("\n{GRADER}"), &config, &good);
        assert!(changed.contains(&"c/graders/b.md".to_string()), "{version}");
    }
    // Nor does the T007 that the grader itself would settle.
    let (changed, codes) = fix(&no_pattern, CONFIG, &[]);
    assert!(changed.is_empty());
    assert_eq!(codes, ["T014W", "T007E"]);
    // The error moves from one grader to another with the same name.
    let named = format!("\n{}", GRADER.replace("llm", "llm\nname: a"));
    assert!(fix(&named, CONFIG, &good).0.is_empty());
}

#[test]
fn many_possible_places_do_not_take_long() {
    let versions = "  schema_version: 1.1\n".repeat(3000);
    let versions = format!("description: |\n{versions}schema_version: 1.1\nname: c\n");
    assert_eq!(with_config(&versions, true).fix(), NONE);
    let contexts = format!("{CONFIG}{}", "context:\n".repeat(5000));
    assert_eq!(with_config(&contexts, false).fix(), NONE);
}

#[test]
fn moves_a_late_grader_header() {
    let suite = Suite::new(&[
        ("c/prompt.md", PROMPT),
        ("c/graders/a.md", &format!("\n{GRADER}")),
    ]);
    // The grader counts again, so that no placeholder is needed.
    assert_eq!(suite.fix(), ["c/graders/a.md"]);
    assert_eq!(suite.read("c/graders/a.md"), GRADER);
    assert_eq!(suite.codes(), NONE);
}

#[test]
fn late_blocks_that_stay() {
    for prompt in [
        // Text comes first.
        "Add.\n---\nmax_turns: 5\n---\nMore.\n",
        // May as well be a skill that the prompt quotes.
        "\n---\nname: adding\ndescription: Adds.\n---\nReview this skill.\n",
        // The case would no longer load.
        "\n---\nmax_turns: 5\nmax_turn: 5\n---\nAdd.\n",
        "\n---\nmax_turns: 999\n---\nAdd.\n",
        "\n---\nmax_turns: 5\n---\n",
        // The block would end inside the value.
        "\n---\nmax_turns: 5\ndescription: a --- b\n---\nAdd.\n",
    ] {
        let suite = Suite::new(&[("c/prompt.md", prompt), ("c/graders/a.md", GRADER)]);
        assert_eq!(suite.codes(), ["T014W"], "{prompt}");
        assert_eq!(suite.fix(), NONE, "{prompt}");
    }
}

#[test]
fn all_faults_of_one_case() {
    let suite = Suite::new(&[
        (
            "group/c/prompt.md",
            "\n---\nschema_version: 1.1\nexpected_outcome: The total is 30.\n---\nAdd.\n",
        ),
        ("group/c/files/a.csv", "1\n"),
        ("group/d/prompt.md", PROMPT),
    ]);
    assert_eq!(
        suite.fix(),
        [
            "group/c/case.yaml",
            "group/c/graders/01-expected-output.md",
            "group/c/place-files.sh",
            "group/c/prompt.md",
            "group/d/graders/01-expected-output.md",
        ]
    );
    assert_eq!(suite.codes(), ["T011I", "T009I", "T009I"]);
}

#[test]
fn text_that_is_not_utf8_is_not_rewritten() {
    let suite = with_config("", true);
    let content = b"schema_version: 1.1\nname: c\n# caf\xe9\n";
    suite.write("c/case.yaml", content);
    let fixes = aigent::fix_cases(suite.root.path());
    assert!(fixes.applied.is_empty());
    assert!(fixes.failed[0].starts_with("evals/c/case.yaml: "));
    assert!(fixes.failed[0].contains("not valid UTF-8"));
    let on_disk = fs::read(suite.root.path().join("evals/c/case.yaml")).unwrap();
    assert_eq!(on_disk, content);
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_written_through() {
    use std::os::unix::fs::symlink;

    let outside = tempdir().unwrap();
    let target = |name: &str, content: &str| {
        let path = outside.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    };
    let suite = Suite::new(&[
        ("config/prompt.md", PROMPT),
        ("config/graders/a.md", GRADER),
        ("config/files/a.csv", "1\n"),
        ("prompt/graders/a.md", GRADER),
        ("grader/prompt.md", PROMPT),
        ("graders/prompt.md", PROMPT),
        ("script/prompt.md", PROMPT),
        ("script/graders/a.md", GRADER),
        ("script/files/a.csv", "1\n"),
    ]);
    let evals = suite.root.path().join("evals");
    let late = format!("\n{PROMPT}");
    let links = [
        (
            target("case.yaml", "schema_version: 1.1\n"),
            "config/case.yaml",
        ),
        (target("prompt.md", &late), "prompt/prompt.md"),
        (
            target("a.md", &format!("\n{GRADER}")),
            "grader/graders/a.md",
        ),
        (target("g/b.txt", "text"), "graders/graders"),
        (target("case/prompt.md", &late), "linked"),
        (outside.path().join("missing.sh"), "script/place-files.sh"),
    ];
    fs::create_dir(evals.join("grader/graders")).unwrap();
    for (to, link) in &links {
        let to = if matches!(*link, "graders/graders" | "linked") {
            to.parent().unwrap()
        } else {
            to
        };
        symlink(to, evals.join(link)).unwrap();
    }
    let before: Vec<_> = links.iter().map(|(p, _)| fs::read(p).ok()).collect();

    assert_eq!(suite.fix(), NONE);
    let after: Vec<_> = links.iter().map(|(p, _)| fs::read(p).ok()).collect();
    assert_eq!(after, before);
    assert_eq!(fs::read_dir(outside.path().join("g")).unwrap().count(), 1);

    // The evals folder itself.
    let other = tempdir().unwrap();
    fs::create_dir(other.path().join("suite")).unwrap();
    fs::create_dir(other.path().join("suite/c")).unwrap();
    fs::write(other.path().join("suite/c/prompt.md"), PROMPT).unwrap();
    let skill = other.path().join("skill");
    fs::create_dir(&skill).unwrap();
    symlink("../suite", skill.join("evals")).unwrap();
    assert_eq!(aigent::fix_cases(&skill), aigent::CaseFixes::default());
    assert!(!other.path().join("suite/c/graders").exists());
}

#[cfg(unix)]
#[test]
fn a_write_that_fails_is_reported() {
    use std::os::unix::fs::PermissionsExt;

    let suite = with_config("schema_version: 1.1\nname: c\n", true);
    let path = suite.root.path().join("evals/c/case.yaml");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    if fs::OpenOptions::new().write(true).open(&path).is_ok() {
        return; // root
    }
    let fixes = aigent::fix_cases(suite.root.path());
    assert!(fixes.applied.is_empty());
    assert_eq!(fixes.failed.len(), 1, "{fixes:?}");
    assert_eq!(suite.codes(), ["T006E"]);
}
