# Plan. Closing the skill-creator gaps

> Back to [README](../README.md) · [Development](development.md)

**Status:** Draft  
**Date:** 2026-12-02  
**Baseline:** aigent 0.7.1  
**Target releases:** 0.8.0 to 0.10.0  
**Milestone:** M17

- [Context and goal](#context-and-goal)
- [Workstream 1. Validate eval case folders](#workstream-1-validate-eval-case-folders)
- [Workstream 2. Bridge the test formats](#workstream-2-bridge-the-test-formats)
- [Workstream 3. Model-backed trigger probe](#workstream-3-model-backed-trigger-probe)
- [Workstream 4. Refresh fixtures and watch for drift](#workstream-4-refresh-fixtures-and-watch-for-drift)
- [Workstream 5. Housekeeping and docs](#workstream-5-housekeeping-and-docs)
- [Sequencing and releases](#sequencing-and-releases)
- [Open decisions](#open-decisions)
- [Appendix. Model drift and skill evals](#appendix-model-drift-and-skill-evals)

## Context and goal

The goal is for aigent to stay the cheap, deterministic check in front of Anthropic's
skill-creator, whose workflow runs Claude in the loop and is slower, and to stop missing the parts of that workflow that
have appeared since aigent 0.7.1 (24 Feb 2026). Four workstreams close the four gaps;
a fifth handles docs and housekeeping.

| Gap | aigent 0.7.1 | After this plan |
| --- | --- | --- |
| Eval case folders (`evals/<case>/`, the `claude plugin eval` layout) | Not recognised | Validated with new T-series diagnostics, auto-fix for the common breakages |
| Test formats | `tests.yml` only | Reads and writes skill-creator's trigger eval JSON; flags queries the lexical probe cannot judge |
| Trigger testing | Lexical score (stemmed overlap, synonyms, 0.5/0.3/0.2 weights) | Lexical stays the default; opt-in `--engine claude` runs real `claude -p` trials |
| Fixtures | `anthropics/skills@1ed29a0`, pre-eval skill-creator | Current snapshot plus a weekly drift check |

Not in scope: grading the content a skill produces. That stays with skill-creator and
`claude plugin eval`; aigent checks that the eval files are well-formed and that the
description triggers.

Workstream 1's T-code rules follow the case-folder format as documented on the
[plugin evals page](https://code.claude.com/docs/en/plugin-evals.md), checked against the
`claude plugin eval` CLI itself ([#182](https://github.com/wkusnierczyk/aigent/issues/182)).
The public skill-creator does not describe the format: at `anthropics/skills@c82f95b` its
`references/schemas.md` still covers only `evals/evals.json`. The skill-creator that
claude.ai supplies is newer and writes case folders; a few rules below are its conventions.

## Workstream 1. Validate eval case folders

Add a new `src/evals/` module that reads `evals/<case>/` folders and reports problems as
T-series diagnostics (T is an unused prefix). It runs from `aigent validate --evals`,
from `aigent check`, and inside `validate-plugin` for each skill and for the plugin's own
suite. The rules come from what makes a case fail to load or quietly do nothing in
`claude plugin eval`, as measured in
[#182](https://github.com/wkusnierczyk/aigent/issues/182) with Claude Code 2.1.332.

- **Error**: the case does not load, never runs, or can only score 0. T010 has that effect
  only with `--scaffold`; a missing `baseline_file` (T018) or an invalid regex (T019) fails
  its own grader every time.
- **Warning**: the case loads, but something in it is ignored or changed.
- **Info**: no effect on the CLI.

A code can have more than one severity.

| Code | Severity | Rule |
| --- | --- | --- |
| T001 | Warning | Case folder name is not lowercase letters, digits and hyphens starting with a letter (skill-creator's convention; the CLI loads any name) |
| T002 | Error | Reserved folder used as a case: `mocks` (its files are also read as mocks, so every other case scores 0), `results`, `node_modules` (both skipped in silence) |
| | Warning | Folder named `files`, `true`, `false` or `null` (reserved by skill-creator only) |
| T003 | Error | `prompt.md` missing while `case.yaml` has no `execution.prompt`, or its settings block is unclosed or not a YAML map |
| | Warning | Settings block missing, so the defaults apply |
| T004 | Error | Unknown key in the settings block (known: `schema_version`, `name`, `description`, `tags`, `plugins`, `runs`, `expected_outcome`, `model`, `max_turns`, `timeout_seconds`, `allowed_tools`, `disallowed_tools`, `append_system_prompt`, `env`) |
| T005 | Error | Prompt empty after the settings block, while `case.yaml` has no `execution.prompt` |
| T006 | Error | `case.yaml` not a YAML map; `schema_version` missing, not a quoted string or not 1.x; or `name` not text, such as an unquoted `true` |
| | Warning | `name` differs from the folder name, so `--case <folder>` finds nothing |
| T007 | Error | No grader with a header block in `graders/*.md` and none in `case.yaml`'s `graders:`, so the case cannot load |
| T008 | Error | Grader header is unreadable, or has no known `type` (`llm`, `regex`, `file_exists`, `tool_used`, `tool_order`, `baseline`); the whole case fails |
| | Warning | Grader file has no header block (the CLI ignores it) |
| T009 | Info | The only grader is a placeholder that restates the expected outcome. The CLI still scores it |
| T010 | Error | `context.scaffold_script` does not exist; every run with `--scaffold` scores 0 |
| | Warning | `files/` present but no `context.scaffold_script`, so the run starts without them |
| T011 | Info | `files/` present but the prompt has no `Input files:` line (skill-creator's convention) |
| T012 | Info | Legacy `evals/evals.json` present, which the CLI never reads; lists entries shadowed by a case folder, using skill-creator's slug rules |
| T013 | Warning | Setting ignored in silence: unknown key in `case.yaml` (top level, `execution:` or `context:`), or a key given twice |
| T014 | Warning | Settings block does not start on the first line, or ends early at a `---` inside a value (`prompt.md` and graders) |
| T015 | Warning | Never read: a case inside another case, a folder with `graders/` but no `prompt.md` or `case.yaml`, `case.yml`, a grader that is not `graders/*.md` |
| T016 | Error | Setting of the wrong type or range, `name` missing or empty, `env` key not `EVAL_*`, pattern or MCP tool in `disallowed_tools` |
| T017 | Error | Grader with an unknown, missing or invalid option, or the same name as another |
| T018 | Error | Path missing (`history_file`, `add_dirs`, `baseline_file`, `plugins`), leaving the case folder (`plugins`: the plugin), or refused in `add_dirs` (a file, the case itself, `graders`, `mocks`) |
| T019 | Error | Regex that JavaScript cannot compile, such as one with an inline `(?i)` |
| T020 | Error | `TODO:` line of the blank `init --bare` template still there |
| T021 | Info | Symlink, which aigent does not follow, so the file or folder was not checked |
| T022 | Info | Suite without any mark of the format (settings block, `graders/`, `case.yaml`), so it probably belongs to another tool. From `check` and `validate-plugin` only, instead of all other codes |

Design notes:

- A missing `case.yaml` is fine (it is optional), and so is a scaffold script without
  execute permission (the CLI runs it with Bash).
- A case is any folder under `evals/`, at any depth, that holds a `prompt.md` or a
  `case.yaml`. Discovery skips `evals/files/` (where legacy input files live), and
  `results/` (CLI output), `mocks/`, `node_modules/`, `.claude/` and `.git/` anywhere,
  except that T002 fires when `results/`, `mocks/` or `node_modules/` is itself a case.
- YAML is checked for size, nesting and alias expansion before it is parsed
  (`yaml_guard.rs`), as the YAML library takes minutes or gigabytes on crafted input.
- The CLI resolves a setting from `prompt.md` first and checks only the value that takes
  effect, so a bad value in `case.yaml` that `prompt.md` replaces is not reported.
- JavaScript and Rust regexes differ, so T019 does not compile the pattern. It reports only
  faults that every JavaScript engine rejects: unbalanced brackets, inline flags, nothing to
  repeat.
- Not covered: faults in `evals/mocks/` files, duplicate case names (the CLI warns about
  those), unknown built-in tool names, scripts that fail.
- `aigent validate --evals --apply-fixes` (and `check --apply-fixes`) handles the mechanical
  ones in `src/evals/fix.rs`: quote `schema_version`, add the placeholder grader, write
  `place-files.sh` and set `scaffold_script`, move a late settings block to the top. Same
  write-back safety as SEC-6. Whatever has more than one right answer stays a diagnostic.
- Public API: `EvalCase`, `parse_case()`, `validate_case()`, `validate_cases()`, `check_cases()`,
  `validate_plugin_cases()`, `discover_cases()`, `fix_cases()`, documented in
  [api.md](api.md), following the existing `#[must_use]` and no-`unwrap()` rules.
- Tests: one malformed fixture per fault under `tests/fixtures/evals/`, and a clean suite
  in the same layout that must produce zero diagnostics.

Done when every code has a passing fixture, JSON output carries the codes, and a case
in the documented layout validates clean.

## Workstream 2. Bridge the test formats

One set of trigger queries should run in both tools, so `aigent test` learns
skill-creator's trigger eval JSON. The case folders from Workstream 1 test output
quality, not triggering, so they are not converted.

| Format | Fields | Owner |
| --- | --- | --- |
| `tests.yml` | `input`, `should_match`, `min_score`?, `strength`? | aigent |
| Trigger eval JSON | `query`, `should_trigger` | skill-creator (`run_eval.py`, `run_loop.py`) |

Changes:

1. `aigent test --eval-set <file.json>` runs a skill-creator eval set directly.
2. `aigent test --import <file.json>` merges it into `tests.yml`; `--export <file.json>`
   writes `tests.yml` out as an eval set. `min_score` and `strength` have no equivalent
   and are dropped on export, with a warning naming the queries affected.
3. Ambiguity flag: after a lexical run, any `should_match: false` query that scores Weak
   or Strong, and any `should_match: true` query that scores None, is marked
   `lexical-unreliable` in text and JSON output. These are the near-misses and
   paraphrases where word overlap is known not to predict Claude's choice, and the
   output suggests rerunning them with `--engine claude` from Workstream 3.
4. Optional, behind an LLM provider: `aigent test --generate --llm` drafts 8 to 10
   should-trigger and 8 to 10 near-miss queries, following skill-creator's guidance
   (realistic, specific, near-misses not obvious ones). Deterministic `--generate`
   keeps writing its current one positive and one negative.

Done when an eval set round-trips through import and export without losing queries,
and the ambiguity flag fires on a fixture built from near-miss queries.

## Workstream 3. Model-backed trigger probe

`aigent probe --engine claude` and `aigent test --engine claude` measure whether Claude
actually calls the skill, using the method in skill-creator's `run_eval.py` with two
changes: the real skill is installed instead of a stub, and the run happens in a
temporary directory. Lexical stays the default, because model runs cost money and give
different answers on each run.

One trial runs like this:

1. Copy the skill into `<tmp>/.claude/skills/<name>-<8-hex>/`, renaming the frontmatter
   `name` to match, so the trial tests the real `SKILL.md` and not a command file
   holding only the description. The unique suffix keeps parallel trials apart.
2. Spawn `claude -p <query> --output-format stream-json --verbose
   --include-partial-messages [--model <id>]` with the temp dir as working directory and
   `CLAUDECODE` removed from the environment.
3. Read the output as newline-delimited JSON. A `tool_use` block named `Skill` (or a
   `Read`) whose input contains the unique name counts as a trigger. Any other first
   tool call, or `message_stop` with no tool call, counts as no trigger. Kill the
   process as soon as one of these is decided, before any tool runs.
4. A timeout is recorded as `timeout`, not as no trigger; skill-creator counts both the
   same way, which reads a slow run as a pass on near-miss queries.

Across trials: `--runs` (default 3), `--threshold` (default 0.5) and `--workers`
(default 4, a std thread pool, no async runtime). Before starting, aigent prints how
many calls it will make (queries × runs). Results JSON matches `run_eval.py`'s shape
(`skill_name`, `description`, `results[]` with `query`, `should_trigger`,
`trigger_rate`, `triggers`, `runs`, `pass`, plus `summary`), so skill-creator's
`improve_description.py` can read aigent's output. Each result also records the model
ID and `claude --version` (see the [appendix](#appendix-model-drift-and-skill-evals)).

Risks:

- The stream-json event shapes are not a stable contract. Keep the parser in one module
  (`src/probe/claude.rs`), test it against recorded streams in
  `tests/fixtures/streams/`, and warn when `claude --version` is newer than the newest
  version tested.
- In a temp dir the user's other skills are absent, so the skill has nothing to
  compete with. `--in-project <dir>` installs into that project's `.claude/skills/`
  instead, behind a cleanup guard (a `Drop` impl plus a startup sweep of stale
  `*-<8-hex>` folders).
- CI must not run billed trials by accident: `--engine claude` is never set by a
  default, a config file or an environment variable.

Done when a recorded-stream unit suite covers trigger, no trigger, another tool first,
and timeout, and a manual run on aigent's own `aigent-validator` skill gives trigger
rates that agree with `run_eval.py` on the same eval set.

## Workstream 4. Refresh fixtures and watch for drift

The fixtures pinned at `anthropics/skills@1ed29a0` predate the eval tooling, so the
integration tests pass against a version of skill-creator that no longer exists. Do
this first: it shows what current skills look like before any new rules are written.

1. Re-snapshot at the current HEAD with the procedure in
   `tests/fixtures/anthropics-skills/PIN` (Apache 2.0 skills only, non-.md files
   stripped, `LICENSE.txt` kept) and record the new commit.
2. Expect at least one new diagnostic: current skill-creator's `SKILL.md` is 507 lines,
   over the 500-line body warning. Change `tests/anthropics_skills.rs` from "validate
   succeeds" to a per-skill snapshot of expected diagnostic codes, so a new warning is a
   reviewed diff, not a silent pass or a red build.
3. If any upstream skill now ships `evals/<case>/` folders, add them as Workstream 1
   fixtures; real-world cases beat hand-built ones.
4. Re-check the `--target` field lists (spec and Claude Code extension fields) against
   the current Agent Skills spec and Claude Code docs, since both may have moved since
   February.
5. Add a weekly `drift.yml` workflow: clone `anthropics/skills` HEAD, run `aigent check`
   and `aigent validate --evals` over it, compare with the snapshot, and open an issue
   on any difference instead of failing a build.

Done when the integration suite passes on the new snapshot with expected codes recorded
per skill, and the drift job has produced one dry-run report.

## Workstream 5. Housekeeping and docs

- [ ] Label the lexical probe honestly: rename the output from a trigger prediction
  ("description may not trigger reliably") to "lexical match", and say in
  [cli.md](cli.md) what the 0.5/0.3/0.2 score does and does not predict.
- [ ] README: add an "aigent vs skill-creator" comparison next to the existing
  [plugin-dev](plugin-dev.md) one, by layer (static checks, lint and score, triggering,
  output evals, packaging), with the recommended pipeline: aigent on every edit and in
  CI, skill-creator before a release.
- [ ] README and `src/builder/providers/`: update the default models (currently
  `claude-sonnet-4-20250514`, `gpt-4o`, `gemini-2.0-flash`, `llama3.2`), and have the
  README point to the code constant instead of repeating dates.
- [ ] `CLAUDE.md`: the project structure still lists `builder.rs` and no `cli/`,
  `plugin/`, `tester.rs` or `test_runner.rs`. Agents read this file first, so update it
  before anyone starts on Workstreams 1 to 3.
- [ ] Plugin: extend the `hooks/hooks.json` PostToolUse hook to run
  `aigent validate --evals` when the edited path is under `evals/`; mention eval
  validation and `--engine claude` in the `aigent-validator` skill, and add a small
  `aigent-tester` skill for `aigent test`.
- [ ] [api.md](api.md), [cli.md](cli.md), `CHANGES.md` entries per release; mark score
  and JSON output changes as breaking, as 0.6.10 did.

## Sequencing and releases

The work fits in three minor releases, cheapest and most certain first, so each new
rule is written against current upstream skills. There are no dates: each release
ships when its gate passes. Track it as milestone M17 on
[project board 39](https://github.com/users/wkusnierczyk/projects/39).

```mermaid
flowchart LR
  subgraph R080["0.8.0 Ground truth"]
    direction TB
    a1["Refresh fixtures (W4)"]
    a2["Per-skill expected codes (W4)"]
    a3["Weekly drift job (W4)"]
    a4["Update CLAUDE.md (W5)"]
    a5["Relabel lexical probe (W5)"]
  end
  subgraph R090["0.9.0 Eval files"]
    direction TB
    b1["T001 to T022 checks (W1)"]
    b2["validate --evals --apply-fixes (W1)"]
    b3["Eval hook in plugin (W5)"]
    b4["Eval set import, export (W2)"]
    b5["lexical-unreliable flag (W2)"]
  end
  subgraph R0100["0.10.0 Real triggers"]
    direction TB
    c1["Stream parser, fixtures (W3)"]
    c2["--engine claude runner (W3)"]
    c3["--in-project with cleanup (W3)"]
    c4["--generate --llm (W2, optional)"]
    c5["README comparison (W5)"]
  end
  R080 -- "gate: suite green on new snapshot" --> R090
  R090 -- "gate: template case validates clean" --> R0100
```

The 0.10.0 gate is that trigger rates agree with `run_eval.py` on the same eval set.
Workstream 3 goes last because it depends on the eval-set format from Workstream 2 and
is the only part that costs money to test.

| # | Issue | Workstream | Release | Depends on |
| --- | --- | --- | --- | --- |
| 1 | Update `CLAUDE.md` project structure | W5 | 0.8.0 | none |
| 2 | Re-snapshot `anthropics/skills`, record expected codes per skill | W4 | 0.8.0 | 1 |
| 3 | Weekly drift workflow | W4 | 0.8.0 | 2 |
| 4 | Relabel lexical probe output and docs | W5 | 0.8.0 | none |
| 5 | `src/evals/` parser and T001 to T022 | W1 | 0.9.0 | 2 |
| 6 | `validate --evals --apply-fixes` | W1 | 0.9.0 | 5 |
| 7 | Plugin hook and skill updates for evals | W5 | 0.9.0 | 5 |
| 8 | `--eval-set`, `--import`, `--export` | W2 | 0.9.0 | none |
| 9 | `lexical-unreliable` flag | W2 | 0.9.0 | 4, 8 |
| 10 | Stream-json parser with recorded streams | W3 | 0.10.0 | none |
| 11 | `--engine claude` trial runner, temp-dir install | W3 | 0.10.0 | 8, 10 |
| 12 | `--in-project` with cleanup guard | W3 | 0.10.0 | 11 |
| 13 | `test --generate --llm` | W2 | 0.10.0 | 8 |
| 14 | README comparison, model defaults, `CHANGES.md` | W5 | each release | none |

## Open decisions

1. **Which source defines the case-folder rules.** Settled by
   [#182](https://github.com/wkusnierczyk/aigent/issues/182): the CLI's own behaviour,
   measured with one malformed case per fault on Claude Code 2.1.332, with the
   [plugin evals page](https://code.claude.com/docs/en/plugin-evals.md) as the reference to
   cite. Severities, allowed keys and discovery in Workstream 1 follow that result.
   skill-creator's conventions are kept as warnings or info.
2. **Temp dir or project for model trials.** A temp dir is safe and repeatable but has
   no other skills for this one to compete with; `--in-project` is realistic but writes
   into the user's `.claude/skills/`. The plan ships both and makes temp dir the
   default. The other option is to ship only the temp dir in 0.10.0.
3. **Whether aigent should ever run output evals.** The plan says no. A thin
   `aigent eval` wrapper around `claude plugin eval` would give one command for
   everything, but it adds a moving dependency for little real gain.
4. **Concurrency model.** Std threads keep the dependency tree small, and the work is
   subprocess-bound. Tokio would only pay off if aigent later calls the API directly
   instead of `claude -p`.
5. **Whether LLM-generated queries belong in aigent.** Issue 13 reuses the builder's
   providers, so it is cheap to build, but it overlaps with skill-creator's own query
   step. Drop it if the format bridge from Workstream 2 proves enough.
6. **Breaking output changes.** Relabelling probe output (issue 4) and adding T-codes to
   `check` change text and JSON output. That is fine at 0.x, but needs a **Breaking**
   line in `CHANGES.md` as in 0.6.10.
7. **Fit with the CLI redesign.** [#131](https://github.com/wkusnierczyk/aigent/issues/131)
   plans subcommand groups (`aigent skill ...`, `aigent plugin ...`). Decide whether the
   new flags land on today's commands and move later, or wait for the new layout.

## Appendix. Model drift and skill evals

A skill's eval results can change when the model changes, even if the skill does not.
A skill is a prompt, so its effect depends on the model reading it.

Why results drift:

1. **Whether the skill gets used.** The model chooses a skill from its name and
   description alone, and only when it can't easily do the task itself. A stronger model
   can do more unaided, so it may use the same description less often on simpler
   requests. skill-creator runs its usage tests with the session's own model for this
   reason: the result holds only for that model.
2. **The no-skill comparison moves.** An eval measures the gap between running with and
   without the skill. When a new model does better without the skill, the gap shrinks
   with no change to the skill. Skills written to cover an older model's weak spots can
   drop to no benefit, or start to hurt.
3. **The same instructions get read differently.** A model that follows instructions
   more literally can overdo emphatic rules ("ALWAYS", "MUST") added to push an older
   one. A workaround for one model's quirk can push the next one the wrong way.
4. **The tool around the model changes.** How skills are listed, how much room
   descriptions get, and which tools exist all change between Claude Code releases, even
   with the same model. Bundled scripts can break as their dependencies change.
5. **The judge changes.** With a model as grader, a new grading model can move scores on
   identical outputs. That is drift in the measurement, not in the skill.
6. **Noise looks like drift.** Results vary between runs on the same model. Without
   repeated runs and a measure of spread, one rerun can't tell a real change from
   chance.

| Content | Drift risk | Why |
| --- | --- | --- |
| Company conventions, file formats, scripts | Low | The model can't know these from training; only how they are applied changes |
| Hints on how to do a task well | High | Newer models get better at this by themselves |
| The description (when to use it) | Medium to high | Depends on where each model draws the line for "I'll handle this myself" |

There is evidence that the same prompts give different results across model versions:
Chen, Zaharia and Zou (2023) found large swings between the March and June 2023
versions of GPT-4 on the same tasks. There are no known published measurements for
agent skills specifically, so the points above are an argument from mechanism, not a
measured effect.

What this means for the plan:

- **Workstream 3.** The results JSON also records the model ID and `claude --version`
  for every trial, so rates from different models are never compared by mistake. The
  grading model, if one is added later, is recorded separately from the model under
  test.
- **Workstream 4.** The weekly drift job only catches upstream changes to the skill
  files. Model drift needs the billed `--engine claude` run, triggered by hand when a
  new model ships and compared against the stored rates.
- **Docs.** State that the lexical probe gives the same answer on every model. That
  makes it stable for structure checks and unable to see model drift at all.
- **Retirement rule.** When the with-skill versus without-skill gap reaches zero on a
  new model, retire the skill or cut it down to what the model can't know.
