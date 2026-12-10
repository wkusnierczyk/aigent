# Development

> Back to [README](../README.md)

- [Prerequisites](#prerequisites)
- [Setup](#setup)
- [Optional tooling](#optional-tooling)
- [Common tasks](#common-tasks)
- [Project structure](#project-structure)
- [Versioning](#versioning)
- [Milestones](#milestones)
- [Roadmap](#roadmap)
- [CI/CD and release workflows](#cicd-and-release-workflows)
  - [Continuous integration](#continuous-integration)
  - [Development flow](#development-flow)
  - [Release workflow](#release-workflow)

## Prerequisites

- [Rust](https://www.rust-lang.org/tools/install) (stable toolchain)
- `cargo` (included with Rust)

## Setup

```bash
git clone https://github.com/wkusnierczyk/aigent.git
cd aigent
cargo build
```

## Optional tooling

```bash
cargo install cargo-edit            # Adds `cargo set-version` for release versioning
```

## Common tasks

```bash
cargo build                         # Build (debug)
cargo build --release               # Build (release)
cargo test                          # Run all tests
cargo test --test anthropics_skills -- --ignored  # Run integration tests (anthropics/skills)
cargo clippy -- -D warnings         # Lint (warnings as errors)
cargo clippy --all-targets --all-features -- -D warnings  # Lint tests and the `watch` feature too
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features  # Build the docs, broken links fail
cargo package --locked              # Build the crate as `cargo publish` would upload it
cargo fmt                           # Format code
cargo fmt --check                   # Check formatting
```

## Project structure

```
src/
├── lib.rs                          # Library root — re-exports public API
├── errors.rs                       # Error types (thiserror)
├── models.rs                       # SkillProperties (serde)
├── parser.rs                       # SKILL.md frontmatter parser (serde_yaml_ng)
├── validator.rs                    # Metadata and directory validator
├── linter.rs                       # Semantic lint checks
├── fixer.rs                        # Auto-fix for fixable diagnostics
├── diagnostics.rs                  # Structured diagnostics with error codes
├── prompt.rs                       # Multi-format prompt generation
├── scorer.rs                       # Quality scoring with pass/fail labels (0–100)
├── structure.rs                    # Directory structure validation
├── conflict.rs                     # Cross-skill conflict detection
├── tester.rs                       # Lexical-match probe with weighted scoring
├── formatter.rs                    # SKILL.md formatting (canonical key order, whitespace)
├── assembler.rs                    # Skill-to-plugin assembly
├── test_runner.rs                  # Fixture-based testing (tests.yml)
├── trigger_set.rs                  # skill-creator trigger eval sets: run, import, export
├── frontmatter.rs                  # Byte-preserving edits of SKILL.md frontmatter
├── llm_upgrade.rs                  # LLM review of a skill (upgrade --llm)
├── fs_util.rs                      # Symlink-safe filesystem helpers
├── yaml_guard.rs                   # Limits on untrusted YAML, checked before parsing
├── main.rs                         # CLI entry point (clap)
├── llm/
│   ├── mod.rs                      # LlmProvider trait, provider detection, resolve_provider
│   ├── prompt.rs                   # Helpers for prompts with skill text and JSON answers
│   └── providers/                  # Anthropic, OpenAI, Google, Ollama
├── probe/
│   ├── mod.rs                      # Model-backed probe: options, trials, report
│   ├── claude.rs                   # Trigger decision from a `claude -p` event stream
│   ├── install.rs                  # Copy of the skill under a unique name
│   ├── policy.rs                   # Settings that interfere with the hook that denies tools
│   └── process.rs                  # Process trees and Ctrl-C (system calls)
├── evals/
│   ├── mod.rs                      # Eval case discovery, EvalCase, public API
│   ├── parse.rs                    # prompt.md, case.yaml and grader files
│   ├── rules.rs                    # Rules about folders, settings and paths
│   ├── graders.rs                  # Rules about graders
│   ├── fix.rs                      # Fixes for --apply-fixes
│   ├── js_regex.rs                 # Regexes that JavaScript cannot compile
│   └── legacy.rs                   # The older evals.json format
├── plugin/
│   ├── mod.rs                      # Plugin module declarations
│   ├── manifest.rs                 # plugin.json manifest validation
│   ├── hooks.rs                    # hooks.json validation
│   ├── layout.rs                   # Where the manifest and the components are
│   ├── agent.rs                    # Agent file (.md) validation
│   ├── command.rs                  # Command file (.md) validation
│   └── cross.rs                    # Cross-component consistency checks
└── builder/
    ├── mod.rs                      # Build pipeline orchestration
    ├── deterministic.rs            # Heuristic name/description/body generation
    ├── llm.rs                      # LLM generation functions (trait re-exported from crate::llm)
    ├── template.rs                 # Template for init command
    └── util.rs                     # Internal utilities
```

## Versioning

Version is stored in `Cargo.toml` (single source of truth) and read at compile
time via `env!("CARGO_PKG_VERSION")`.

## Milestones

**Status:** Implementation complete (M1–M15).

Project tracked at
[github.com/users/wkusnierczyk/projects/39](https://github.com/users/wkusnierczyk/projects/39).

| Milestone | Title | Status |
|:---------:|-------|:------:|
| M1 | Project Scaffolding | ✅ |
| M2 | Errors and Models | ✅ |
| M3 | Parser | ✅ |
| M4 | Validator | ✅ |
| M5 | Prompt | ✅ |
| M6 | CLI | ✅ |
| M7 | Builder | ✅ |
| M8 | Main Module and Documentation | ✅ |
| M9 | Claude Code Plugin | ✅ |
| M10 | Improvements and Extensions | ✅ |
| M11 | Builder and Prompt Enhancements | ✅ |
| M12 | Ecosystem and Workflow | ✅ |
| M13 | Enhancements | ✅ |
| M14 | SRE Review | ✅ |
| M15 | Plugin Ecosystem Validation | ✅ |
| M16 | Publish | Planned |
| M17 | Eval Interop ([plan](plan-skill-creator-gaps.md)) | Planned |
| M18 | LLM Controls | Planned |

## Roadmap

See [open issues](https://github.com/wkusnierczyk/aigent/issues) for planned work.

Planned: [closing the skill-creator gaps](plan-skill-creator-gaps.md) — eval case-folder
validation, interop with skill-creator's trigger eval sets, an opt-in model-backed
trigger probe, and refreshed `anthropics/skills` fixtures (M17, releases 0.8.0 to 0.10.0).

Notable: [#131](https://github.com/wkusnierczyk/aigent/issues/131) — modular CLI
redesign with subcommand groups (`aigent skill ...`, `aigent plugin ...`) for
when additional AI agent domains are supported.

## CI/CD and release workflows

### Continuous integration

The `main` branch is protected: only the owner updates it, by fast-forwarding it to a
finished `dev-<version>` branch. Changes reach `dev-<version>` through squash-merged pull
requests with green CI (see [Development flow](#development-flow)).

Every pull request and push to `main` or a `dev-*` branch runs the CI pipeline on
three OSes (Linux, macOS, Windows).

| Step | Command |
| --- | --- |
| Formatting | `cargo fmt --check` |
| Linting | `cargo clippy --all-targets -- -D warnings`, and again with `--all-features` |
| Testing | `cargo test` |
| Release build | `cargo build --release` |

Three more steps run on Linux only:

| Step | Command |
| --- | --- |
| Tests with the `watch` feature | `cargo test --all-features` |
| Docs, warnings as errors | `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features` |
| Package | `cargo package --locked` |
| Integration tests | `cargo test --test anthropics_skills -- --ignored` |

`cargo package --locked` builds the crate from the files that `cargo publish` would upload,
with `Cargo.lock` as committed, so a missing file or a stale lockfile shows up in a pull
request and not at release time.

Integration tests run aigent against the Apache 2.0-licensed skills of the
[Anthropic skill collection](https://github.com/anthropics/skills)
(18 skills and the template, pinned snapshot in `tests/fixtures/anthropics-skills/`).
They are gated with `#[ignore]` and do not run in default `cargo test`.

The diagnostic codes that `aigent check` reports for each skill are recorded in
`tests/fixtures/anthropics-skills/expected.json`. When a rule or a skill changes on
purpose, rewrite the file and review its diff:

```bash
UPDATE_EXPECTED=1 cargo test --test anthropics_skills -- --ignored codes_match_expected
```

The `PIN` file next to it names the upstream commit and describes how to update the snapshot.

### Recorded `claude -p` streams

The tests of `src/probe/claude.rs` run over streams in `tests/fixtures/streams/`, recorded by
`scripts/record-streams.py` from the installed Claude Code CLI against a local stub of the API, so
they cost nothing. The `README.md` next to them says how to record them again for a newer CLI.

### Tests of `--engine claude`

No test may reach the real `claude`, because that costs money. `tests/claude_engine.rs` compiles
`tests/support/fake_claude.rs` with `rustc` and runs `aigent` with a `PATH` that holds only this
stand-in. It replays the recorded streams; words in the query tell it to hang, fail or leave a child
process behind.

Nothing that the model asks for may run during a trial, not even if `claude` goes on after the
decision. `scripts/check-tool-denial.py` checks that with the installed CLI and the stub of the
API (macOS only, no model is called). Run it when you record the streams for a newer CLI, and when
you change `src/probe/settings.json` or the arguments of `claude`.

### Upstream drift

`.github/workflows/drift.yml` runs weekly (Monday, 05:17 UTC) and on demand. It builds aigent,
clones `anthropics/skills` HEAD, and compares `aigent check` with the snapshot through
`scripts/drift.sh`. Skills under `excluded` in `expected.json` are ignored.

`aigent check` also checks the eval cases of every skill that has an `evals/` folder (the T-codes
appear in the same JSON output), so the job needs no separate `validate --evals` step: a skill
whose cases start to fail shows up as a changed set of codes.

```bash
scripts/drift.sh <aigent-binary> <clone-of-anthropics-skills>   # Markdown report on stdout
```

The report lists added, removed and changed skills (`+I001` and `-E007` mark codes that appeared
and disappeared), the upstream commit against the one in `PIN`, and skills whose `LICENSE.txt`
changed. Exit status: 0 no drift, 1 drift, 2 the comparison could not run (aigent crashed, or
printed nothing usable). Names from the clone are reduced to `[A-Za-z0-9._-]` in the report.

On drift the workflow opens one issue labelled `upstream-drift`, or updates it if one is open; it
never fails the build for drift, only when the comparison cannot run. A manual run
(`workflow_dispatch`) has a `dry-run` input, on by default, that writes the report to the job
summary only. Refresh the snapshot as described in `PIN` and close the issue.

Scheduled workflows run only from the default branch: the workflow becomes active once the
release that adds it reaches `main`.

### Dependencies and actions

- `.github/workflows/audit.yml` runs `cargo audit` weekly (Monday, 05:41 UTC) and on demand,
  not on pull requests. It fails when a version in `Cargo.lock` has a known vulnerability;
  the fix is usually `cargo update`, in a pull request of its own. Like the drift workflow,
  it is active once it is on `main`.
- `.github/dependabot.yml` asks Dependabot for weekly updates of the crates and of the
  GitHub Actions. Dependabot opens its pull requests against `main`: retarget each one to
  the current `dev-<version>` branch before merging.
- Every action is pinned to a commit hash, with the version in a comment
  (`uses: actions/checkout@<hash> # v4.4.0`); `tests/supply_chain.rs` fails on a tag. To pin
  a new action, resolve its tag with `gh api repos/<owner>/<repo>/git/ref/tags/<tag>`
  (for an annotated tag, follow it to the commit). `dtolnay/rust-toolchain` is pinned to a
  commit of its `master` branch and takes `toolchain: stable` as an input.
- `ureq` is held below 3.6 in `Cargo.toml`: later versions use `aws-lc-rs` for TLS, which
  needs a C toolchain and CMake wherever the crate is built. Raising it needs a release
  build of all five targets.
- Vulnerability reports: see [`SECURITY.md`](../SECURITY.md).

### Development flow

Work is organized by release:

- Each issue carries a `release:<version>` label and belongs to a milestone.
- Each release has an integration branch `dev-<version>` (for example `dev-0.8.0`),
  cut from `main`, or from the previous `dev-*` branch while that one is still unreleased.
- Each issue is worked on a branch named `<issue>-<kind>-<slug>`
  (for example `174-infra-ci-dev-branches`), where `<kind>` is one of feature, bug,
  cleanup, docs, test, infra, spike.
- Issue branches are opened as pull requests into `dev-<version>`, never into `main`,
  and are squash-merged there once CI is green. CI runs on `dev-*` branches too.
- The release notes PR (version bump and `CHANGES.md`) is merged last.
- The owner then fast-forwards `main` to `dev-<version>` and tags the release.

`scripts/version.sh release`, which commits to `main`, tags and pushes in one step, does
not fit this flow: do not use it. See [Release workflow](#release-workflow).

### Release workflow

The last pull request into `dev-<version>` writes the `CHANGES.md` entry and sets the
version in every file that carries it (`Cargo.toml`, `plugin.json`, `README.md`, `Cargo.lock`):

```bash
./scripts/version.sh set 0.8.0
```

The owner then fast-forwards `main` and pushes the tag:

```bash
git fetch origin
git push origin origin/dev-0.8.0:main
git tag -s v0.8.0 -m 0.8.0 origin/dev-0.8.0
git push origin v0.8.0
```

Once the `v*` tag is pushed, the release workflow runs:

| Architecture | OS | Full name |
| --- | --- | --- |
| x86_64 | linux | `x86_64-unknown-linux-gnu` |
| aarch64 | linux | `aarch64-unknown-linux-gnu` (via `cross`) |
| x86_64 | macos | `x86_64-apple-darwin` |
| aarch64 | macos | `aarch64-apple-darwin` |
| x86_64 | windows | `x86_64-pc-windows-msvc` |

| Step | Action |
| --- | --- |
| Test | Compare the tag with the version in `Cargo.toml`, then the full test suite and `cargo package --locked` on Ubuntu |
| Build | Cross-compile the five targets above |
| Release | Create GitHub Release with changelog, binary assets and `checksums.txt` |
| Publish | Publish to [crates.io](https://crates.io/crates/aigent) |
| Homebrew | Update the formula in the tap |

Each step waits for the one before it (Homebrew, like Publish, waits for Release). Publishing
to crates.io cannot be undone, so it runs only after every platform build and the GitHub
release succeeded; a tag that does not match `Cargo.toml` stops the workflow in its first job.

`install.sh` installs only an archive whose SHA-256 matches `checksums.txt` of the release.
It stops when the file or the entry is missing.
