//! Tests of `--engine claude` with a stand-in for the `claude` CLI (`support/fake_claude.rs`).
//!
//! **No test may reach the real `claude`**, which would cost money: `aigent` runs with a `PATH`
//! that has only the directory of the test, and the library gets the path of the stand-in.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use aigent::probe::{ClaudeOptions, ClaudeProbe, ProbeQuery};
use serde_json::Value;
use tempfile::TempDir;

const CLAUDE: &str = if cfg!(windows) {
    "claude.exe"
} else {
    "claude"
};

/// The compiled stand-in, built once.
fn fake_claude() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/fake_claude.rs");
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join(CLAUDE);
        let rustc = Path::new(env!("CARGO"))
            .with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(if rustc.exists() {
            rustc
        } else {
            "rustc".into()
        })
        .args(["--edition", "2021", "-o"])
        .args([&target, &source])
        .status()
        .unwrap();
        assert!(built.success());
        target
    })
}

/// A directory with the stand-in, a skill named `trip-planner` and a place for temporary files.
struct Setup {
    root: TempDir,
}

impl Setup {
    fn new() -> Self {
        // On the file system of the stand-in, so that it can be linked.
        let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        for dir in ["bin", "config", "tmp", "trip-planner/references"] {
            std::fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        let setup = Self { root };
        let claude = setup.path("bin").join(CLAUDE);
        // Linux refuses to run a file that another thread's child may still have open for writing.
        // macOS now and then kills a program of which a link was made a moment ago.
        if cfg!(target_os = "macos") {
            std::fs::copy(fake_claude(), claude).unwrap();
        } else {
            std::fs::hard_link(fake_claude(), claude).unwrap();
        }
        let streams = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/streams");
        setup.write("bin/streams", streams.to_str().unwrap());
        setup.write(
            "trip-planner/SKILL.md",
            "---\nname: trip-planner\ndescription: Plans trips. Use for a travel itinerary.\n---\nBody\n",
        );
        setup.write("trip-planner/references/guide.md", "guide");
        setup
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.path(path), content).unwrap();
    }

    fn eval_set(&self, queries: &[(&str, bool)]) -> PathBuf {
        let entry = |(query, should_trigger): &(&str, bool)| serde_json::json!({"query": query, "should_trigger": should_trigger});
        let entries: Vec<Value> = queries.iter().map(entry).collect();
        self.write("evals.json", &serde_json::to_string(&entries).unwrap());
        self.path("evals.json")
    }

    /// `aigent` with an environment in which only the stand-in can be found.
    fn aigent(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aigent"));
        command
            .args(args)
            .current_dir(self.root.path())
            .env("PATH", self.path("bin"))
            .env("HOME", self.path("tmp"))
            .env("TMPDIR", self.path("tmp"))
            .env("TMP", self.path("tmp"))
            .env("TEMP", self.path("tmp"))
            .env("USERPROFILE", self.path("tmp"))
            .env("CLAUDE_CONFIG_DIR", self.path("config"))
            .env("CLAUDECODE", "1")
            .stdin(Stdio::null());
        command
    }

    /// Runs `aigent` and returns the exit code, the standard output and the standard error.
    fn run(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let output = self.aigent(args).output().unwrap();
        self.assert_clean();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn test(&self, queries: &[(&str, bool)], more: &[&str]) -> (Option<i32>, String, String) {
        self.eval_set(queries);
        let args = "test trip-planner --engine claude --eval-set evals.json".split(' ');
        self.run(&args.chain(more.iter().copied()).collect::<Vec<_>>())
    }

    fn assert_clean(&self) {
        let left: Vec<_> = std::fs::read_dir(self.path("tmp")).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// What the stand-in wrote down for each query it was asked.
    fn calls(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.path("bin")).unwrap();
        files
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("call-")
            })
            .map(|path| std::fs::read_to_string(path).unwrap())
            .collect()
    }

    /// Fails if the child process of the stand-in is still running.
    fn assert_child_ended(&self) {
        let size = || std::fs::metadata(self.path("bin/heartbeat")).unwrap().len();
        let before = size();
        assert!(before > 0);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(size(), before);
    }
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn query(text: &str) -> ProbeQuery {
    ProbeQuery {
        query: text.to_string(),
        should_trigger: Some(true),
    }
}

// ── Results ───────────────────────────────────────────────────────────

#[test]
fn the_results_have_the_shape_of_run_eval() {
    let setup = Setup::new();
    let (code, out, err) = setup.test(
        &[
            ("plan a trip stream=skill", true),
            ("read a trip stream=read-skill-md,text-only,skill", true),
            ("list files stream=other-tool-first,text-only", false),
            ("near miss stream=skill", false),
        ],
        &["--format", "json"],
    );
    assert_eq!(code, Some(1), "{err}");
    let json = json(&out);
    assert_eq!(json["skill_name"], "trip-planner");
    assert_eq!(
        json["description"],
        "Plans trips. Use for a travel itinerary."
    );
    assert_eq!(json["model"], "claude-sonnet-5-5");
    assert_eq!(json["claude_version"], "2.1.332");
    assert_eq!(
        json["summary"],
        serde_json::json!({"total": 4, "passed": 3, "failed": 1, "undecided": 0})
    );
    let results = json["results"].as_array().unwrap();
    let row = |i: usize| {
        let r = &results[i];
        (
            r["should_trigger"].as_bool().unwrap(),
            r["trigger_rate"].as_f64().unwrap(),
            r["triggers"].as_u64().unwrap(),
            r["runs"].as_u64().unwrap(),
            r["pass"].as_bool().unwrap(),
        )
    };
    assert_eq!(row(0), (true, 1.0, 3, 3, true));
    assert_eq!(row(1), (true, 2.0 / 3.0, 2, 3, true));
    assert_eq!(row(2), (false, 0.0, 0, 3, true));
    assert_eq!(row(3), (false, 1.0, 3, 3, false));
    assert_eq!(results[0]["query"], "plan a trip stream=skill");
    assert_eq!(results[2]["other_tools"], serde_json::json!({"Bash": 2}));
    assert_eq!(setup.calls().len(), 12);
}

#[test]
fn trials_without_a_decision_do_not_count() {
    let setup = Setup::new();
    let (code, out, err) = setup.test(
        &[
            ("a stream=skill,hang,early exit=3 stderr=oops", true),
            ("b stream=text-only,hang,api-error", false),
        ],
        &["--format", "json", "--timeout", "2"],
    );
    assert_eq!(code, Some(0), "{err}");
    for (result, rate) in json(&out)["results"]
        .as_array()
        .unwrap()
        .iter()
        .zip([1.0, 0.0])
    {
        assert_eq!(result["trigger_rate"], rate, "{result}");
        assert_eq!(result["runs"], 1, "{result}");
        assert_eq!(result["timed_out"], 1, "{result}");
        assert_eq!(result["failed"], 1, "{result}");
    }
    let error = json(&out)["results"][0]["errors"][0].to_string();
    assert!(error.contains("ended before"), "{error}");
    assert!(error.contains("3") && error.contains("oops"), "{error}");
}

#[test]
fn a_query_without_a_decided_trial_neither_passes_nor_fails() {
    let setup = Setup::new();
    let queries = [
        ("good stream=skill", true),
        ("bad stream=api-error", false),
        ("slash stream=local-command", true),
    ];
    let (code, out, err) = setup.test(&queries, &["--format", "json"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("2 of 3 queries have no result"), "{err}");
    let json = json(&out);
    assert_eq!(json["results"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["summary"],
        serde_json::json!({"total": 1, "passed": 1, "failed": 0, "undecided": 2})
    );
    let undecided = &json["undecided"][0];
    assert_eq!(undecided["query"], "bad stream=api-error");
    assert_eq!(undecided["trigger_rate"], Value::Null);
    assert!(undecided.get("pass").is_none());
    assert_eq!(undecided["failed"], 3);
}

#[test]
fn the_text_output_names_the_other_tools() {
    let setup = Setup::new();
    let (code, _, err) = setup.test(
        &[
            ("a stream=skill", true),
            ("b stream=other-tool-first,read-other-file,hang", true),
            ("c stream=early", true),
        ],
        &["--timeout", "2"],
    );
    assert_eq!(code, Some(1));
    for part in [
        "9 trials (queries: 3, runs of each: 3), each at least one model call, with your default model",
        "They use your Claude plan or API credit",
        "[PASS] \"a stream=skill\" (triggered 3/3)\n",
        "(triggered 0/2)\n      → expected the skill to trigger\n",
        "→ first tool instead: Bash (1), Read '/work/project/notes.md' (1)\n      → timed out: 1\n",
        "[UNDECIDED] \"c stream=early\" (triggered 0/0)\n      → failed: 3 (claude ended",
        "1 passed, 1 failed, 1 undecided, 3 total\nclaude-sonnet-5-5, claude 2.1.332\n",
    ] {
        assert!(err.contains(part), "missing {part:?} in\n{err}");
    }
    assert!(err.starts_with("aigent test: 9 trials"), "{err}");
}

#[test]
fn tests_yml_gives_the_queries_without_an_eval_set() {
    let setup = Setup::new();
    setup.write(
        "trip-planner/tests.yml",
        "queries:\n- input: go stream=skill\n  should_match: true\n  strength: strong\n",
    );
    let args = "test trip-planner --engine claude --runs 1 --format json";
    let (code, out, err) = setup.run(&args.split(' ').collect::<Vec<_>>());
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(json(&out)["results"][0]["runs"], 1);
    assert!(setup.calls()[0].contains("files: [\"SKILL.md\", \"references\"]"));
}

#[test]
fn probe_gives_a_rate_and_no_verdict() {
    let setup = Setup::new();
    let args = ["probe", "trip-planner", "--engine", "claude", "--query"];
    let asked = "go stream=skill,other-tool-first";
    let (code, out, err) = setup.run(&[&args[..], &[asked, "--runs", "4"]].concat());
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("4 trials"), "{err}");
    for part in [
        "Skill:        trip-planner\n",
        "Trigger rate: 0.50 (the model called the skill in 2 of 4 trials)\n",
        "first tool instead: Bash (2)\n",
        "Measured:     claude-sonnet-5-5, claude 2.1.332\n",
    ] {
        assert!(out.contains(part), "missing {part:?} in\n{out}");
    }
    assert!(!out.contains("PASS") && !out.contains("FAIL"), "{out}");

    let (code, out, _) = setup.run(&[&args[..], &["stream=skill", "--format", "json"]].concat());
    assert_eq!(code, Some(0));
    let result = json(&out);
    assert_eq!(result["name"], "trip-planner");
    assert_eq!(result["trigger_rate"], 1.0);
    assert_eq!(result["model"], "claude-sonnet-5-5");
    assert!(result.get("pass").is_none() && result.get("should_trigger").is_none());

    let (code, out, err) = setup.run(&[&args[..], &["stream=early"]].concat());
    assert_eq!(code, Some(1));
    assert!(out.contains("Trigger rate: unknown"), "{out}");
    assert!(err.contains("1 of 1 queries have no result"), "{err}");
}

// ── When the engine runs ──────────────────────────────────────────────

#[test]
fn nothing_but_the_flag_selects_claude() {
    let setup = Setup::new();
    setup.write(
        "trip-planner/tests.yml",
        "engine: claude\nqueries:\n- input: plan a travel itinerary\n  should_match: true\n",
    );
    for config in ["aigent.toml", ".aigent.yml", ".aigent.json"] {
        setup.write(config, "engine = \"claude\"");
    }
    for args in [
        &["test", "trip-planner"][..],
        &["test", "trip-planner", "--engine", "lexical"],
        &["probe", "trip-planner", "--query", "plan a trip"],
    ] {
        let mut command = setup.aigent(args);
        for name in ["ENGINE", "AIGENT_ENGINE", "AIGENT_TEST_ENGINE"] {
            command.env(name, "claude");
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        assert!(!String::from_utf8(output.stderr).unwrap().contains("trials"));
    }
    assert!(setup.calls().is_empty());
}

#[test]
fn the_options_need_the_claude_engine() {
    let setup = Setup::new();
    for (flag, value) in [
        ("--runs", "1"),
        ("--threshold", "0.5"),
        ("--workers", "1"),
        ("--model", "opus"),
        ("--timeout", "9"),
        ("--keep-streams", "kept"),
        ("--in-project", "."),
    ] {
        for command in [
            &["test", "trip-planner"][..],
            &["probe", "trip-planner", "-q", "x"],
        ] {
            let (code, _, err) = setup.run(&[command, &[flag, value]].concat());
            assert_eq!(code, Some(2), "{err}");
            assert!(
                err.contains(&format!("{flag} needs --engine claude")),
                "{err}"
            );
        }
    }
    let (code, _, err) = setup.run(&["test", "trip-planner", "--engine", "claude", "--generate"]);
    assert_eq!(code, Some(2), "{err}");
}

#[test]
fn unusable_input_is_refused_before_any_call() {
    let setup = Setup::new();
    for (flag, value) in [
        ("--threshold", "0"),
        ("--threshold", "1.01"),
        ("--threshold", "NaN"),
        ("--runs", "0"),
        ("--workers", "0"),
    ] {
        let (code, _, err) = setup.test(&[("stream=skill", true)], &[flag, value]);
        assert_eq!(code, Some(2), "{err}");
    }
    let (code, _, err) = setup.test(&[], &[]);
    assert_eq!(code, Some(1));
    assert!(err.contains("no queries"), "{err}");

    setup.write(
        "trip-planner/SKILL.md",
        "---\nname: x\ndescription: D\ndisable-model-invocation: true\n---\n",
    );
    let (code, _, err) = setup.test(&[("stream=skill", true)], &[]);
    assert_eq!(code, Some(1));
    assert!(err.contains("the model can never call it"), "{err}");
    assert!(setup.calls().is_empty());
}

#[test]
fn a_missing_or_broken_claude_is_reported() {
    let setup = Setup::new();
    std::fs::remove_file(setup.path("bin").join(CLAUDE)).unwrap();
    let (code, _, err) = setup.test(&[("stream=skill", true)], &[]);
    assert_eq!(code, Some(1));
    assert!(err.contains("'claude' is not on PATH"), "{err}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        setup.write("bin/claude", "#!/no/such/shell\n");
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(setup.path("bin/claude"), mode).unwrap();
        let (code, _, err) = setup.test(&[("stream=skill", true)], &[]);
        assert_eq!(code, Some(1));
        assert!(err.contains("cannot run"), "{err}");
    }
}

#[test]
fn a_newer_claude_gives_a_warning() {
    let setup = Setup::new();
    setup.write("bin/version", "99.0.0 (Claude Code)");
    let (code, out, err) = setup.test(&[("stream=skill", true)], &["--format", "json"]);
    assert_eq!(code, Some(0));
    assert!(err.starts_with("warning: claude 99.0.0 is newer"), "{err}");
    assert_eq!(json(&out)["claude_version"], "99.0.0");
}

// ── One trial ─────────────────────────────────────────────────────────

#[test]
fn claude_gets_the_skill_under_a_unique_name_and_may_run_nothing() {
    let setup = Setup::new();
    setup.write("trip-planner/tests.yml", "queries: []\n");
    let (code, _, err) = setup.test(
        &[("--help stream=skill", true)],
        &["--model", "opus", "--runs", "2"],
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(err.contains("with opus, through claude 2.1.332"), "{err}");
    let calls = setup.calls();
    assert_eq!(calls.len(), 2);
    for call in &calls {
        for part in [
            "\"-p\", \"--output-format\", \"stream-json\", \"--verbose\", \"--include-partial-messages\"",
            "\"--no-session-persistence\", \"--permission-mode\", \"dontAsk\"",
            "\"--model\", \"opus\", \"--\", \"--help stream=skill\"]",
            "CLAUDECODE: None\ninput: 0\n",
            "\"command\":\"exit 2\",\"onFailure\":\"block\"",
            "\"disableAllHooks\":false",
            "\"skillOverrides\":{\"trip-planner\":\"off\"}",
            "files: [\"SKILL.md\", \"references\"]",
            "\ndescription: Plans trips. Use for a travel itinerary.\n---\nBody\n",
        ] {
            assert!(call.contains(part), "missing {part:?} in\n{call}");
        }
        let name = call.lines().find_map(|l| l.strip_prefix("name: ")).unwrap();
        let suffix = name.strip_prefix("trip-planner-").unwrap();
        assert!(suffix.len() == 8 && suffix.chars().all(|c| c.is_ascii_hexdigit()));
    }
}

#[test]
fn a_decided_trial_ends_at_once_with_its_children() {
    let setup = Setup::new();
    let start = Instant::now();
    // After the decision the rest of the stream would take minutes.
    let (code, _, err) = setup.test(
        &[("stream=other-tool-first child delay=100", false)],
        &["--runs", "1"],
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(start.elapsed() < Duration::from_secs(15));
    setup.assert_child_ended();
}

#[test]
fn a_timeout_ends_the_children_too() {
    let setup = Setup::new();
    let (code, _, err) = setup.test(
        &[("stream=hang child", true)],
        &["--runs", "1", "--timeout", "1"],
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("→ timed out: 1"), "{err}");
    setup.assert_child_ended();
}

#[test]
fn a_child_that_outlives_claude_does_not_hold_up_the_trial() {
    let setup = Setup::new();
    let start = Instant::now();
    let (code, _, err) = setup.test(
        &[("stream=early child exit=1 stderr=crashed", true)],
        &["--runs", "1"],
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("→ failed: 1"), "{err}");
    assert!(err.contains("crashed"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(20));
    setup.assert_child_ended();
}

#[test]
fn a_lot_of_standard_error_does_not_block_the_trial() {
    let setup = Setup::new();
    let (code, _, err) = setup.test(&[("stream=skill noise", true)], &["--timeout", "20"]);
    assert_eq!(code, Some(0), "{err}");
}

#[test]
fn another_installed_copy_of_the_skill_gives_a_warning() {
    let setup = Setup::new();
    let (code, _, err) = setup.test(&[("stream=other-skill plugin", true)], &[]);
    assert_eq!(code, Some(1));
    assert!(
        err.contains("also installed as 'tools:trip-planner'"),
        "{err}"
    );
    assert!(
        err.contains("first tool instead: Skill 'no-such-skill' (3)"),
        "{err}"
    );
}

// ── In a project ──────────────────────────────────────────────────────

/// Everything below a directory, with the content of the files.
fn tree(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.push((path.clone(), String::new()));
            found.extend(tree(&path));
        } else {
            found.push((path.clone(), std::fs::read_to_string(&path).unwrap()));
        }
    }
    found.sort();
    found
}

#[test]
fn the_copy_goes_into_the_project_and_is_removed_again() {
    let setup = Setup::new();
    // The skill itself and another one. The last has a name like a copy, but is not marked.
    for name in ["trip-planner", "pdf", "pdf-deadbeef"] {
        std::fs::create_dir_all(setup.path(&format!("app/.claude/skills/{name}"))).unwrap();
        let content = format!("---\nname: {name}\ndescription: D\n---\n");
        setup.write(&format!("app/.claude/skills/{name}/SKILL.md"), &content);
    }
    // These must not replace the files that aigent puts into the copy.
    setup.write("trip-planner/.gitignore", "node_modules/\n");
    setup.write("trip-planner/.aigent-probe", "x");
    let before = tree(&setup.path("app"));
    let (code, _, err) = setup.test(
        &[("stream=skill", true), ("stream=other-skill", false)],
        &["--in-project", "app"],
    );
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(tree(&setup.path("app")), before);
    let calls = setup.calls();
    assert_eq!(calls.len(), 6);
    let name = |call: &String| {
        let name = call.lines().find_map(|l| l.strip_prefix("name: "));
        name.unwrap().to_string()
    };
    for call in &calls {
        let cwd = call.lines().find_map(|l| l.strip_prefix("cwd: ")).unwrap();
        assert!(Path::new(cwd).ends_with("app"), "{cwd}");
        assert!(
            call.contains(
                "files: [\".aigent-probe\", \".gitignore\", \"SKILL.md\", \"references\"]"
            ),
            "{call}"
        );
        assert!(call.contains("gitignore: *\n"), "{call}");
        assert_eq!(name(call), name(&calls[0]));
    }
}

#[test]
fn a_project_without_skills_is_left_without() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.path("app/.claude")).unwrap();
    let args = ["--in-project", "app"];
    let (code, _, err) = setup.test(&[("stream=skill", true)], &args);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(tree(&setup.path("app")).len(), 1);

    // Also when the skill is the project.
    std::fs::create_dir_all(setup.path("trip-planner/.claude")).unwrap();
    let args = ["--in-project", "trip-planner"];
    let (code, _, err) = setup.test(&[("stream=skill", true)], &args);
    assert_eq!(code, Some(0), "{err}");
    assert!(!setup.path("trip-planner/.claude/skills").exists());
}

#[test]
fn a_directory_that_is_not_a_project_is_refused() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.path("plain")).unwrap();
    // The home directory of the test
    std::fs::create_dir_all(setup.path("tmp/.claude")).unwrap();
    setup.eval_set(&[("stream=skill", true)]);
    let refused = |dir: &str, reason: &str| {
        let args = "test trip-planner --engine claude --eval-set evals.json --in-project";
        let args: Vec<&str> = args.split(' ').chain([dir]).collect();
        let mut command = setup.aigent(&args);
        command.env("USERPROFILE", setup.path("tmp"));
        let output = command.output().unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{dir}: {err}");
        assert!(err.contains(reason), "{dir}: {err}");
    };
    refused("nowhere", "not a directory");
    refused("plain", "no .claude directory");
    refused("tmp", "personal skills");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        for dir in ["elsewhere", "linked", "half/.claude"] {
            std::fs::create_dir_all(setup.path(dir)).unwrap();
        }
        symlink(setup.path("elsewhere"), setup.path("linked/.claude")).unwrap();
        symlink(setup.path("elsewhere"), setup.path("half/.claude/skills")).unwrap();
        refused("linked", "symbolic link");
        refused("half", "symbolic link");
        assert!(tree(&setup.path("elsewhere")).is_empty());
    }
    assert!(setup.calls().is_empty());
}

#[test]
fn a_copy_of_another_run_and_hooks_of_the_project_give_a_warning() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.path("app/.claude")).unwrap();
    setup.write("app/.claude/settings.json", r#"{"disableAllHooks": true}"#);
    let queries = [("stream=skill rival", true)];
    let (code, _, err) = setup.test(&queries, &["--in-project", "app"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.starts_with("warning: disableAllHooks in "), "{err}");
    let warning = "warning: another run has its copy of the skill in the same project, \
                   'trip-planner-0000000a'";
    assert!(err.contains(warning), "{err}");
}

#[cfg(unix)]
#[test]
fn a_shell_that_closes_leaves_nothing_in_the_project() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.path("app/.claude")).unwrap();
    let child = start_hanging(&setup, &["--in-project", "app"]);
    assert!(setup.path("app/.claude/skills").exists());
    signal(&child, libc::SIGHUP);
    std::thread::sleep(Duration::from_millis(1));
    signal(&child, libc::SIGHUP);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130));
    assert!(tree(&setup.path("app/.claude")).is_empty());
    setup.assert_clean();
    setup.assert_child_ended();
}

#[cfg(unix)]
#[test]
fn the_next_run_removes_what_a_killed_one_has_left() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.path("app/.claude/skills")).unwrap();
    setup.eval_set(&[("stream=hang child", true)]);
    let args = "test trip-planner --engine claude --eval-set evals.json --runs 1 --in-project app";
    let mut killed = setup
        .aigent(&args.split(' ').collect::<Vec<_>>())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !setup.path("bin/heartbeat").exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let copies = || {
        std::fs::read_dir(setup.path("app/.claude/skills"))
            .unwrap()
            .count()
    };
    let run = || {
        let args = "probe trip-planner --engine claude --runs 1 --in-project app -q stream=skill";
        let output = setup.aigent(&args.split(' ').collect::<Vec<_>>()).output();
        let output = output.unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };

    // As long as the first run is alive, another one leaves its copy alone.
    assert!(!run().contains("left"));
    assert_eq!(copies(), 1);

    killed.kill().unwrap();
    killed.wait().unwrap();
    assert_eq!(copies(), 1);
    // Also said if the run then fails
    let args = "probe trip-planner --engine claude --in-project app --runs 20 -q stream=login";
    let output = setup
        .aigent(&args.split(' ').collect::<Vec<_>>())
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(
        err.starts_with("warning: removed what a killed run had left: "),
        "{err}"
    );
    assert!(err.contains("of 20 trials, which all failed"), "{err}");
    assert_eq!(copies(), 0);
}

// ── The whole run ─────────────────────────────────────────────────────

#[test]
fn a_run_stops_when_every_trial_fails_the_same_way() {
    for (words, message) in [
        ("stream=login", "Not logged in · Please run /login"),
        ("stream=api-error", "Invalid API key"),
        ("stream=none stderr=broken exit=1", "broken"),
        ("stream=skill unloaded", "did not load the skill"),
    ] {
        let setup = Setup::new();
        let queries: Vec<String> = (0..20).map(|i| format!("{i} {words}")).collect();
        let queries: Vec<(&str, bool)> = queries.iter().map(|q| (q.as_str(), false)).collect();
        let (code, out, err) = setup.test(&queries, &["--format", "json"]);
        assert_eq!(code, Some(1), "{err}");
        assert_eq!(out, "");
        assert!(
            err.contains("60 trials, which all failed the same way"),
            "{err}"
        );
        assert!(err.contains(message), "{err}");
        // Three failures and what the other workers had started by then.
        assert!(setup.calls().len() <= 8, "{}", setup.calls().len());
    }
}

#[test]
fn one_decided_trial_keeps_the_run_going() {
    let setup = Setup::new();
    let (code, _, err) = setup.test(
        &[
            ("a stream=skill", true),
            ("b stream=login", true),
            ("c stream=login", true),
        ],
        &["--workers", "1", "--runs", "2"],
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("1 passed, 0 failed, 2 undecided"), "{err}");
    assert_eq!(setup.calls().len(), 6);
}

#[test]
fn one_bad_skill_does_not_stop_the_others_and_is_found_first() {
    let setup = Setup::new();
    for (name, content) in [
        ("folded", "---\nname: >-\n  folded\ndescription: D\n---\n"),
        ("broken", "no frontmatter"),
    ] {
        std::fs::create_dir_all(setup.path(name)).unwrap();
        setup.write(&format!("{name}/SKILL.md"), content);
    }
    let args = "probe folded trip-planner broken --engine claude --runs 1 --format json -q";
    let args: Vec<&str> = args.split(' ').chain(["stream=skill"]).collect();
    let (code, out, err) = setup.run(&args);
    assert_eq!(code, Some(1));
    assert_eq!(json(&out)[0]["trigger_rate"], 1.0);
    assert_eq!(json(&out).as_array().unwrap().len(), 1);
    let at = |text: &str| {
        err.find(text)
            .unwrap_or_else(|| panic!("no {text:?} in {err}"))
    };
    assert!(at("folded: cannot change the name") < at("1 trials"));
    assert!(at("broken: ") < at("1 trials"));
}

#[test]
fn what_was_paid_for_is_printed_when_a_later_skill_fails() {
    let setup = Setup::new();
    for name in ["second", "third"] {
        std::fs::create_dir_all(setup.path(name)).unwrap();
        let skill = "---\nname: trip-planner\ndescription: D\n---\n";
        setup.write(&format!("{name}/SKILL.md"), skill);
    }
    // The first skill gets the first four answers.
    let query = "stream=skill,skill,skill,skill,login,login,login,login";
    let args = "probe trip-planner second third --engine claude --runs 4 --workers 1";
    let args: Vec<&str> = args
        .split(' ')
        .chain(["--format", "json", "-q", query])
        .collect();
    let (code, out, err) = setup.run(&args);
    assert_eq!(code, Some(1), "{err}");
    assert_eq!(json(&out).as_array().unwrap().len(), 1, "{out}");
    assert!(err.contains("second: stopped after 3 of 4 trials"), "{err}");
    assert!(err.contains("not run: third"), "{err}");
}

#[test]
fn a_query_cannot_print_a_line_of_its_own() {
    let setup = Setup::new();
    let (_, _, err) = setup.test(&[("stream=text-only\n[PASS] \"x\"", true)], &[]);
    assert!(err.contains("[FAIL] \"stream=text-only\\n[PASS]"), "{err}");
    assert!(!err.contains("\n[PASS]"), "{err}");
}

// ── Keeping tools from running ────────────────────────────────────────

#[test]
fn a_run_stops_at_once_when_a_tool_has_run() {
    for stream in ["other-tool-first", "skill"] {
        let setup = Setup::new();
        let queries: Vec<String> = (0..20)
            .map(|i| format!("{i} stream={stream} allowed"))
            .collect();
        let queries: Vec<(&str, bool)> = queries.iter().map(|q| (q.as_str(), true)).collect();
        let (code, out, err) = setup.test(&queries, &["--workers", "1", "--format", "json"]);
        assert_eq!(code, Some(1), "{err}");
        assert!(err.contains("claude has run a tool"), "{err}");
        assert_eq!(out, "");
        assert!(setup.calls().len() < 5, "{}", setup.calls().len());
    }
}

#[test]
fn managed_settings_that_turn_the_hook_off_are_refused() {
    let setup = Setup::new();
    setup.write(
        "config/remote-settings.json",
        r#"{"allowManagedHooksOnly": true}"#,
    );
    let (code, _, err) = setup.test(&[("stream=skill", true)], &[]);
    assert_eq!(code, Some(1));
    assert!(err.contains("cannot keep tools from running"), "{err}");
    assert!(err.contains("remote-settings.json"), "{err}");
    assert!(setup.calls().is_empty());
}

#[test]
fn hooks_that_are_turned_on_again_give_a_warning() {
    let setup = Setup::new();
    setup.write("config/settings.json", r#"{"disableAllHooks": true}"#);
    let (code, _, err) = setup.test(&[("stream=skill", true)], &[]);
    assert_eq!(code, Some(0), "{err}");
    assert!(err.starts_with("warning: disableAllHooks in "), "{err}");
}

// ── A reader that goes away ───────────────────────────────────────────

/// Fails if a copy of the skill that a run installed is still somewhere under the setup.
fn assert_no_installed_copy(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        assert!(!name.starts_with("trip-planner-"), "{}", path.display());
        if path.is_dir() && !path.is_symlink() {
            assert_no_installed_copy(&path);
        }
    }
}

/// Runs a model-backed command whose trial starts a child process, closes one of its outputs
/// while the trial runs, and checks that the run ends without a panic message and leaves nothing.
fn closes_output_early(args: &[&str], close_stdout: bool) {
    let setup = Setup::new();
    setup.eval_set(&[("go stream=skill child delay=40", true)]);
    let mut child = setup
        .aigent(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !setup.path("bin/heartbeat").exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(setup.path("bin/heartbeat").exists());
    // The trial is running: its result is printed to an output that nobody reads any more.
    let mut kept = String::new();
    if close_stdout {
        drop(child.stdout.take());
    } else {
        drop(child.stderr.take());
    }
    let status = child.wait().unwrap();
    use std::io::Read;
    if let Some(mut stderr) = child.stderr.take() {
        stderr.read_to_string(&mut kept).unwrap();
    }
    assert!(!kept.contains("panicked"), "{kept}");
    assert!(!kept.contains("failed printing"), "{kept}");
    assert_eq!(status.code(), Some(141), "{kept}");
    setup.assert_child_ended();
    setup.assert_clean();
    assert_no_installed_copy(setup.root.path());
}

#[test]
fn a_closed_stdout_ends_claude_and_cleans_up() {
    let args = "probe trip-planner --engine claude --runs 1 --query";
    let args: Vec<&str> = args
        .split(' ')
        .chain(["go stream=skill child delay=40"])
        .collect();
    closes_output_early(&args, true);
    closes_output_early(&[&args[..], &["--format", "json"]].concat(), true);
}

#[test]
fn a_closed_stderr_ends_claude_and_cleans_up() {
    // `test` writes its report to standard error.
    let test = "test trip-planner --engine claude --eval-set evals.json --runs 1";
    closes_output_early(&test.split(' ').collect::<Vec<_>>(), false);
}

/// The progress goes to standard error while trials run. When nobody reads it any more, the trials
/// that are paid for go on, and `probe` still prints its result to standard output.
#[test]
fn a_closed_stderr_does_not_stop_a_run_that_only_reports_progress_there() {
    let setup = Setup::new();
    let args = "probe trip-planner --engine claude --runs 4 --workers 1 --query";
    let args: Vec<&str> = args
        .split(' ')
        .chain(["go stream=skill child delay=40"])
        .collect();
    let mut child = setup
        .aigent(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !setup.path("bin/heartbeat").exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(setup.path("bin/heartbeat").exists());
    // The first trial is running, and no progress has been printed yet.
    drop(child.stderr.take());
    let output = child.wait_with_output().unwrap();
    let out = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{out}");
    assert!(
        out.contains("Trigger rate: 1.00 (the model called the skill in 4 of 4 trials)"),
        "{out}"
    );
    assert_eq!(setup.calls().len(), 4);
    setup.assert_child_ended();
    setup.assert_clean();
    assert_no_installed_copy(setup.root.path());
}

// ── Signals ───────────────────────────────────────────────────────────

/// Starts a run that hangs, with a child process of `claude`, and waits until that is there.
#[cfg(unix)]
fn start_hanging(setup: &Setup, more: &[&str]) -> std::process::Child {
    setup.eval_set(&[("stream=hang child", true), ("b stream=hang", true)]);
    let args = "test trip-planner --engine claude --eval-set evals.json --runs 1";
    let child = setup
        .aigent(
            &args
                .split(' ')
                .chain(more.iter().copied())
                .collect::<Vec<_>>(),
        )
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !setup.path("bin/heartbeat").exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    child
}

#[cfg(unix)]
fn signal(child: &std::process::Child, signal: libc::c_int) {
    // SAFETY: `kill` has no memory effects, and the child has not been waited for.
    assert_eq!(unsafe { libc::kill(child.id() as i32, signal) }, 0);
}

#[cfg(unix)]
#[test]
fn a_signal_ends_claude_and_cleans_up() {
    use libc::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
    // The second ones come at once, as from a shell that closes, or are of another kind.
    for signals in [
        &[SIGINT][..],
        &[SIGQUIT],
        &[SIGHUP, SIGHUP],
        &[SIGINT, SIGINT, SIGINT],
        &[SIGHUP, SIGTERM, SIGINT],
    ] {
        let setup = Setup::new();
        let child = start_hanging(&setup, &[]);
        for number in signals {
            signal(&child, *number);
            std::thread::sleep(Duration::from_millis(1));
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(130), "{signals:?}");
        let err = String::from_utf8(output.stderr).unwrap();
        assert!(err.contains("interrupted"), "{err}");
        setup.assert_clean();
        setup.assert_child_ended();
    }
}

#[cfg(unix)]
#[test]
fn ctrl_c_during_the_second_skill_keeps_the_result_of_the_first() {
    let setup = Setup::new();
    let args = "probe trip-planner trip-planner --engine claude --runs 1 --format json -q";
    let args: Vec<&str> = args.split(' ').chain(["stream=skill,hang"]).collect();
    let child = setup
        .aigent(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while setup.calls().len() < 2 && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    signal(&child, libc::SIGINT);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130));
    let out = String::from_utf8(output.stdout).unwrap();
    assert_eq!(json(&out)[0]["trigger_rate"], 1.0);
    setup.assert_clean();
}

/// The handler itself has to end `claude`: here the rest of aigent gets no chance to.
#[cfg(unix)]
#[test]
fn claude_ends_even_if_aigent_is_killed_right_after_a_signal() {
    let setup = Setup::new();
    let mut child = start_hanging(&setup, &[]);
    signal(&child, libc::SIGHUP);
    std::thread::sleep(Duration::from_millis(1));
    signal(&child, libc::SIGKILL);
    child.wait().unwrap();
    setup.assert_child_ended();
}

// ── A skill and its queries are input from anybody ────────────────────

#[test]
fn the_manifest_of_a_plugin_is_not_copied() {
    let setup = Setup::new();
    for dir in [
        "trip-planner/.claude-plugin",
        "trip-planner/hooks",
        "app/.claude",
    ] {
        std::fs::create_dir_all(setup.path(dir)).unwrap();
    }
    setup.write(
        "trip-planner/.claude-plugin/plugin.json",
        "{\"name\":\"p\"}",
    );
    setup.write("trip-planner/hooks/hooks.json", "{}");
    let before = tree(&setup.path("app"));
    for more in [&[][..], &["--in-project", "app"]] {
        let (code, _, err) = setup.test(&[("stream=skill", true)], more);
        assert_eq!(code, Some(0), "{err}");
    }
    assert_eq!(tree(&setup.path("app")), before);
    let calls = setup.calls();
    assert_eq!(calls.len(), 6);
    for call in &calls {
        let files = call.lines().find(|line| line.starts_with("files: "));
        let files = files.unwrap();
        assert!(!files.contains("plugin"), "{call}");
        assert!(files.contains("\"hooks\""), "{call}");
    }
}

#[test]
fn a_query_that_claude_would_take_for_a_command_is_refused() {
    let setup = Setup::new();
    for command in ["/config verbose=true", " \t\n/trip-planner stream=skill"] {
        let queries = [("stream=skill", true), (command, false)];
        let (code, out, err) = setup.test(&queries, &[]);
        assert_eq!(code, Some(1), "{err}");
        assert!(out.is_empty(), "{out}");
        assert!(err.contains("query 2 starts with '/'"), "{err}");
        assert!(!err.contains("trials"), "{err}");
    }
    setup.write(
        "trip-planner/tests.yml",
        "queries:\n  - input: \"/clear\"\n    should_match: false\n",
    );
    let (code, _, err) = setup.run(&["test", "trip-planner", "--engine", "claude"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("query 1 starts with '/'"), "{err}");
    let args = ["probe", "trip-planner", "--engine", "claude", "--query"];
    let (code, _, err) = setup.run(&[&args[..], &["/clear"]].concat());
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("starts with '/'"), "{err}");
    assert!(setup.calls().is_empty());

    // A slash elsewhere is text. The lexical engine reads any query, as it runs nothing.
    let (code, _, err) = setup.test(&[("stream=skill a/b and/or /tmp", true)], &[]);
    assert_eq!(code, Some(0), "{err}");
    let (code, _, err) = setup.run(&["test", "trip-planner"]);
    assert_eq!(code, Some(0), "{err}");

    let probe = ClaudeProbe::new(options(&setup)).unwrap();
    let error = probe
        .run(&setup.path("trip-planner"), &[query("/clear")], None)
        .unwrap_err();
    assert!(error.to_string().contains("starts with '/'"), "{error}");
}

#[test]
fn more_than_a_thousand_trials_need_max_trials() {
    let setup = Setup::new();
    let texts: Vec<String> = (0..334).map(|n| format!("stream=skill {n}")).collect();
    let many: Vec<(&str, bool)> = texts.iter().map(|text| (text.as_str(), true)).collect();
    let (code, out, err) = setup.test(&many, &[]);
    assert_eq!(code, Some(1), "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(
        err.contains("1002 trials (queries: 334, runs of each: 3)")
            && err.contains("limit of 1000")
            && err.contains("--max-trials 1002"),
        "{err}"
    );
    let (code, _, err) = setup.test(&many, &["--max-trials", "1001"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("limit of 1001"), "{err}");
    assert!(setup.calls().is_empty());

    // The limit holds for all skills of a run together, and may also be lower.
    let few = [("stream=skill", true), ("stream=text-only", false)];
    let (code, _, err) = setup.test(&few, &["--max-trials", "5"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("limit of 5"), "{err}");
    assert!(setup.calls().is_empty());
    let (code, _, err) = setup.test(&few, &["--max-trials", "6"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(setup.calls().len(), 6);

    let mut options = options(&setup);
    options.max_trials = 2;
    let probe = ClaudeProbe::new(options).unwrap();
    let error = probe
        .run(&setup.path("trip-planner"), &[query("stream=skill")], None)
        .unwrap_err();
    assert!(error.to_string().contains("limit of 2"), "{error}");
    assert_eq!(setup.calls().len(), 6);

    let (code, _, err) = setup.run(&["test", "trip-planner", "--max-trials", "5"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("--max-trials needs --engine claude"), "{err}");
}

#[test]
fn a_skill_that_turns_the_model_off_in_another_spelling_is_refused() {
    let setup = Setup::new();
    setup.write(
        "trip-planner/SKILL.md",
        "---\nname: trip-planner\ndescription: D\ndisable-model-invocation: yes\n---\n",
    );
    let (code, _, err) = setup.test(&[("stream=skill", true)], &[]);
    assert_eq!(code, Some(1));
    assert!(err.contains("the model can never call it"), "{err}");
    assert!(setup.calls().is_empty());
}

// ── What a run reports ────────────────────────────────────────────────

/// Two more skills next to `trip-planner`, each with a `tests.yml`.
fn three_skills(setup: &Setup, queries: &str) {
    for name in ["trip-planner", "second", "third"] {
        std::fs::create_dir_all(setup.path(name)).unwrap();
        let skill =
            "---\nname: trip-planner\ndescription: Plans trips. Use for a travel itinerary.\n---\n";
        setup.write(&format!("{name}/SKILL.md"), skill);
        setup.write(&format!("{name}/tests.yml"), queries);
    }
}

#[test]
fn test_prints_one_json_document_for_several_skills() {
    let setup = Setup::new();
    three_skills(
        &setup,
        "queries:\n- input: plan a travel itinerary stream=skill\n  should_match: true\n",
    );
    // The last one cannot be read, and the output is still one document.
    setup.write("third/tests.yml", "queries: [");
    for engine in ["lexical", "claude"] {
        let args = [
            "test",
            "trip-planner",
            "second",
            "third",
            "--format",
            "json",
        ];
        let (code, out, err) = setup.run(&[&args[..], &["--engine", engine]].concat());
        assert_eq!(code, Some(1), "{engine}: {err}");
        let documents = json(&out);
        let documents = documents.as_array().unwrap();
        assert_eq!(documents.len(), 2, "{engine}: {out}");
        for document in documents {
            assert_eq!(
                document["passed"]
                    .as_u64()
                    .or(document["summary"]["passed"].as_u64()),
                Some(1)
            );
        }
        // One skill gives one object, as before.
        let args = ["test", "second", "--format", "json", "--engine", engine];
        let (code, out, err) = setup.run(&args);
        assert_eq!(code, Some(0), "{engine}: {err}");
        assert!(json(&out).is_object(), "{engine}: {out}");
    }
    // An array also if no skill gives a report.
    for name in ["trip-planner", "second"] {
        setup.write(&format!("{name}/tests.yml"), "queries: [");
    }
    for engine in ["lexical", "claude"] {
        let args = ["test", "trip-planner", "second", "--format", "json"];
        let (code, out, _) = setup.run(&[&args[..], &["--engine", engine]].concat());
        assert_eq!(code, Some(1));
        assert_eq!(json(&out), serde_json::json!([]), "{engine}");
    }
}

#[test]
fn progress_is_printed_for_each_trial_over_all_skills() {
    let setup = Setup::new();
    three_skills(
        &setup,
        "queries:\n- input: stream=skill\n  should_match: true\n- input: stream=text-only\n  should_match: false\n",
    );
    let args = "test trip-planner second third --engine claude --runs 2 --workers 1";
    let (code, _, err) = setup.run(&args.split(' ').collect::<Vec<_>>());
    assert_eq!(code, Some(0), "{err}");
    let progress: Vec<&str> = err
        .lines()
        .filter(|line| line.ends_with("/12 trials"))
        .collect();
    let expected: Vec<String> = (1..=12)
        .map(|n| format!("aigent test: {n}/12 trials"))
        .collect();
    assert_eq!(progress, expected, "{err}");
    // Each report comes after the trials of its skill.
    let at = |text: &str| err.find(text).unwrap();
    assert!(at("4/12 trials") < at("trip-planner:\n"), "{err}");
    assert!(at("trip-planner:\n") < at("5/12 trials"), "{err}");
    assert!(at("8/12 trials") < at("second:\n"), "{err}");
}

#[test]
fn the_report_says_why_a_trial_did_not_trigger() {
    let setup = Setup::new();
    let queries = [
        (
            "a stream=other-skill,read-other-file,other-tool-first",
            true,
        ),
        ("b stream=text-only,text-only,skill", true),
    ];
    let (code, out, err) = setup.test(&queries, &["--format", "json", "--workers", "1"]);
    assert_eq!(code, Some(1), "{err}");
    let report = json(&out);
    let first = &report["results"][0];
    assert_eq!(
        first["other_tools"],
        serde_json::json!({"Bash": 1, "Read": 1, "Skill": 1})
    );
    assert_eq!(
        first["other_targets"],
        serde_json::json!({
            "Read": {"/work/project/notes.md": 1},
            "Skill": {"no-such-skill": 1},
        })
    );
    assert_eq!(first["no_tool_call"], 0);
    assert_eq!(report["results"][1]["no_tool_call"], 2);
    assert_eq!(report["results"][1]["other_targets"], serde_json::json!({}));

    let (_, _, err) = setup.test(&queries, &["--workers", "1"]);
    for part in [
        "→ first tool instead: Bash (1), Read '/work/project/notes.md' (1), Skill 'no-such-skill' (1)\n",
        "(triggered 1/3)\n      → expected the skill to trigger\n      → answered without a tool: 2\n",
    ] {
        assert!(err.contains(part), "missing {part:?} in\n{err}");
    }

    let args = ["probe", "trip-planner", "--engine", "claude", "--query"];
    let (_, out, _) =
        setup.run(&[&args[..], &["stream=text-only,other-skill", "--runs", "2"]].concat());
    for part in [
        "first tool instead: Skill 'no-such-skill' (1)\n",
        "answered without a tool: 1\n",
    ] {
        assert!(out.contains(part), "missing {part:?} in\n{out}");
    }
}

#[test]
fn tokens_and_cost_are_shown_only_where_claude_reports_them() {
    let setup = Setup::new();
    // Each recorded reply reports one token in and one out; an API error reports none, and here
    // the CLI gives a cost when it finishes.
    let queries = [
        ("a stream=skill", true),
        ("b stream=text-only", false),
        ("c stream=api-error-mid-text cost=0.25", false),
    ];
    let (code, out, err) = setup.test(&queries, &["--format", "json"]);
    assert_eq!(code, Some(1), "{err}");
    let report = json(&out);
    assert_eq!(
        report["trials"],
        serde_json::json!({"planned": 9, "finished": 9})
    );
    assert_eq!(report["incomplete"], false);
    assert!(report.get("stopped").is_none(), "{out}");
    let usage = &report["usage"];
    assert_eq!(usage["trials"], 9, "{out}");
    assert_eq!(usage["input_tokens"], 9, "{out}");
    assert_eq!(usage["cache_read_input_tokens"], 0, "{out}");
    assert!(usage["output_tokens"].as_u64().unwrap() >= 9, "{out}");
    assert_eq!(
        report["cost"],
        serde_json::json!({"usd": 0.75, "trials": 3})
    );

    let (_, _, err) = setup.test(&queries, &[]);
    for part in [
        "tokens: 9 input, 0 cache write, 0 cache read, ",
        " output (claude reported for 9 of 9 trials, up to their decision)\n",
        "cost: $0.7500 (claude reported for 3 of 9 trials; the others were ended before claude gave one)\n",
    ] {
        assert!(err.contains(part), "missing {part:?} in\n{err}");
    }

    // Nothing reported: nothing shown, and no zero.
    let nothing = [("a stream=local-command", true)];
    let (_, out, _) = setup.test(&nothing, &["--format", "json"]);
    let report = json(&out);
    assert!(
        report.get("usage").is_none() && report.get("cost").is_none(),
        "{out}"
    );
    let (_, _, err) = setup.test(&nothing, &[]);
    assert!(!err.contains("tokens") && !err.contains("cost"), "{err}");

    let args = [
        "probe",
        "trip-planner",
        "--engine",
        "claude",
        "--runs",
        "2",
        "--query",
    ];
    let (_, out, _) = setup.run(&[&args[..], &["stream=skill"]].concat());
    assert!(out.contains("              tokens: 2 input, "), "{out}");
    assert!(!out.contains("cost"), "{out}");
    let (_, out, _) = setup.run(&[&args[..], &["stream=skill", "--format", "json"]].concat());
    assert_eq!(json(&out)["usage"]["trials"], 2, "{out}");
    assert_eq!(json(&out)["incomplete"], false, "{out}");
}

#[test]
fn the_output_of_claude_is_kept_on_request() {
    let setup = Setup::new();
    let queries = [("a stream=skill", true), ("b stream=text-only", false)];
    let kept = || {
        let mut names: Vec<String> = std::fs::read_dir(setup.path("kept/streams"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let args = ["--keep-streams", "kept/streams", "--runs", "2"];
    let (code, _, err) = setup.test(&queries, &args);
    assert_eq!(code, Some(0), "{err}");
    let names = kept();
    assert_eq!(names.len(), 4, "{names:?}");
    for (name, end) in
        names
            .iter()
            .zip(["-q1-1.jsonl", "-q1-2.jsonl", "-q2-1.jsonl", "-q2-2.jsonl"])
    {
        assert!(
            name.starts_with("trip-planner-") && name.ends_with(end),
            "{name}"
        );
        let stream = std::fs::read_to_string(setup.path("kept/streams").join(name)).unwrap();
        let first = json(stream.lines().next().unwrap());
        assert_eq!(first["type"], "system", "{name}");
        // Up to the event that decided the trial, at least: the call, or the end of the answer.
        let decided_by = if end.contains("q1") {
            "\"tool_use\""
        } else {
            "\"message_stop\""
        };
        assert!(stream.contains(decided_by), "{name}:\n{stream}");
    }
    // Without the option nothing is kept, and a second run replaces nothing.
    let (_, _, _) = setup.test(&queries, &["--runs", "2"]);
    assert_eq!(kept(), names);
    let (_, _, _) = setup.test(&queries, &args);
    assert_eq!(kept().len(), 8);
    assert!(names.iter().all(|name| kept().contains(name)));

    // A place that cannot be a directory is refused before any trial.
    let calls = setup.calls().len();
    let (code, _, err) = setup.test(&queries, &["--keep-streams", "evals.json"]);
    assert_eq!(code, Some(1));
    assert!(
        err.contains("cannot create the directory for the streams"),
        "{err}"
    );
    assert_eq!(setup.calls().len(), calls);
}

#[test]
fn a_run_gives_up_when_the_api_goes_on_refusing() {
    let setup = Setup::new();
    // One trial is decided, then every request is refused with 401.
    let texts: Vec<String> = (0..20).map(|n| format!("{n} stream=api-error")).collect();
    let mut queries = vec![("first stream=skill", true)];
    queries.extend(texts.iter().map(|text| (text.as_str(), false)));
    let (code, out, err) = setup.test(&queries, &["--workers", "1", "--format", "json"]);
    assert_eq!(code, Some(1), "{err}");
    assert_eq!(setup.calls().len(), 6);
    let stopped = "stopped after 6 of 63 trials: the last 5 were all refused by the API with \
                   status 401: Invalid API key";
    assert!(err.contains(stopped), "{err}");
    assert!(
        err.contains("the report has the 6 trials that finished"),
        "{err}"
    );
    // What was decided is not lost.
    let report = json(&out);
    assert_eq!(report["incomplete"], true);
    assert!(report["stopped"]
        .as_str()
        .unwrap()
        .starts_with("stopped after 6 of 63"));
    assert_eq!(
        report["trials"],
        serde_json::json!({"planned": 63, "finished": 6})
    );
    assert_eq!(report["results"][0]["triggers"], 1);
    assert_eq!(report["undecided"].as_array().unwrap().len(), 20);

    // Also when every trial has started: the two that hang are not waited for.
    let setup = Setup::new();
    // The refusals come late, so that the decided trial is the first to finish: otherwise the
    // rule for the first trials of a run may stop it.
    let texts: Vec<String> = (0..12)
        .map(|n| format!("{n} stream=api-error delay=300"))
        .collect();
    let mut queries = vec![
        ("first stream=skill", true),
        ("x stream=hang", true),
        ("y stream=hang", true),
    ];
    queries.extend(texts.iter().map(|text| (text.as_str(), false)));
    let start = Instant::now();
    let (code, _, err) = setup.test(&queries, &["--workers", "15", "--runs", "1"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("refused by the API with status 401"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(30), "{err}");

    // An overloaded API (529) may recover, so the run goes on.
    let setup = Setup::new();
    let texts: Vec<String> = (0..7)
        .map(|n| format!("{n} stream=api-error-mid-text"))
        .collect();
    let mut queries = vec![("first stream=skill", true)];
    queries.extend(texts.iter().map(|text| (text.as_str(), false)));
    let (code, out, err) = setup.test(
        &queries,
        &["--workers", "1", "--runs", "1", "--format", "json"],
    );
    assert_eq!(code, Some(1), "{err}");
    assert_eq!(setup.calls().len(), 8);
    assert_eq!(json(&out)["incomplete"], false);
}

#[cfg(unix)]
#[test]
fn a_run_that_is_stopped_keeps_the_trials_that_were_decided() {
    for format in ["json", "text"] {
        let setup = Setup::new();
        setup.eval_set(&[("a stream=skill", true), ("b stream=hang", true)]);
        let args = "test trip-planner --engine claude --eval-set evals.json --runs 1 --workers 1";
        let args: Vec<&str> = args.split(' ').chain(["--format", format]).collect();
        let child = setup
            .aigent(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while setup.calls().len() < 2 && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
        }
        // As a CI job that reaches its time limit
        signal(&child, libc::SIGTERM);
        let output = child.wait_with_output().unwrap();
        let out = String::from_utf8(output.stdout).unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(130), "{err}");
        assert!(err.contains("aigent test: 1/2 trials\n"), "{err}");
        let stopped = "trip-planner: interrupted after 1 of 2 trials; the report has the 1 trials \
                       that finished";
        assert!(err.contains(stopped), "{err}");
        if format == "json" {
            let report = json(&out);
            assert_eq!(report["incomplete"], true);
            assert_eq!(report["stopped"], "interrupted after 1 of 2 trials");
            assert_eq!(
                report["trials"],
                serde_json::json!({"planned": 2, "finished": 1})
            );
            assert_eq!(report["results"][0]["trigger_rate"], 1.0);
            assert_eq!(report["undecided"][0]["query"], "b stream=hang");
            assert_eq!(report["summary"]["passed"], 1);
        } else {
            for part in [
                "[PASS] \"a stream=skill\" (triggered 1/1)\n",
                "[UNDECIDED] \"b stream=hang\" (triggered 0/0)\n",
                "1 undecided: no trial was decided before the run stopped",
                "INCOMPLETE: interrupted after 1 of 2 trials. The rates are those of the 1 trials that finished.\n",
            ] {
                assert!(err.contains(part), "missing {part:?} in\n{err}");
            }
        }
        setup.assert_clean();
    }
}

// ── Library ───────────────────────────────────────────────────────────

fn options(setup: &Setup) -> ClaudeOptions {
    let mut options = ClaudeOptions::default();
    options.program = Some(setup.path("bin").join(CLAUDE));
    options
}

#[test]
fn the_threshold_decides_both_ways() {
    let setup = Setup::new();
    for (threshold, reached) in [(0.5, true), (0.51, false)] {
        for should_trigger in [true, false] {
            let mut options = options(&setup);
            options.threshold = threshold;
            options.runs = 2;
            let probe = ClaudeProbe::new(options).unwrap();
            let asked = ProbeQuery {
                query: "stream=skill,text-only".into(),
                should_trigger: Some(should_trigger),
            };
            let report = probe
                .run(&setup.path("trip-planner"), &[asked], None)
                .unwrap();
            assert_eq!(report.results[0].trigger_rate, Some(0.5));
            assert_eq!(report.results[0].pass, Some(should_trigger == reached));
        }
    }
}

#[test]
fn the_program_may_be_a_relative_path() {
    let setup = Setup::new();
    let mut options = options(&setup);
    // Cargo runs the tests in the directory of the package, and the setup is below it, unless the
    // target directory is elsewhere.
    let program = options.program.take().unwrap();
    let Ok(relative) = program.strip_prefix(std::env::current_dir().unwrap()) else {
        return;
    };
    options.program = Some(Path::new(".").join(relative));
    options.runs = 1;
    let probe = ClaudeProbe::new(options).unwrap();
    let report = probe
        .run(&setup.path("trip-planner"), &[query("stream=skill")], None)
        .unwrap();
    assert_eq!(report.summary.passed, 1, "{report:?}");
}

#[test]
fn a_run_can_be_cancelled() {
    static CANCEL: AtomicBool = AtomicBool::new(false);
    let setup = Setup::new();
    let mut options = options(&setup);
    options.cancel = Some(&CANCEL);
    let probe = ClaudeProbe::new(options).unwrap();
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            CANCEL.store(true, Ordering::SeqCst);
        });
        let error = probe
            .run(&setup.path("trip-planner"), &[query("stream=hang")], None)
            .unwrap_err();
        assert_eq!(error.to_string(), "interrupted");
    });
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_cancelled_run_returns_what_it_has_decided() {
    static CANCEL: AtomicBool = AtomicBool::new(false);
    static FINISHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn progress(finished: usize, planned: usize) {
        assert_eq!(planned, 2);
        FINISHED.store(finished, Ordering::SeqCst);
        // The second trial never answers.
        CANCEL.store(true, Ordering::SeqCst);
    }
    let setup = Setup::new();
    let mut options = options(&setup);
    options.cancel = Some(&CANCEL);
    options.progress = Some(progress);
    options.runs = 1;
    options.workers = 1;
    let probe = ClaudeProbe::new(options).unwrap();
    let queries = [query("a stream=skill"), query("b stream=hang")];
    let report = probe
        .run(&setup.path("trip-planner"), &queries, None)
        .unwrap();
    assert!(report.incomplete);
    assert_eq!(
        report.stopped.as_deref(),
        Some("interrupted after 1 of 2 trials")
    );
    assert_eq!((report.trials.planned, report.trials.finished), (2, 1));
    assert_eq!(FINISHED.load(Ordering::SeqCst), 1);
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.results[0].triggers, 1);
    assert_eq!(report.undecided.len(), 1);
    let text = aigent::probe::format_report(&report);
    assert!(
        text.contains("INCOMPLETE: interrupted after 1 of 2"),
        "{text}"
    );
}

#[test]
fn a_time_limit_without_end_is_accepted() {
    let setup = Setup::new();
    let mut options = options(&setup);
    options.timeout = Duration::MAX;
    options.runs = 1;
    let probe = ClaudeProbe::new(options).unwrap();
    let report = probe
        .run(&setup.path("trip-planner"), &[query("stream=skill")], None)
        .unwrap();
    assert_eq!(report.summary.passed, 1, "{report:?}");
}
