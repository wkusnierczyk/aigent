use std::fs;
use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use assert_cmd::Command;

/// Return a `Command` for the `aigent` binary built by Cargo.
fn aigent() -> Command {
    cargo_bin_cmd!("aigent")
}

// ── Self-validation tests ───────────────────────────────────────────

#[test]
fn validate_builder_skill() {
    aigent()
        .args(["validate", "skills/aigent-builder/"])
        .assert()
        .success();
}

#[test]
fn validate_validator_skill() {
    aigent()
        .args(["validate", "skills/aigent-validator/"])
        .assert()
        .success();
}

#[test]
fn validate_plugin_passes_on_this_repository() {
    let output = aigent()
        .args(["validate-plugin", ".", "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let paths: Vec<_> = json
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["path"].as_str())
        .collect();
    for path in [
        ".claude-plugin/plugin.json",
        "hooks/hooks.json",
        "skills/aigent-builder",
        "skills/aigent-scorer",
        "skills/aigent-validator",
    ] {
        assert!(paths.contains(&path), "{path} not in {paths:?}");
    }
}

// ── Plugin manifest tests ───────────────────────────────────────────

fn read_plugin_json() -> serde_json::Value {
    let content =
        fs::read_to_string(".claude-plugin/plugin.json").expect("plugin.json should exist");
    serde_json::from_str(&content).expect("plugin.json should be valid JSON")
}

#[test]
fn plugin_json_is_valid() {
    read_plugin_json();
}

#[test]
fn plugin_json_has_name() {
    let json = read_plugin_json();
    assert_eq!(json["name"], "aigent");
}

#[test]
fn plugin_json_has_version() {
    let json = read_plugin_json();
    let version = json["version"]
        .as_str()
        .expect("version should be a string");
    assert!(!version.is_empty(), "version should be non-empty");
}

#[test]
fn plugin_json_has_description() {
    let json = read_plugin_json();
    let desc = json["description"]
        .as_str()
        .expect("description should be a string");
    assert!(!desc.is_empty(), "description should be non-empty");
}

// ── Version sync test ───────────────────────────────────────────────

#[test]
fn plugin_version_matches_cargo_version() {
    let json = read_plugin_json();
    let plugin_version = json["version"].as_str().unwrap();
    let cargo_version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        plugin_version, cargo_version,
        "plugin.json version ({plugin_version}) must match Cargo.toml version ({cargo_version})"
    );
}

#[test]
fn changes_md_has_entry_for_current_version() {
    let content = fs::read_to_string("CHANGES.md").expect("CHANGES.md should exist");
    let cargo_version = env!("CARGO_PKG_VERSION");
    let expected_header = format!("## [{cargo_version}]");
    assert!(
        content.contains(&expected_header),
        "CHANGES.md must contain a '{expected_header}' entry matching Cargo.toml version ({cargo_version})"
    );
}

// ── Skill content tests ─────────────────────────────────────────────

#[test]
fn builder_skill_has_allowed_tools() {
    let props = aigent::read_properties(Path::new("skills/aigent-builder")).unwrap();
    assert!(
        props.allowed_tools.is_some(),
        "builder skill should have allowed-tools"
    );
}

#[test]
fn validator_skill_has_allowed_tools() {
    let props = aigent::read_properties(Path::new("skills/aigent-validator")).unwrap();
    assert!(
        props.allowed_tools.is_some(),
        "validator skill should have allowed-tools"
    );
}

#[test]
fn builder_skill_name_matches_directory() {
    let props = aigent::read_properties(Path::new("skills/aigent-builder")).unwrap();
    assert_eq!(props.name, "aigent-builder");
}

#[test]
fn validator_skill_name_matches_directory() {
    let props = aigent::read_properties(Path::new("skills/aigent-validator")).unwrap();
    assert_eq!(props.name, "aigent-validator");
}

// ── Install script tests ────────────────────────────────────────────

#[test]
fn install_script_exists_and_executable() {
    let path = Path::new("install.sh");
    assert!(path.exists(), "install.sh should exist");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::metadata(path).unwrap().permissions();
        assert!(perms.mode() & 0o111 != 0, "install.sh should be executable");
    }
}

#[test]
fn install_script_has_posix_shebang() {
    let content = fs::read_to_string("install.sh").unwrap();
    assert!(
        content.starts_with("#!/bin/sh"),
        "install.sh should start with #!/bin/sh"
    );
}

// ── M11: Install script checksum verification ──────────────────────

#[test]
fn install_script_has_checksum_verification() {
    let content = fs::read_to_string("install.sh").unwrap();
    assert!(
        content.contains("sha256sum") || content.contains("shasum"),
        "install.sh should reference sha256sum or shasum for checksum verification"
    );
}

#[test]
fn install_script_downloads_checksums_txt() {
    let content = fs::read_to_string("install.sh").unwrap();
    assert!(
        content.contains("checksums.txt"),
        "install.sh should download checksums.txt"
    );
}

// ── M11: Release workflow checksum generation ──────────────────────

#[test]
fn release_workflow_generates_checksums() {
    let content =
        fs::read_to_string(".github/workflows/release.yml").expect("release.yml should exist");
    assert!(
        content.contains("sha256sum"),
        "release.yml should generate SHA256 checksums"
    );
    assert!(
        content.contains("checksums.txt"),
        "release.yml should create checksums.txt"
    );
}

// ── M11: Hooks ─────────────────────────────────────────────────────

#[test]
fn hooks_json_exists_and_valid() {
    let content = fs::read_to_string("hooks/hooks.json").expect("hooks/hooks.json should exist");
    let json: serde_json::Value =
        serde_json::from_str(&content).expect("hooks.json should be valid JSON");
    assert!(json.is_object(), "hooks.json should be a JSON object");
    assert!(
        json.get("hooks").is_some(),
        "hooks.json should have a top-level 'hooks' key"
    );
}

#[test]
fn hooks_json_has_post_tool_use() {
    let content = fs::read_to_string("hooks/hooks.json").unwrap();
    let json: serde_json::Value = serde_json::from_str(&content).unwrap();
    let hooks = json["hooks"]
        .as_object()
        .expect("hooks should be an object");
    assert!(
        hooks.contains_key("PostToolUse"),
        "hooks should contain PostToolUse event"
    );
    let post_tool_use = hooks["PostToolUse"]
        .as_array()
        .expect("PostToolUse should be an array");
    assert!(
        !post_tool_use.is_empty(),
        "PostToolUse should have at least one matcher group"
    );
}

#[test]
fn hooks_json_targets_write_and_edit() {
    let content = fs::read_to_string("hooks/hooks.json").unwrap();
    assert!(
        content.contains("Write") && content.contains("Edit"),
        "hooks should target Write and Edit tools"
    );
}

#[test]
fn hooks_json_reads_input_from_stdin() {
    let content = fs::read_to_string("hooks/hooks.json").unwrap();
    assert!(
        !content.contains("$TOOL_INPUT"),
        "hooks should read input from stdin via jq, not from $TOOL_INPUT env variable"
    );
    assert!(
        content.contains(".tool_input.file_path"),
        "hooks should extract file_path from stdin JSON via jq"
    );
}

// ── M11: Builder skill context:fork ────────────────────────────────

#[test]
fn builder_skill_has_context_fork() {
    let content = fs::read_to_string("skills/aigent-builder/SKILL.md").unwrap();
    assert!(
        content.contains("context: fork"),
        "builder skill should have context: fork"
    );
}

// ── M12: Scorer skill ────────────────────────────────────────────

#[test]
fn validate_scorer_skill() {
    aigent()
        .args([
            "validate",
            "skills/aigent-scorer/",
            "--target",
            "claude-code",
        ])
        .assert()
        .success();
}

#[test]
fn scorer_skill_name_matches_directory() {
    let props = aigent::read_properties(Path::new("skills/aigent-scorer")).unwrap();
    assert_eq!(props.name, "aigent-scorer");
}

#[test]
fn scorer_skill_has_allowed_tools() {
    let props = aigent::read_properties(Path::new("skills/aigent-scorer")).unwrap();
    assert!(
        props.allowed_tools.is_some(),
        "scorer skill should have allowed-tools"
    );
}

#[test]
fn scorer_skill_has_trigger_phrase() {
    let props = aigent::read_properties(Path::new("skills/aigent-scorer")).unwrap();
    let desc_lower = props.description.to_lowercase();
    assert!(
        desc_lower.contains("use when"),
        "scorer skill description should contain trigger phrase"
    );
}

#[test]
fn builder_skill_valid_with_claude_code_target() {
    aigent()
        .args([
            "validate",
            "skills/aigent-builder/",
            "--target",
            "claude-code",
        ])
        .assert()
        .success();
}

// ── Hook command: runs the real command string of hooks.json ────────

/// The shell command of the PostToolUse hook.
#[cfg(unix)]
fn hook_command() -> String {
    let content = fs::read_to_string("hooks/hooks.json").unwrap();
    let json: serde_json::Value = serde_json::from_str(&content).unwrap();
    json["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .expect("the hook should have a command")
        .to_string()
}

/// Find an executable on the real PATH.
#[cfg(unix)]
fn find_tool(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The recorded PostToolUse input of a Write or Edit of `file`.
#[cfg(unix)]
fn hook_input(tool: &str, file: &Path) -> String {
    serde_json::json!({
        "session_id": "recorded",
        "hook_event_name": "PostToolUse",
        "tool_name": tool,
        "tool_input": {"file_path": file.to_string_lossy(), "content": "x"},
        "tool_response": {"success": true},
    })
    .to_string()
}

/// A scratch environment for the hook: a PATH folder holding `dirname`, `jq` (when
/// `with_jq`) and a stand-in `aigent` that logs one argument per line (when `stub`),
/// or the real binary (when `real`).
#[cfg(unix)]
struct HookEnv {
    root: tempfile::TempDir,
    bin: std::path::PathBuf,
    log: std::path::PathBuf,
}

#[cfg(unix)]
impl HookEnv {
    /// `None` when a tool the test needs is not installed.
    fn new(with_jq: bool, aigent_kind: Option<bool>) -> Option<HookEnv> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        fs::create_dir(&bin).unwrap();
        symlink(find_tool("dirname")?, bin.join("dirname")).unwrap();
        if with_jq {
            symlink(find_tool("jq")?, bin.join("jq")).unwrap();
        }
        let log = root.path().join("aigent.log");
        let status = root.path().join("aigent.status");
        match aigent_kind {
            Some(true) => {
                let real = aigent().get_program().to_owned();
                symlink(real, bin.join("aigent")).unwrap();
            }
            Some(false) => {
                let script = bin.join("aigent");
                fs::write(
                    &script,
                    format!(
                        "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done\n\
                         echo stub-out; echo stub-err >&2\n\
                         s=0; [ -f '{}' ] && read -r s < '{}'; exit \"$s\"\n",
                        log.display(),
                        status.display(),
                        status.display()
                    ),
                )
                .unwrap();
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            }
            None => {}
        }
        Some(HookEnv { root, bin, log })
    }

    /// Make the stand-in `aigent` exit with `status`.
    fn set_status(&self, status: i32) {
        fs::write(self.root.path().join("aigent.status"), status.to_string()).unwrap();
    }

    /// Run the hook command with `input` on stdin; returns (success, stdout+stderr).
    fn run(&self, input: &str) -> (bool, String) {
        let (code, stdout, stderr) = self.run_full(input);
        (code == 0, format!("{stdout}{stderr}"))
    }

    /// Run the hook command with `input` on stdin; returns (exit code, stdout, stderr).
    fn run_full(&self, input: &str) -> (i32, String, String) {
        use std::io::Write;
        use std::process::{Command as Proc, Stdio};
        let mut child = Proc::new("/bin/sh")
            .arg("-c")
            .arg(hook_command())
            .env("PATH", &self.bin)
            .current_dir(self.root.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Without jq the hook exits before it reads its input, which may close the pipe first.
        let written = child.stdin.take().unwrap().write_all(input.as_bytes());
        if let Err(e) = written {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
        }
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// The arguments of the stand-in `aigent` calls, one per line.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

/// Make `<root>/<skill>/SKILL.md` and an `evals/case/graders` folder; returns the skill dir.
#[cfg(unix)]
fn hook_skill(root: &Path, skill: &str) -> std::path::PathBuf {
    let dir = root.join(skill);
    fs::create_dir_all(dir.join("evals/case/graders")).unwrap();
    fs::write(dir.join("SKILL.md"), "---\nname: x\ndescription: y\n---\n").unwrap();
    dir
}

#[cfg(unix)]
#[test]
fn hook_validates_the_skill_when_skill_md_is_edited() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let dir = hook_skill(env.root.path(), "my-skill");
    let (ok, _) = env.run(&hook_input("Edit", &dir.join("SKILL.md")));
    assert!(ok);
    assert_eq!(env.calls(), ["validate", "--", &dir.to_string_lossy()]);
}

#[cfg(unix)]
#[test]
fn hook_validates_evals_when_a_file_under_evals_is_edited() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let dir = hook_skill(env.root.path(), "my-skill");
    for file in ["evals/case/prompt.md", "evals/case/graders/g.md"] {
        let (ok, _) = env.run(&hook_input("Write", &dir.join(file)));
        assert!(ok);
    }
    let d = dir.to_string_lossy();
    assert_eq!(
        env.calls(),
        ["validate", "--evals", "--", &d, "validate", "--evals", "--", &d]
    );
}

#[cfg(unix)]
#[test]
fn hook_quotes_paths_with_spaces_and_quotes() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let name = "my 'skill\" $(touch pwned) `touch pwned2` ;x";
    let dir = hook_skill(env.root.path(), name);
    for file in ["SKILL.md", "evals/case/prompt.md"] {
        let (ok, _) = env.run(&hook_input("Edit", &dir.join(file)));
        assert!(ok);
    }
    let d = dir.to_string_lossy().into_owned();
    assert_eq!(
        env.calls(),
        ["validate", "--", &d, "validate", "--evals", "--", &d]
    );
    for pwned in ["pwned", "pwned2"] {
        assert!(!env.root.path().join(pwned).exists());
        assert!(!dir.join(pwned).exists());
    }
}

#[cfg(unix)]
#[test]
fn hook_ignores_unrelated_files() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let dir = hook_skill(env.root.path(), "my-skill");
    fs::create_dir_all(dir.join("scripts/evals")).unwrap();
    // A plugin's own top-level evals/ folder has no SKILL.md above it.
    let plugin_evals = env.root.path().join("plugin/evals/case");
    fs::create_dir_all(&plugin_evals).unwrap();
    for file in [
        dir.join("README.md"),
        dir.join("scripts/run.sh"),
        dir.join("scripts/evals/x.md"),
        dir.join("NOTSKILL.md.bak"),
        plugin_evals.join("prompt.md"),
        std::path::PathBuf::from("relative.md"),
    ] {
        let (ok, text) = env.run(&hook_input("Edit", &file));
        assert!(ok, "{file:?}: {text}");
        assert!(text.is_empty(), "{file:?}: {text}");
    }
    // No file_path at all, and input that is not JSON.
    for input in [r#"{"tool_input": {}}"#, "not json"] {
        let (ok, text) = env.run(input);
        assert!(ok && text.is_empty(), "{input}: {text}");
    }
    assert!(env.calls().is_empty(), "{:?}", env.calls());
}

#[cfg(unix)]
#[test]
fn hook_does_nothing_without_jq_or_aigent() {
    let dir_of = |env: &HookEnv| hook_skill(env.root.path(), "my-skill");
    if let Some(env) = HookEnv::new(false, Some(false)) {
        let dir = dir_of(&env);
        let (ok, text) = env.run(&hook_input("Edit", &dir.join("SKILL.md")));
        assert!(ok && text.is_empty(), "{text}");
        assert!(env.calls().is_empty());
    }
    if let Some(env) = HookEnv::new(true, None) {
        let dir = dir_of(&env);
        for file in ["SKILL.md", "evals/case/prompt.md"] {
            let (ok, text) = env.run(&hook_input("Edit", &dir.join(file)));
            assert!(ok && text.is_empty(), "{text}");
        }
    }
}

#[cfg(unix)]
#[test]
fn hook_reports_eval_diagnostics_of_the_real_binary() {
    let Some(env) = HookEnv::new(true, Some(true)) else {
        return;
    };
    let dir = env.root.path().join("adding-orders");
    fs::create_dir_all(dir.join("evals/orders-total/graders")).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: adding-orders\ndescription: Adds up orders. Use when asked for a total.\n---\nBody.\n",
    )
    .unwrap();
    // A case with no grader.
    fs::write(
        dir.join("evals/orders-total/prompt.md"),
        "Add up the orders.\n",
    )
    .unwrap();

    let (ok, text) = env.run(&hook_input(
        "Edit",
        &dir.join("evals/orders-total/prompt.md"),
    ));
    assert!(!ok, "validation errors exit 2");
    assert!(text.contains("evals/orders-total"), "{text}");
    assert!(text.contains("grader"), "{text}");

    // Editing SKILL.md alone does not check the cases.
    let (_, text) = env.run(&hook_input("Edit", &dir.join("SKILL.md")));
    assert!(!text.contains("grader"), "{text}");
}

#[cfg(unix)]
#[test]
fn hook_shows_validation_errors_to_claude() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let dir = hook_skill(env.root.path(), "my-skill");
    // aigent exits 1: output goes to stderr, nothing to stdout, and the hook exits 2.
    env.set_status(1);
    for file in ["SKILL.md", "evals/case/prompt.md"] {
        let (code, stdout, stderr) = env.run_full(&hook_input("Edit", &dir.join(file)));
        assert_eq!(code, 2, "{file}");
        assert!(stdout.is_empty(), "{stdout}");
        assert_eq!(stderr, "stub-out\nstub-err\n", "{file}");
    }
}

#[cfg(unix)]
#[test]
fn hook_exits_0_for_other_statuses_of_aigent() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let dir = hook_skill(env.root.path(), "my-skill");
    // 0 clean or warnings only, 2 usage error, 101 panic, 127 not runnable, 137 killed.
    for status in [0, 2, 101, 127, 137] {
        env.set_status(status);
        for file in ["SKILL.md", "evals/case/prompt.md"] {
            let (code, stdout, stderr) = env.run_full(&hook_input("Edit", &dir.join(file)));
            assert_eq!(
                (code, stdout.as_str(), stderr.as_str()),
                (0, "", ""),
                "{status} {file}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn hook_exit_codes_without_findings_are_0_and_silent() {
    let Some(env) = HookEnv::new(true, Some(false)) else {
        return;
    };
    let dir = hook_skill(env.root.path(), "my-skill");
    env.set_status(1); // would be reported, if the hook ran aigent
    for input in [
        hook_input("Edit", &dir.join("README.md")),
        r#"{"tool_input": {}}"#.to_string(),
        "not json".to_string(),
    ] {
        let (code, stdout, stderr) = env.run_full(&input);
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (0, "", ""),
            "{input}"
        );
    }
    let Some(no_jq) = HookEnv::new(false, Some(false)) else {
        return;
    };
    let dir = hook_skill(no_jq.root.path(), "my-skill");
    no_jq.set_status(1);
    let (code, stdout, stderr) = no_jq.run_full(&hook_input("Edit", &dir.join("SKILL.md")));
    assert_eq!((code, stdout.as_str(), stderr.as_str()), (0, "", ""));
    let Some(no_aigent) = HookEnv::new(true, None) else {
        return;
    };
    let dir = hook_skill(no_aigent.root.path(), "my-skill");
    let (code, stdout, stderr) = no_aigent.run_full(&hook_input("Edit", &dir.join("SKILL.md")));
    assert_eq!((code, stdout.as_str(), stderr.as_str()), (0, "", ""));
}

/// With the real binary: errors exit 2 on stderr; warnings only, or clean, exit 0.
#[cfg(unix)]
#[test]
fn hook_real_binary_exit_codes() {
    let Some(env) = HookEnv::new(true, Some(true)) else {
        return;
    };
    let dir = env.root.path().join("adding-orders");
    fs::create_dir_all(dir.join("evals/orders-total/graders")).unwrap();
    let skill = |name: &str| {
        format!("---\nname: {name}\ndescription: Adds up orders. Use when asked for a total.\n---\nBody.\n")
    };
    let edit = |file: &str| env.run_full(&hook_input("Edit", &dir.join(file)));

    // Error: the name differs from the folder's (E-code), so validate exits 1.
    fs::write(dir.join("SKILL.md"), skill("other-name")).unwrap();
    let (code, stdout, stderr) = edit("SKILL.md");
    assert_eq!(code, 2, "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.contains("adding-orders") || stderr.contains("other-name"),
        "{stderr}"
    );

    // Clean.
    fs::write(dir.join("SKILL.md"), skill("adding-orders")).unwrap();
    assert_eq!(edit("SKILL.md"), (0, String::new(), String::new()));

    // Eval error: a case with no grader.
    fs::write(
        dir.join("evals/orders-total/prompt.md"),
        "Add up the orders.\n",
    )
    .unwrap();
    let (code, stdout, stderr) = edit("evals/orders-total/prompt.md");
    assert_eq!(code, 2, "{stderr}");
    assert!(
        stdout.is_empty() && stderr.contains("grader"),
        "{stdout}{stderr}"
    );

    // Warnings only (T013 is a warning): the hook stays silent and exits 0.
    let fixtures = Path::new("tests/fixtures/evals/t013-ignored-key/evals/orders-total");
    let case = dir.join("evals/orders-total");
    for name in ["prompt.md", "case.yaml"] {
        fs::copy(fixtures.join(name), case.join(name)).unwrap();
    }
    fs::copy(
        fixtures.join("graders/gives-total.md"),
        case.join("graders/gives-total.md"),
    )
    .unwrap();
    let (code, stdout, stderr) = edit("evals/orders-total/case.yaml");
    assert_eq!((code, stdout.as_str(), stderr.as_str()), (0, "", ""));
    let direct = aigent()
        .args(["validate", "--evals"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(direct.status.success());
    assert!(
        String::from_utf8_lossy(&direct.stderr).contains("T013")
            || String::from_utf8_lossy(&direct.stderr).contains("warning")
    );
}

// ── Tester skill ─────────────────────────────────────────────────

#[test]
fn tester_skill_name_matches_directory() {
    let props = aigent::read_properties(Path::new("skills/aigent-tester")).unwrap();
    assert_eq!(props.name, "aigent-tester");
}

/// Whether a Bash rule of `allowed-tools` approves `command`: `*` matches any text.
fn bash_rule_covers(rule: &str, command: &str) -> bool {
    let mut parts = rule.split('*');
    let Some(mut rest) = command.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let mut is_exact = true;
    for part in parts {
        is_exact = false;
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
        is_exact |= !part.is_empty();
    }
    !is_exact || rest.is_empty()
}

/// A rule such as `Bash(aigent *)` or `Bash(aigent test *)` would also approve
/// `--engine claude` and `--llm`, which cost money or plan usage.
#[test]
fn no_bundled_skill_pre_approves_a_costly_command() {
    for rule in [
        "aigent *",
        "aigent test *",
        "aigent test*",
        "aigent * claude",
        "*",
    ] {
        assert!(
            bash_rule_covers(rule, "aigent test x --engine claude"),
            "{rule}"
        );
    }
    for rule in [
        "aigent new *",
        "command -v *",
        "aigent test",
        "aigent test x",
    ] {
        assert!(
            !bash_rule_covers(rule, "aigent test x --engine claude"),
            "{rule}"
        );
    }

    let rule_pattern = regex::Regex::new(r"Bash(?:\(([^)]*)\))?").unwrap();
    let mut skills = 0;
    for entry in fs::read_dir("skills").unwrap() {
        let props = aigent::read_properties(&entry.unwrap().path()).unwrap();
        skills += 1;
        for found in rule_pattern.captures_iter(&props.allowed_tools.unwrap_or_default()) {
            // `Bash` without a pattern approves everything.
            let rule = found.get(1).map_or("*", |pattern| pattern.as_str());
            for command in [
                "aigent test my-skill --engine claude",
                "aigent test --generate --llm my-skill",
                "aigent probe my-skill --engine claude --query x",
            ] {
                assert!(
                    !bash_rule_covers(rule, command),
                    "{}: {rule} approves {command}",
                    props.name
                );
            }
        }
    }
    assert_eq!(skills, 4);
}

#[test]
fn tester_skill_asks_before_costly_runs() {
    let content = fs::read_to_string("skills/aigent-tester/SKILL.md").unwrap();
    assert!(
        content.contains("Ask the user first")
            && content.contains("--engine claude")
            && content.contains("--llm")
            && content.contains("queries × runs"),
        "the skill must tell Claude to ask before a costly run, with the call count"
    );
}

#[test]
fn validator_skill_points_to_tester_for_engine_claude() {
    let content = fs::read_to_string("skills/aigent-validator/SKILL.md").unwrap();
    assert!(content.contains("--engine claude") && content.contains("aigent-tester"));
}
