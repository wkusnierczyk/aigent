# Changes

## [0.12.0] — 2026-12-10

Hardening, from a review of the whole code base: commands that rewrite files no longer damage them, skills and plugins are treated as untrusted input, dependencies with known advisories are updated, and model calls are limited and explained. Several fixes change behaviour that a script may rely on; they are marked **Breaking**.

Data safety:

- `format` no longer drops or moves frontmatter lines, no longer sorts body lines into the header, keeps Markdown hard line breaks and leaves fenced code alone. **Breaking:** it fails (exit 1) for a file whose frontmatter does not parse (#265)
- `validate --apply-fixes` and `check --apply-fixes` change only the `name` and `description` values: never the body, comments or line endings, and never into invalid YAML (#265)
- `upgrade --apply` no longer breaks a flow-style or indented header and keeps CRLF line endings. **Breaking:** `applied` in its JSON is `true` only when the file was written (#265)
- Every rewrite is checked before it is written and goes through a temporary file; a file edited since it was read is not overwritten (#265)
- `build` no longer empties a skill whose folder is also the destination, works with its defaults (`.` into `./dist`), and replaces each built skill folder as a whole (#263)
- **Breaking:** `build` keeps an existing `.claude-plugin/plugin.json`, with a warning; it writes nothing and exits 1 when a requested skill cannot be read, has a name that is unsafe as a folder name, or shares its name with another skill; `--validate` validates before anything reaches the output (#263)
- `init --template` no longer replaces existing files or writes through a symlink; `new` leaves nothing behind when it fails. `init` and `new` write all files or none (#269)
- **Breaking:** `prompt` and `doc` exit 1 and write nothing when no skill could be read; they used to replace an existing `--output` file with an empty result. `prompt --output` exits 3 when the file cannot be written (#271)

Untrusted skills and plugins:

- Devices, FIFOs and folders in place of a file are refused wherever aigent reads, and no read exceeds 1 MiB; before, such a file could exhaust memory or make a command wait forever (#264)
- `test --generate` never writes through a symlink named `tests.yml` (#264)
- Text output escapes control characters and direction marks in names, descriptions, diagnostics, folder names, diffs and model replies, so a skill cannot change the terminal or print lines that look like results. JSON output is unchanged (#271)
- `prompt --format yaml` is written by the YAML library (**Breaking:** the layout differs, the data does not); `prompt --format markdown` and `doc` write each value as one line; `doc` writes locations as the paths were given (#271)
- `--engine claude` leaves a skill's `.claude-plugin` folder out of the copy it installs, and refuses queries that start with `/` (#262)
- **Breaking:** `--engine claude` refuses a run of more than 1,000 trials unless `--max-trials` allows it (#262)
- **Breaking:** `validate-plugin` reports a string in the manifest whose key names a credential, or that looks like a provider's token (P008); a manifest that passed can now fail (#267)
- `validate-plugin` fails (P014) when a component folder cannot be read, instead of passing without having looked; S007 and T021 report skill and eval folders that were not checked (#264)
- W004 warns about control characters in a name or description (#273)

Dependencies, installer and release:

- Dependencies with known advisories are updated (rustls, rustls-webpki, webpki-roots, serde_json); `Cargo.lock` is audited weekly (#266)
- `install.sh` stops when the checksum of the archive cannot be verified, and shows the error when the installed binary does not start (#266)
- The release workflow publishes to crates.io only after all platform builds and the GitHub release, and stops when the tag does not match the version; GitHub Actions are pinned to commit hashes; `SECURITY.md` added (#266)

LLM providers:

- Calls end after 120 seconds (300 for Ollama, 10 to connect); answers with status 429 or 5xx are tried again, at most twice (#268)
- A reply cut off at the output limit, or a refusal, is an error; the partial text is no longer used (#268)
- A failed call shows the provider's reason, for example `HTTP 400: Your credit balance is too low` (#268)
- An empty `OPENAI_API_BASE` no longer hides `OPENAI_BASE_URL`; with either set, the provider is named `OpenAI-compatible server at <host>`; `OLLAMA_HOST` without a scheme works (#268)
- `new` prints the provider and model it uses, checks the name and the target before calling a model, and falls back to the deterministic text, with a warning, when an answer breaks the specification (#269)
- **Breaking:** `new --dir <dir>` without `--name` names the skill after the folder (#269)
- The `aigent-builder` skill pre-approves only `aigent --no-llm new`, so it cannot spend on a provider without a permission prompt (#267)

Model-backed runs (`--engine claude`):

- Progress (`n/total trials`) on standard error (#270)
- A run that is stopped by Ctrl-C, a signal or repeated failures prints the report of the trials that finished, marked incomplete (#270)
- Reports name the other skill or file that the model took first, count the trials answered without a tool, and show tokens and, where `claude` reports it, cost; `--keep-streams <dir>` keeps the output of `claude` for each trial (#270)
- A run stops when five trials in a row are refused with the same status 401, 403 or 429 (#270)
- **Breaking:** `test --format json` with several skills prints one JSON array, for both engines (#270)

Checks:

- **Breaking:** the lexical `probe` score counts each query word once and is at most 1.0; scores that counted several synonyms of one word drop, so a `min_score` or `strength` in `tests.yml` can now fail (#273)
- **Breaking:** text output of `validate`, `check`, `validate-plugin` and `probe` ends each finding with its code in brackets and shows its suggestion on the next line (#273)
- `validate`, `validate .` and `validate SKILL.md` inside a skill folder check that the name matches the folder name (E009), as a full path does (#273)
- `allowed-tools` as a YAML list is read by every command (W003 under the `standard` target). **Breaking:** `validate` reports a `license` or `allowed-tools` of the wrong type as an error (E019, E020), as `check` did (#273)
- `check` runs the cross-skill conflict checks, as `validate` does; a folder given twice is checked once. **Breaking:** C001 is one finding for each name and lists the locations; at most 50 C002 findings are listed, with a count of the rest (#273)
- Conflict checks and `test` are much faster on large inputs: `validate --recursive` over 2,000 skills takes 0.2 s (was 1.5 s) (#273)
- **Breaking:** `score` of a folder that does not exist is an error (it gave 50/100) (#273)
- **Breaking:** `validate-plugin` reports an unknown `model` of an agent or command as a warning; `fable`, `inherit` and full model IDs are accepted; length limits count characters, not bytes (#267)
- `validate --watch` shows the last state after a burst of changes, watches the paths it was given, notices skills added later and folders that come back, and runs the same checks as `validate`. **Breaking:** `--watch --format json` is rejected (#274)
- A closed output pipe (`aigent ... | head -1`) ends the run quietly with exit code 141 (#271)

Library:

- **Breaking:** `fix_content` returns a `Result`; `assemble_plugin` returns an error for a skill it cannot build; `build_skill` returns `AlreadyExists` for an existing extra file and honours `SkillSpec.template`; `ClaudeProbe::run` returns a report with `incomplete` set for a stopped run; `Diagnostic`'s `Display` escapes control characters (#263, #265, #269, #270, #271)
- New: `frontmatter::replace_field`, `replace_file_text`, `diagnostics::escape_lines`, `Diagnostic::to_text`, `probe::check_queries`, `ClaudeOptions::max_trials`, `progress` and `keep_streams`. `discover_skills` is deprecated in favour of `discover_skills_verbose` (#262, #265, #270, #271, #273)

## [0.11.0] — 2026-12-10

LLM controls: one switch that keeps every command away from the configured LLM provider, and an `upgrade` that can ask it for improvements.

- **Breaking:** `--no-llm` is a global option and goes before the subcommand: `aigent --no-llm new ...`. After `new` it is an error that says so (#225)
- `upgrade --llm` asks the configured LLM provider for a better description (U004), and reports a description that does not match the body (U005), missing examples (U006) and a body to split (U007). It shows a diff and changes nothing without `--apply`; only a description that passes the checks can be applied (#229)
- `upgrade --rules` selects the rules to run (#229)
- Line breaks and control characters in a query are escaped in the text output of `test` and `probe`, so that an eval set cannot fake result lines (#241)
- `--in-project` no longer fails when another run in the project ends at the same moment (#249)

Library:

- New: `llm` (the provider trait, the providers and `resolve_provider`; the old paths under `builder` still work), `llm_upgrade` (`review_skill` and others), `frontmatter`, `parse_skill`, `fix_content` (#225, #229)

## [0.10.0] — 2026-12-10

Real triggers: `probe` and `test` can ask Claude itself whether it calls a skill. Word overlap stays the default and stays free.

Model-backed trials:

- `probe --engine claude` and `test --engine claude` install a copy of the skill, ask Claude each query through the `claude` CLI, and report how often it calls the skill. **This costs money or plan usage**: queries × runs trials, each at least one model call. aigent prints the number first; no setting or variable turns it on (#231)
- Options `--runs`, `--threshold`, `--workers`, `--model` and `--timeout`; the JSON output of `test` has the shape that skill-creator's `improve_description.py` reads (#231)
- The tools that the model asks for are denied. aigent refuses to start where managed settings would prevent that, and stops if a tool has run (#231)
- Failed and timed-out trials are not counted as "not triggered", unlike in skill-creator's `run_eval.py` (#219, #231)
- `--in-project <dir>` runs the trials among the skills of a project, and removes its copy at the end (#232)

Trigger queries:

- `test --generate --llm` drafts 8 to 10 trigger queries and 8 to 10 near-misses with the configured LLM provider. Review them before use (#224)
- The hint on `lexical-unreliable` queries names `--engine claude` (#231)

Documentation and plugin:

- [aigent and skill-creator compared](docs/skill-creator.md), with a recommended pipeline and what each step costs (#236)
- New bundled skill `aigent-tester`, which asks before anything that costs money (#236)
- The `aigent-builder` skill pre-approves `aigent new`, `init` and `validate` only, instead of every `aigent` command, which would now include model-backed trials (#236)

Library:

- New: `probe` (`ClaudeProbe`, `ClaudeOptions`, `ProbeReport` and others), `generate_fixture_llm`, `LlmProvider::label`
- **Breaking:** `AigentError` has the new variants `Probe` and `ProbeStopped` (#231)

## [0.9.0] — 2026-12-10

Eval files: aigent checks and repairs the eval cases that `claude plugin eval` runs, shares trigger queries with skill-creator, and follows the plugin layout of Claude Code.

Eval cases:

- `validate --evals` checks the eval cases of a skill before a run costs anything, with the codes T001 to T022, measured against `claude plugin eval` (#213)
- **Breaking:** `check` and `validate-plugin` check eval cases too, so a skill with an `evals/` folder can get new diagnostics, and exit 1 for a case that cannot run. A suite of another tool gives a single info line (#213)
- `--apply-fixes` repairs eval cases where there is one right answer: it quotes `schema_version`, stages `files/`, adds a placeholder grader and moves a late settings block to the top (#223)
- `--structure` no longer reports the `evals/` folder as nested too deep (#215)

Trigger queries:

- `test --eval-set` runs a skill-creator trigger eval set, `--import` merges one into `tests.yml`, and `--export` writes `tests.yml` out as one (#210, #230)
- `test` marks queries that word overlap cannot judge as `lexical-unreliable`, in text and JSON (#211)

Plugins:

- **Breaking:** `build` writes the manifest to `.claude-plugin/plugin.json`, where Claude Code reads it, instead of `plugin.json` (#233)
- **Breaking:** `validate-plugin` reads the standard layout, which it used to reject: `.claude-plugin/plugin.json` (optional) and `hooks/hooks.json`. A manifest or hooks file in the plugin root gives a warning. Labels in the output are paths from the plugin root (#233)
- **Breaking:** a hooks file needs the top-level `hooks` key, and component paths in the manifest must start with `./`, as in Claude Code (#233)
- `validate-plugin` checks the hooks and files that the manifest names, knows the current hook events, and checks skills with the `claude-code` target (#233)
- The plugin's hook validates eval cases when a file under `evals/` is edited (#218), and now shows errors to Claude, which never saw them before (#221)

Other fixes:

- Extreme nesting or alias expansion in YAML gives an error at once instead of a hang (#226)
- The drift report names codes whose number of occurrences changed (#230)

Library:

- New: `evals` (`validate_cases`, `check_cases`, `fix_cases`, `EvalCase` and others), `run_eval_set`, `import_eval_set`, `export_eval_set`, `PluginLayout`, `PluginFile`, `validate_hook_events`
- **Breaking:** `TestCaseResult` has the new field `lexical_unreliable` (#211); the component fields of `PluginManifest` are JSON values (#233)

## [0.8.0] — 2026-12-10

Ground truth: the checks, fixtures and wording brought up to what Anthropic's skills, spec and tools look like now.

- **Breaking:** `probe` reports a lexical match instead of an activation: the label `Activation:` is now `Lexical match:`, with new descriptions for STRONG, WEAK and NONE (#202)
- **Breaking:** `probe --format json` renames the field `activation` to `lexical_match`; its values are unchanged (#202)
- `docs/cli.md` says what the probe score does and does not predict: it is the same on every model and does not tell whether Claude will use a skill (#202)
- `--target claude-code` knows `when_to_use`, `arguments`, `disallowed-tools`, `effort`, `background`, `paths` and `shell` (#201)
- `--target standard` no longer warns about the spec field `metadata` (#201)
- Default LLM models: `claude-sonnet-5-5`, `gpt-6.2-sol`, `gemini-4-hydrogen`, `gemma4`; the README points to the constants (#204)
- Fix the Anthropic and Google providers failing when a response starts with a thinking block or a part without text (#204)
- Align the `Validation:` line of `probe` with the other fields (#200)
- Document the directories that `init` and `new` scaffold, and `--minimal` (#199)
- The published crate no longer contains images and test fixtures: 161 KiB instead of 4.3 MiB (#208)
- Integration tests run against `anthropics/skills@c82f95b` and compare each skill's diagnostic codes with a recorded list (#205)
- Weekly workflow that reports when `aigent check` gives different results on `anthropics/skills` HEAD (#209)
- Tests for the bundled skills (#203) and for symlink and permission checks on Windows (#206)
- CI runs on `dev-*` branches (#198)

## [0.7.1] — 2026-02-24

- M14 finalization: SEC-4, SEC-5, SEC-6, version.sh fix (#172)

## [0.7.0] — 2026-02-23

- Improve probe/score semantics (#171)
- [SEC-4] Reject path traversal (`..`) in plugin.json path overrides (P011, Error) (#151)
- P006 (absolute path) now short-circuits, no longer also emitting P007
- [SEC-5] Enforce 1 MiB file size limit in all plugin validators (#152)
- [SEC-6] Re-check file type before write-back in fixer and formatter (#153)
- Fix non-portable `\n` in sed replacement in `version.sh`

## [0.6.10] — 2026-02-23

- Improve probe/score semantics: Snowball stemmer, synonym expansion, graduated scoring, proportional structural scoring, shared trigger phrases (#168)
- **Breaking:** Probe scores change due to improved stemmer, synonym expansion, and graduated trigger/name scoring
- **Breaking:** Score totals change due to proportional structural scoring (10 per check instead of all-or-nothing 60)
- Add integration tests against anthropics/skills repo (#167)

## [0.6.9] — 2026-02-23

- Clarify upgrade scope: [fix]/[info] tags, rule IDs, --dry-run (#165)

## [Unreleased]

- Clarify upgrade scope: `[fix]`/`[info]` tags, rule IDs (U001–U003), `--dry-run` flag, docs (#163)
- **Breaking:** `upgrade --format json` now emits structured suggestion objects (`code`, `kind`, `message`) instead of bare strings
- **Breaking:** `upgrade` now exits 0 when only informational suggestions remain (previously exited 1 for any suggestion)

## [0.6.8] — 2026-02-23

- Automate Homebrew formula updates on release (#162)

## [0.6.7] — 2026-02-23

- Clarify expect() policy for static regex initializers (#161)

## [0.6.6] — 2026-02-23

- Modularize main.rs into src/cli/ modules (#159)

## [0.6.5] — 2026-02-23

- Remove dev/ from repo, move plugin-dev.md to docs/ (#157)
- Address review items #1, #6, #8: tagline, See also, README split (#156)

## [0.6.4] — 2026-02-23

- Add demo video and README embed (#155)

## [0.6.3] — 2026-02-23

- Improve --help output: sort commands, show 'format' as primary name (#150)

## [0.6.2] — 2026-02-23

- Fix upgrade --apply adding non-spec fields that regress score (#146)
- Fix build output to pass validate-plugin (#145)
- Fix probe output: wrap long values aligned to value column (#144)
- Add Homebrew install instructions to README (#140)

## [0.6.1] — 2026-02-22

- Migrate license from MIT to Apache 2.0 (#133)

## [0.6.0] — 2026-02-22

- M15: Plugin component validation (#130)

## [0.5.0] — 2026-02-22

- Move build matrix table from CI to release section in README (#127)
- Add `release` subcommand to version.sh (#126)
- Default to current directory when no skill path is given (#125)
- Fix version.sh: case-sensitive heading match and missing verification (#123)
- Show diff in `format --check` output (#122)
- Add `properties` as alias for `read-properties` (#121)

## [0.4.1] — 2026-02-22

### Changed

- Comprehensive README rewrite: added agent skills introduction, expanded
  CLI reference with exit codes table, command flags, severity levels,
  validation targets, and release workflow instructions; fixed incorrect
  exit code documentation for `validate` and `check`; added backward
  compatibility aliases table with `fmt` → `format`; added safer
  install-script alternative; moved hard-coded date out of section
  headings (#107)


## [0.4.0] — 2026-02-21

### Breaking

- `read_body()` now returns `Result<String>` instead of `String`, propagating
  IO and parse errors instead of silently returning an empty string (#88)

### Added

- Symlink safety: new `fs_util` module with `is_regular_file()`,
  `is_regular_dir()`, `is_symlink()` helpers; all file-system walks use
  symlink-safe checks; `S005` diagnostic for symlinks in skill dirs (#87)
- Path traversal guard: `S006` diagnostic rejects `..` components in
  reference links (#89)
- File size cap: `read_file_checked()` helper rejects files exceeding
  1 MiB, preventing memory exhaustion (#90)
- Discovery error collection: `discover_skills_verbose()` and
  `collect_skills_verbose()` collect warnings instead of silently
  skipping unreadable paths; CLI commands print warnings to stderr (#91, #92)
- CRLF normalization in formatter: `format_content()` normalizes `\r\n`
  to `\n` before byte-offset arithmetic (#94)
- Recursion depth limits (10 levels) in `copy_dir_recursive` and
  `discover_skills_recursive` to prevent stack overflow (#96)
- Pre-tokenized Jaccard similarity in conflict detection eliminates
  per-pair allocation in the O(n²) loop (#95)
- Formatter comment anchoring: standalone YAML comments stay in position
  during key reordering instead of traveling with the preceding key (#103)
- Unified `scripts/version.sh` with `show`, `set`, and `bump` subcommands,
  replacing `scripts/bump-version.sh` (#102)

### Fixed

- TOCTOU race in `build_skill()` and `init_skill()`: replaced
  check-then-write with atomic `create_new(true)` (#93)

## [0.3.0] — 2026-02-21

### Breaking

- Renamed CLI subcommands: `validate` → `check`, `generate` → `new`,
  `format` → `fmt`, `to-prompt` → `prompt` (#76)
- Old names (`validate`, `generate`, `format`, `lint`) retained as hidden
  aliases for backward compatibility, but may be removed in a future release
- `tester` scoring formula changed to weighted combination:
  name 15%, description 25%, trigger 20%, doc-comment 40% (#79)
- `CheckResult` now uses distinct `fail_label` for pass/fail display (#78)

### Added

- `build` subcommand: assemble one or more skills into a Claude Code plugin
  artifact with `plugin.json`, reference files, and structured warnings (#83)
- `test` subcommand: fixture-based skill testing with YAML test suites,
  `--generate` for auto-generating fixtures, and `--min-score` threshold (#84)
- `fmt` subcommand: canonical SKILL.md formatting — key reordering, trailing
  whitespace removal, blank line collapsing, idempotent output (#76)
- `upgrade --full`: combined `--apply` + `--suggest` in a single pass (#80)
- `check` superset command: runs `validate` + `lint` together, replacing
  separate invocations (#76)
- `AssembleWarning` public type for structured build warnings
- `scripts/bump-version.sh`: portable version bump across Cargo.toml,
  plugin.json, CHANGES.md, and Cargo.lock (#82)

### Changed

- `upgrade --apply` uses YAML AST-preserving insertion for metadata blocks,
  handling partial metadata, comments, and custom indentation correctly (#81)
- `BuildResult` includes structured `warnings` vec instead of `eprintln` (#45)
- `read_body()` deduplicated into `parser.rs` as single source of truth (#82)

### Fixed

- Path traversal validation in assembler (`is_unsafe_name`) rejects `..`
  components and absolute paths
- JSON injection prevented: plugin.json generation uses `serde_json` instead
  of string formatting
- `formatter` handles empty frontmatter without panicking
- `main.rs` exit codes: `test --generate` and `fmt` properly track errors
- `main.rs` parse error diagnostics shown in `check --no-validate`
- Delimiter matching uses `trim_end()` for robustness
- Doc-comment activation thresholds corrected to 0.4/0.15 in tester
- `bump-version.sh` uses portable `sedi()` wrapper for GNU/BSD sed

## [0.2.3] — 2026-02-20

### Added

- `score` command: rate skills 0–100 against a best-practices checklist
  (structural 60pts + quality 40pts)
- `test` command: simulate skill activation with query matching
- `upgrade` command: detect and apply missing best-practice fields
  (`compatibility`, trigger phrases)
- `doc` command: generate skill catalogs with diff-aware output
- `init` command: scaffold new skill directories from templates
- `lint` subcommand and `--lint` flag for semantic quality checks (I001–I005)
- `--structure` flag for directory structure validation (S001–S004)
- Cross-skill conflict detection (name, description, tool overlap)
- Watch mode (`--features watch`) for live re-validation on file changes
- JSON output format (`--format json`) for CI integration
- Claude Code plugin skill: `aigent-scorer`
- Comprehensive README with command examples and scoring documentation

### Changed

- Multi-skill prompt generation with `to-prompt` accepting multiple directories
- Builder supports building from existing SKILL.md files

### Fixed

- Jaccard similarity now case-insensitive (matching doc comment contract)
- `doc` catalog resolves `entry.location` to parent directory correctly
- `upgrade --apply` handles partial metadata blocks (inserts missing keys
  under existing `metadata:` rather than skipping)
- Windows CI: platform-specific script permission checks (`#[cfg(unix)]`)

## [0.1.0] — 2026-02-20

### Added

- Core library: error types (`AigentError`), data model (`SkillProperties`),
  YAML frontmatter parser, skill directory validator, XML prompt generator,
  and skill builder
- CLI tool with subcommands: `validate`, `read-properties`, `to-prompt`,
  `build`, `init`
- Full compliance with the
  [Anthropic agent skill specification](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/best-practices):
  name/description validation, XML tag rejection, reserved word checks,
  Unicode NFKC normalization, body-length warnings
- Dual-mode skill builder: deterministic (zero-config) and LLM-enhanced
  (Anthropic, OpenAI, Google, Ollama) with per-function graceful fallback
- Claude Code plugin with two skills (`aigent-builder`, `aigent-validator`)
  operating in hybrid CLI/prompt-only mode
- Install script (`install.sh`) for non-Rust users
- `--about` flag displaying project info from compile-time metadata
- Cross-platform support: Linux (x86_64, aarch64), macOS (x86_64, aarch64),
  Windows (x86_64)
- CI pipeline: formatting, linting, testing, release builds on all platforms
- Release workflow: automated GitHub Releases and crates.io publishing on tag push
