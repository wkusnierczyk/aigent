# API reference

> Back to [README](../README.md)

- [Types](#types)
- [Functions](#functions)
- [Traits](#traits)

Full Rust API documentation with examples is published at
[docs.rs/aigent](https://docs.rs/aigent).

## Types

| Type | Module | Description |
|------|--------|-------------|
| `SkillProperties` | `models` | Parsed skill metadata (name, description, licence, compatibility, allowed-tools). `allowed_tools` is one string; a YAML list in the file is joined with `, ` |
| `SkillSpec` | `builder` | Input specification for skill generation (purpose, optional overrides; without `name` the skill is named after the `output_dir` folder; `template` adds the template's supporting files) |
| `BuildResult` | `builder` | Build output (properties, files written, output directory) |
| `ClarityAssessment` | `builder` | Purpose clarity evaluation result (clear flag, follow-up questions) |
| `Diagnostic` | `diagnostics` | Structured diagnostic with severity, code, message, field, suggestion. Its `Display` is one line with control characters escaped; `to_text(indent)` adds the code in brackets and the suggestion on a line of its own; `message` and the JSON form hold the text as it is |
| `ScoreResult` | `scorer` | Quality score result with structural and semantic categories |
| `TestResult` | `tester` | Lexical-match probe result (match category, score, diagnostics, token cost) |
| `TestSuiteResult` | `test_runner` | Fixture-based test suite result (passed, failed, per-case results) |
| `TestCaseResult` | `test_runner` | Result of one query (score, passed, `lexical_unreliable` flag, reason) |
| `ImportResult` | `trigger_set` | Outcome of merging an eval set into `tests.yml` (added, already present, conflicts) |
| `ImportConflict` | `trigger_set` | Query whose expectation differs between the eval set and `tests.yml` |
| `ExportResult` | `trigger_set` | Outcome of writing `tests.yml` out as an eval set (count, dropped constraints) |
| `DroppedConstraint` | `trigger_set` | `min_score` / `strength` of a query that an eval set cannot hold |
| `LlmReview` | `llm_upgrade` | Outcome of `review_skill` (suggestions, why a proposed description was discarded) |
| `LlmRule` | `llm_upgrade` | Model-backed upgrade rule: `Description` (U004), `Mismatch` (U005), `Examples` (U006), `Structure` (U007) |
| `LlmSuggestion` | `llm_upgrade` | Suggestion from a model, with the data of its rule (proposed description, example, split) |
| `SplitFile` | `llm_upgrade` | Reference file proposed by `LlmRule::Structure` (path, what moves there) |
| `ClaudeProbe` | `probe` | Model-backed trigger probe; each trial is a billed model call |
| `ClaudeOptions` | `probe` | Its settings (runs, threshold, workers, model, timeout, trial limit, project, program, cancel flag, progress callback, directory to keep the streams in) |
| `ProbeQuery` | `probe` | Query with its expectation, if any |
| `ProbeReport` | `probe` | Results of a probe in the shape of `run_eval.py`, with model ID and CLI version, whether the run was stopped (`incomplete`, `stopped`), and the trials, tokens and cost |
| `QueryReport` | `probe` | Trigger rate of one query, with timed-out and failed trials, the other tools called with the other skills and files, and the trials answered without a tool |
| `TrialCount` | `probe` | Number of trials of a run, and of those that finished |
| `TokenUsage` | `probe` | Tokens that `claude` reported, summed over the trials that reported any |
| `Cost` | `probe` | Cost that `claude` reported, summed over the trials that reported one |
| `ProbeSummary` | `probe` | Number of queries passed, failed and undecided |
| `FormatResult` | `formatter` | `SKILL.md` formatting result (changed flag, formatted content) |
| `AssembleOptions` | `assembler` | Options for skill-to-plugin assembly (output dir, name, validate) |
| `AssembleResult` | `assembler` | Assembly output (plugin directory, skill count) |
| `SkillEntry` | `prompt` | Collected skill entry for prompt generation (name, description, location) |
| `PluginManifest` | `plugin` | Parsed `plugin.json` manifest; component keys keep their JSON value |
| `PluginLayout` | `plugin` | Components of a plugin, in the default locations and where the manifest names them |
| `PluginFile` | `plugin` | File or folder of a plugin: path, and label relative to the plugin root |
| `EvalCase` | `evals` | Parsed eval case folder (`prompt.md`, `case.yaml`, graders), with accessors for the settings that take effect |
| `CaseFile` | `evals` | One file of an eval case: raw content, settings, body |
| `CaseFixes` | `evals` | What `fix_cases` changed, what it could not write, and why it left a suite alone |
| `AigentError` | `errors` | Error enum: `Parse`, `Validation`, `Build`, `AlreadyExists`, `Io`, `Yaml`, `Probe`, `ProbeStopped` |
| `Result<T>` | `errors` | Convenience alias for `std::result::Result<T, AigentError>` |

## Functions

| Function | Module | Description |
|----------|--------|-------------|
| `validate(&Path) -> Vec<Diagnostic>` | `validator` | Validate skill directory |
| `validate_with_target(&Path, ValidationTarget)` | `validator` | Validate with target profile |
| `validate_content(&str, &Path, ValidationTarget) -> Vec<Diagnostic>` | `validator` | Validate `SKILL.md` text as if it were the file in that directory |
| `read_properties(&Path) -> Result<SkillProperties>` | `parser` | Parse directory into `SkillProperties` |
| `parse_skill(&str) -> Result<(SkillProperties, String)>` | `parser` | Parse `SKILL.md` text into properties and body |
| `find_skill_md(&Path) -> Option<PathBuf>` | `parser` | Find `SKILL.md` in directory (prefers uppercase) |
| `parse_frontmatter(&str) -> Result<(HashMap, String)>` | `parser` | Split YAML frontmatter and body |
| `to_prompt(&[&Path]) -> String` | `prompt` | Generate `<available_skills>` XML system prompt |
| `to_prompt_format(&[&Path], PromptFormat) -> String` | `prompt` | Generate prompt in specified format |
| `lint(&SkillProperties, &str) -> Vec<Diagnostic>` | `linter` | Run semantic quality checks |
| `score(&Path) -> ScoreResult` | `scorer` | Score skill against best-practices checklist |
| `score_content(&str, &Path) -> ScoreResult` | `scorer` | Score `SKILL.md` text as if it were the file in that directory |
| `test_skill(&Path, &str) -> Result<TestResult>` | `tester` | Measure the lexical match between a skill and a query; the score is between 0.0 and 1.0 |
| `format_skill(&Path) -> Result<FormatResult>` | `formatter` | Format `SKILL.md` with canonical key order |
| `format_content(&str) -> Result<String>` | `formatter` | Format `SKILL.md` content string; an error if the result would not parse to the same content |
| `diff_text(&str, &str, &str, &str) -> String` | `formatter` | Unified diff between two versions of a file's text |
| `replace_description(&str, &str) -> Result<String>` | `frontmatter` | Replace the `description` value in `SKILL.md` text; every other byte stays |
| `replace_field(&str, &str, &str) -> Result<String>` | `frontmatter` | Replace the string value of a top-level field in `SKILL.md` text; every other byte stays |
| `append_field(&str, &str, &str) -> Result<String>` | `frontmatter` | Add a field at the end of the frontmatter; every other byte stays |
| `replace_file_text(&Path, &str, &str) -> Result<()>` | `fs_util` | Replace a file's text through a temporary file, if it still holds the old text |
| `assemble_plugin(&[&Path], &AssembleOptions) -> Result<AssembleResult>` | `assembler` | Assemble skills into a plugin |
| `run_test_suite(&Path) -> Result<TestSuiteResult>` | `test_runner` | Run fixture-based test suite |
| `generate_fixture(&Path) -> Result<String>` | `test_runner` | Generate template `tests.yml` from skill metadata |
| `generate_fixture_llm(&Path, &dyn LlmProvider) -> Result<String>` | `trigger_gen` | Draft a `tests.yml` of 8 to 10 should-trigger and 8 to 10 near-miss queries with an LLM; errors on an unusable answer |
| `run_eval_set(&Path, &Path) -> Result<TestSuiteResult>` | `trigger_set` | Run a skill-creator trigger eval set against a skill |
| `import_eval_set(&Path, &Path) -> Result<ImportResult>` | `trigger_set` | Merge a trigger eval set into a skill's `tests.yml` |
| `export_eval_set(&Path, &Path, bool) -> Result<ExportResult>` | `trigger_set` | Write a skill's `tests.yml` out as a trigger eval set |
| `ClaudeProbe::new(ClaudeOptions) -> Result<ClaudeProbe>` | `probe` | Check the options and managed settings and find the `claude` CLI (no model call) |
| `ClaudeProbe::run(&Path, &[ProbeQuery], Option<&Path>) -> Result<ProbeReport>` | `probe` | Ask Claude each query; costs money or plan usage, and varies between runs. A run that is stopped after a trial was decided returns its report with `incomplete` set |
| `trigger_queries(&Path) -> Result<Vec<ProbeQuery>>` | `probe` | Read the queries of a skill's `tests.yml` |
| `eval_set_queries(&Path) -> Result<Vec<ProbeQuery>>` | `probe` | Read the queries of a trigger eval set |
| `check_skill(&Path) -> Result<()>` | `probe` | Check that a skill can be probed (no model call) |
| `check_queries(&[ProbeQuery]) -> Result<()>` | `probe` | Check that no query starts with `/`, which `claude` would take for a command (no model call) |
| `format_report(&ProbeReport) -> String` | `probe` | Format a probe with expectations as text |
| `format_rate(&ProbeReport) -> String` | `probe` | Format a probe of one query as text |
| `one_line(&str) -> String` | `probe` | Escape line breaks and other control characters for text output |
| `escape_lines(&str) -> String` | `diagnostics` | The same for text of several lines, such as a diff: line breaks and tabs stay |
| `joined_line(&str) -> String` | `diagnostics` | Join the lines of a value and escape it, for one line of Markdown or text |
| `catch_interrupt() -> &'static AtomicBool` | `probe` | For programs: make Ctrl-C set a flag that stops a probe |
| `validate_structure(&Path) -> Vec<Diagnostic>` | `structure` | Validate directory structure |
| `validate_cases(&Path) -> Vec<Diagnostic>` | `evals` | Validate every eval case under a skill's or plugin's `evals/` (T001 to T022) |
| `check_cases(&Path) -> Vec<Diagnostic>` | `evals` | The same, but a suite that seems to belong to another tool gives a single Info (T022) |
| `validate_plugin_cases(&Path) -> Vec<Diagnostic>` | `evals` | Validate a plugin's own eval suite, in `evals/` or the folder its manifest names |
| `discover_cases(&Path) -> Vec<PathBuf>` | `evals` | List the eval case folders under `evals/` |
| `parse_case(&Path) -> Result<EvalCase>` | `evals` | Read one eval case folder |
| `validate_case(&EvalCase) -> Vec<Diagnostic>` | `evals` | Validate one parsed eval case |
| `fix_cases(&Path) -> CaseFixes` | `evals` | Fix the eval case faults that have one right answer |
| `detect_conflicts(&[SkillEntry]) -> Vec<Diagnostic>` | `conflict` | Detect cross-skill conflicts: one C001 for each shared name, with the locations; at most 50 C002 pairs (`conflict::MAX_OVERLAP_FINDINGS`) and a count of the rest. Entries with the same `location` are one skill |
| `discover_skills_verbose(&Path) -> (Vec<PathBuf>, Vec<DiscoveryWarning>)` | `validator` | Find the skill folders under a path, with a warning for each folder that could not be searched. `discover_skills` returns the folders only and is deprecated |
| `apply_fixes(&Path, &[Diagnostic]) -> Result<usize>` | `fixer` | Apply automatic fixes |
| `fix_content(&str, &[Diagnostic]) -> Result<(String, usize)>` | `fixer` | Apply automatic fixes to `SKILL.md` text; only the fixed values change |
| `review_skill(&str, &Path, &[LlmRule], &dyn LlmProvider) -> Result<LlmReview>` | `llm_upgrade` | Ask a model for improvements of a skill; checks the answer, writes nothing |
| `read_skill_text(&Path) -> Result<(PathBuf, String)>` | `llm_upgrade` | Read a skill's `SKILL.md`: its path and text |
| `write_if_unchanged(&Path, &str, &str) -> Result<()>` | `llm_upgrade` | Write a file only if it still holds the text it was read with |
| `build_skill(&SkillSpec) -> Result<BuildResult>` | `builder` | Full build pipeline: generate, validate, then write. Never replaces an existing file; on failure removes only what it created |
| `derive_name(&str) -> String` | `builder` | Derive kebab-case name from purpose (deterministic) |
| `assess_clarity(&str) -> ClarityAssessment` | `builder` | Evaluate if purpose is clear enough for generation |
| `init_skill(&Path, SkillTemplate, bool) -> Result<PathBuf>` | `builder` | Initialize skill directory with template `SKILL.md`; scaffolds `examples/` and `scripts/` unless `minimal` is true. Never replaces an existing file |
| `validate_manifest(&Path) -> Vec<Diagnostic>` | `plugin` | Validate a plugin manifest (`.claude-plugin/plugin.json`) |
| `validate_hooks(&Path) -> Vec<Diagnostic>` | `plugin` | Validate a hooks file (`hooks/hooks.json`) |
| `validate_hook_events(&Value) -> Vec<Diagnostic>` | `plugin` | Validate a map of hook events, such as `hooks` in the manifest |
| `validate_agent(&Path) -> Vec<Diagnostic>` | `plugin` | Validate agent `.md` file |
| `validate_command(&Path) -> Vec<Diagnostic>` | `plugin` | Validate command `.md` file |
| `validate_cross_component(&Path) -> Vec<Diagnostic>` | `plugin` | Run cross-component consistency checks |

## LLM support

`aigent::llm` holds the provider trait, the providers (`llm::providers`) and detection:
`detect_provider() -> Option<Box<dyn LlmProvider>>` and `resolve_provider(no_llm: bool)`, which
returns `None` when `no_llm` is set (the library form of the global `--no-llm`). The old paths
`builder::llm::{LlmProvider, detect_provider}` and `builder::providers` still work.

## Traits

| Trait | Module | Description |
|-------|--------|-------------|
| `LlmProvider` | `llm` (re-exported at `builder::llm` and the crate root) | Text generation provider interface (`generate(system, user) -> Result<String>`, `label() -> String`) |
