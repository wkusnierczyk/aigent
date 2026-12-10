# aigent — Development Guide

## Overview

Rust library + CLI + Claude Code plugin for managing AI agent skill definitions (SKILL.md files).
Implements the [Anthropic agent skill specification](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/best-practices).

## Project Structure

```
src/
├── lib.rs          # Library root, re-exports the public API
├── main.rs         # CLI entry point (clap); subcommands in cli/
├── cli/            # One module per subcommand (validate, build, score, test, probe, ...)
├── errors.rs       # AigentError (thiserror)
├── models.rs       # SkillProperties (serde)
├── parser.rs       # SKILL.md frontmatter parser (serde_yaml_ng)
├── validator.rs    # Metadata and directory validator
├── linter.rs       # Semantic lint checks
├── scorer.rs       # Quality scoring
├── fixer.rs        # Auto-fix of validation issues
├── formatter.rs    # SKILL.md formatter
├── diagnostics.rs  # Diagnostic type shared by validator, linter, structure
├── structure.rs    # Skill directory structure checks
├── conflict.rs     # Conflict detection between skills
├── tester.rs       # Skill activation probing
├── test_runner.rs  # Fixture-based test runner
├── trigger_set.rs  # skill-creator trigger eval sets (run, import, export)
├── probe/          # Model-backed trigger probe: claude.rs (event streams), install.rs, policy.rs, process.rs
├── prompt.rs       # XML prompt generation
├── assembler.rs    # Skill assembly into plugins
├── evals/          # Eval case folders: T001 to T022 (parse, rules, graders, fix, js_regex, legacy)
├── llm/            # LLM provider trait, detection, providers/ (anthropic, google, ollama, openai)
├── builder/        # Skill builder: deterministic, llm, template
├── plugin/         # Plugin validation (manifest, agent, command, hooks, cross-checks)
├── yaml_guard.rs   # Limits on untrusted YAML, checked before parsing
└── fs_util.rs      # Internal file helpers
tests/              # cli.rs, plugin.rs, evals.rs, eval_fixes.rs, anthropics_skills.rs, fixtures/
docs/               # api, cli, library, plugin, development, plan-skill-creator-gaps
skills/             # Claude Code plugin skills (aigent-builder, -scorer, -tester, -validator)
```

## Commands

```bash
cargo build                         # Build debug
cargo build --release               # Build release
cargo test                          # Run all tests
cargo clippy -- -D warnings         # Lint (warnings = errors)
cargo fmt                           # Format code
cargo fmt --check                   # Check formatting
```

## Architecture

- **Error handling**: `thiserror` enum `AigentError` with `Result<T>` alias. No `unwrap()` in library code.
- **Serialization**: `serde` derive macros for YAML/JSON. `#[serde(rename)]` for kebab-case fields.
- **CLI**: `clap` derive macros with `#[command(subcommand)]`.
- **Unicode**: `unicode-normalization` crate for NFKC.
- **Version**: compile-time `env!("CARGO_PKG_VERSION")`, single source of truth in Cargo.toml.

## Coding Conventions

- Idiomatic Rust: use `Result<T, E>`, pattern matching, iterators
- No `unwrap()` or `expect()` in `src/lib.rs` and modules — propagate errors with `?`
- `expect()` allowed in static initializers (e.g., `LazyLock<Regex>`) for compile-time invariants
- `unwrap()` allowed in tests and `main.rs` for known-safe operations
- `#[must_use]` on functions returning values that shouldn't be ignored
- Public items must have doc comments (`///`)

## Workflow

- Each release has a `release:<version>` label; the integration branch is `dev-<version>`.
- Issue branches are `<issue>-<kind>-<slug>`, in work trees under `../aigent.wt/`.
- PRs are squash-merged into `dev-<version>`, never into `main` (the owner fast-forwards `main` and tags).
- PR titles and commit subjects carry no issue number; the PR body has `Closes #N`.
- `CHANGES.md` and the version are edited only by the release notes PR.

## Milestones

Project tracked at: https://github.com/users/wkusnierczyk/projects/39

M1 to M15: done. M16: Publish. M17: Eval Interop (releases 0.8.0 to 0.10.0, see
`docs/plan-skill-creator-gaps.md`). M18: LLM Controls (0.11.0).
