//! Checks of the release machinery: the installer, the workflows and the security policy.
//!
//! The installer tests run `install.sh` with a stand-in `curl` first on `PATH`, which serves
//! files from a local folder, so nothing is downloaded.

use std::fs;

use regex::Regex;
use serde_yaml_ng::Value;

const WORKFLOWS: &str = ".github/workflows";

fn workflow(name: &str) -> Value {
    let text = fs::read_to_string(format!("{WORKFLOWS}/{name}")).unwrap();
    serde_yaml_ng::from_str(&text).unwrap()
}

/// The jobs a job waits for, whether `needs` is one name or a list.
fn needs(workflow: &Value, job: &str) -> Vec<String> {
    match &workflow["jobs"][job]["needs"] {
        Value::String(one) => vec![one.clone()],
        Value::Sequence(many) => many
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        _ => Vec::new(),
    }
}

/// All `run` scripts of a workflow, joined.
fn scripts(workflow: &Value) -> String {
    let mut out = String::new();
    if let Some(jobs) = workflow["jobs"].as_mapping() {
        for job in jobs.values() {
            for step in job["steps"].as_sequence().into_iter().flatten() {
                if let Some(run) = step["run"].as_str() {
                    out.push_str(run);
                    out.push('\n');
                }
            }
        }
    }
    out
}

#[test]
fn every_action_is_pinned_to_a_commit() {
    let pinned = Regex::new(r"^[^@\s]+@[0-9a-f]{40} # \S+").unwrap();
    let mut seen = 0;
    for entry in fs::read_dir(WORKFLOWS).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        for line in text.lines() {
            let line = line.trim().trim_start_matches("- ");
            if let Some(action) = line.strip_prefix("uses: ") {
                seen += 1;
                assert!(
                    pinned.is_match(action),
                    "{}: `{action}` is not pinned to a commit hash with the version as a comment",
                    path.display()
                );
            }
        }
    }
    assert!(seen > 0, "no `uses:` line found");
}

#[test]
fn a_pinned_toolchain_action_names_its_toolchain() {
    // Pinned to a commit, `dtolnay/rust-toolchain` no longer takes the toolchain from its ref.
    for entry in fs::read_dir(WORKFLOWS).unwrap() {
        let path = entry.unwrap().path();
        let workflow: Value = serde_yaml_ng::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for job in workflow["jobs"].as_mapping().unwrap().values() {
            for step in job["steps"].as_sequence().unwrap() {
                let uses = step["uses"].as_str().unwrap_or_default();
                if uses.starts_with("dtolnay/rust-toolchain@") {
                    assert_eq!(
                        step["with"]["toolchain"].as_str(),
                        Some("stable"),
                        "{}: no `toolchain: stable`",
                        path.display()
                    );
                }
            }
        }
    }
}

#[test]
fn publishing_waits_for_the_builds_and_the_release() {
    let release = workflow("release.yml");
    assert!(needs(&release, "publish").contains(&"release".to_string()));
    assert!(needs(&release, "release").contains(&"build".to_string()));
    assert!(needs(&release, "build").contains(&"test".to_string()));
}

#[test]
fn the_release_compares_the_tag_with_the_manifest_before_building() {
    let release = workflow("release.yml");
    let steps = release["jobs"]["test"]["steps"].as_sequence().unwrap();
    let check = steps
        .iter()
        .filter_map(|step| step["run"].as_str())
        .find(|run| run.contains("cargo metadata") && run.contains("GITHUB_REF_NAME"));
    assert!(check.is_some(), "no step compares the tag with Cargo.toml");
}

#[test]
fn the_release_keeps_write_access_to_the_job_that_needs_it() {
    let release = workflow("release.yml");
    assert_eq!(release["permissions"]["contents"].as_str(), Some("read"));
    assert_eq!(
        release["jobs"]["release"]["permissions"]["contents"].as_str(),
        Some("write")
    );
}

#[test]
fn ci_covers_all_targets_the_watch_feature_the_docs_and_the_package() {
    let ci = scripts(&workflow("ci.yml"));
    for needle in [
        "cargo clippy --all-targets -- -D warnings",
        "cargo clippy --all-targets --all-features -- -D warnings",
        "cargo test --all-features",
        "cargo doc --no-deps --all-features",
        "cargo package --locked",
    ] {
        assert!(ci.contains(needle), "ci.yml does not run `{needle}`");
    }
    assert!(fs::read_to_string(format!("{WORKFLOWS}/ci.yml"))
        .unwrap()
        .contains("RUSTDOCFLAGS: -D warnings"));
}

#[test]
fn dependencies_are_audited_weekly_and_kept_current() {
    let audit = workflow("audit.yml");
    assert!(audit["on"]["schedule"][0]["cron"].as_str().is_some());
    assert!(audit["on"]["pull_request"].is_null());
    assert!(scripts(&audit).contains("cargo audit"));

    let text = fs::read_to_string(".github/dependabot.yml").unwrap();
    let dependabot: Value = serde_yaml_ng::from_str(&text).unwrap();
    let ecosystems: Vec<&str> = dependabot["updates"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(|update| update["package-ecosystem"].as_str())
        .collect();
    assert!(ecosystems.contains(&"cargo"));
    assert!(ecosystems.contains(&"github-actions"));
}

#[test]
fn the_security_policy_asks_for_private_reports() {
    let policy = fs::read_to_string("SECURITY.md").unwrap();
    assert!(policy.contains("security/advisories/new"));
}

/// `install.sh` against a stand-in `curl`.
#[cfg(unix)]
mod installer {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    const TAG: &str = "v9.9.9";

    /// Serves `$FAKE_RELEASE/<last URL segment>`; the request for the latest release answers
    /// with the redirect that names the tag. A missing file fails as `curl -f` does.
    const FAKE_CURL: &str = r#"#!/bin/sh
out=""; url=""; head=0
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift ;;
    -fsSI) head=1 ;;
    -*) ;;
    *) url="$1" ;;
  esac
  shift
done
if [ "$head" = 1 ]; then
  printf 'HTTP/2 302\r\nlocation: https://github.com/wkusnierczyk/aigent/releases/tag/v9.9.9\r\n\r\n'
  exit 0
fi
file="$FAKE_RELEASE/${url##*/}"
if [ ! -f "$file" ]; then
  echo "curl: (22) The requested URL returned error: 404" >&2
  exit 22
fi
cp "$file" "$out"
"#;

    fn asset() -> String {
        let os = if cfg!(target_os = "macos") {
            "apple-darwin"
        } else {
            "unknown-linux-gnu"
        };
        format!("aigent-{TAG}-{}-{os}.tar.gz", std::env::consts::ARCH)
    }

    fn executable(path: &Path, content: &str) {
        fs::write(path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn sha256(path: &Path) -> String {
        let out = Command::new("sha256sum")
            .arg(path)
            .output()
            .or_else(|_| {
                Command::new("shasum")
                    .args(["-a", "256"])
                    .arg(path)
                    .output()
            })
            .unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_string()
    }

    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        /// A release with one archive that holds `binary` as `aigent`, and no checksums.
        fn new(binary: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for sub in ["bin", "release", "home", "build"] {
                fs::create_dir(dir.path().join(sub)).unwrap();
            }
            executable(&dir.path().join("bin/curl"), FAKE_CURL);
            executable(&dir.path().join("build/aigent"), binary);
            let status = Command::new("tar")
                .arg("czf")
                .arg(dir.path().join("release").join(asset()))
                .arg("-C")
                .arg(dir.path().join("build"))
                .arg("aigent")
                .status()
                .unwrap();
            assert!(status.success());
            Self { dir }
        }

        fn working() -> Self {
            Self::new("#!/bin/sh\necho 'aigent 9.9.9'\n")
        }

        fn archive(&self) -> PathBuf {
            self.dir.path().join("release").join(asset())
        }

        fn checksums(&self, content: &str) {
            fs::write(self.dir.path().join("release/checksums.txt"), content).unwrap();
        }

        fn installed(&self) -> PathBuf {
            self.dir.path().join("home/.local/bin/aigent")
        }

        fn run(&self) -> Output {
            let path = format!(
                "{}:{}",
                self.dir.path().join("bin").display(),
                std::env::var("PATH").unwrap()
            );
            Command::new("sh")
                .arg("install.sh")
                .env("PATH", path)
                .env("HOME", self.dir.path().join("home"))
                .env("FAKE_RELEASE", self.dir.path().join("release"))
                .output()
                .unwrap()
        }
    }

    fn stderr(out: &Output) -> String {
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    #[test]
    fn installs_a_verified_archive() {
        let fixture = Fixture::working();
        fixture.checksums(&format!("{}  {}\n", sha256(&fixture.archive()), asset()));
        let out = fixture.run();
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(String::from_utf8_lossy(&out.stdout).contains("Checksum verified."));
        assert!(fixture.installed().exists());
    }

    #[test]
    fn stops_without_the_checksum_file() {
        let fixture = Fixture::working();
        let out = fixture.run();
        assert!(!out.status.success());
        assert!(stderr(&out).contains("checksums.txt"), "{}", stderr(&out));
        assert!(!fixture.installed().exists());
    }

    #[test]
    fn stops_without_an_entry_for_the_archive() {
        let fixture = Fixture::working();
        fixture.checksums(&format!(
            "{}  aigent-{TAG}-other-target.tar.gz\n",
            sha256(&fixture.archive())
        ));
        let out = fixture.run();
        assert!(!out.status.success());
        assert!(stderr(&out).contains("no checksum"), "{}", stderr(&out));
        assert!(!fixture.installed().exists());
    }

    #[test]
    fn stops_on_a_wrong_checksum() {
        let fixture = Fixture::working();
        fixture.checksums(&format!("{}  {}\n", "0".repeat(64), asset()));
        let out = fixture.run();
        assert!(!out.status.success());
        assert!(stderr(&out).contains("checksum verification failed"));
        assert!(!fixture.installed().exists());
    }

    #[test]
    fn shows_why_the_binary_does_not_start() {
        let fixture = Fixture::new("#!/bin/sh\necho 'cannot start: reason-4711' >&2\nexit 3\n");
        fixture.checksums(&format!("{}  {}\n", sha256(&fixture.archive()), asset()));
        let out = fixture.run();
        assert!(!out.status.success());
        assert!(stderr(&out).contains("reason-4711"), "{}", stderr(&out));
    }
}
