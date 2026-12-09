# Plan. Closing the skill-creator gaps

> Back to [README](../README.md) · [Development](development.md)

**Status:** Draft  
**Date:** 2026-12-02  
**Baseline:** aigent 0.7.1  
**Target releases:** 0.8.0 to 0.10.0  
**Milestone:** M16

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

Workstream 1's T-code rules rely on the case-folder format as documented in
skill-creator's `references/schemas.md`. They have not yet been checked against the
`claude plugin eval` CLI itself, so that check comes first (see [Open decisions](#open-decisions)).

## Workstream 1. Validate eval case folders

Add a new `src/evals/` module that reads `evals/<case>/` folders and reports problems as
T-series diagnostics (T is an unused prefix). It runs from `aigent validate --evals`,
from `aigent check`, and inside `validate-plugin` for each skill. The rules come from
what makes a case fail to load or quietly do nothing in `claude plugin eval`.

| Code | Severity | Rule |
| --- | --- | --- |
| T001 | Error | Case folder name is not lowercase letters, digits and hyphens starting with a letter |
| T002 | Error | Case name is reserved: `results`, `mocks`, `node_modules`, `files`, `true`, `false`, `null` |
| T003 | Error | `prompt.md` missing, settings block missing, or settings not valid YAML |
| T004 | Error | Unknown key in the settings block (allowed: `tags`, `max_turns`, `timeout_seconds`, `allowed_tools`) |
| T005 | Error | Prompt body empty after the settings block |
| T006 | Error | `case.yaml` missing or invalid, `schema_version` not a quoted string, or `name` differs from the folder name |
| T007 | Error | No grader file with a valid header block, so the case cannot load |
| T008 | Warning | Grader file has no header block (the CLI ignores it) or an unknown `type` (known: `llm`, `regex`, `file_exists`, `tool_used`, `tool_order`, `baseline`) |
| T009 | Info | Only the placeholder grader is present, so the case is not graded yet |
| T010 | Warning | `files/` present but no `context.scaffold_script`, the script is missing, or it is not executable (reuse S002) |
| T011 | Warning | `files/` present but the prompt does not end with an `Input files:` line |
| T012 | Info | Legacy `evals/evals.json` present; lists entries shadowed by a case folder, using skill-creator's slug rules |

Design notes:

- Discovery skips `evals/files/` (where legacy input files live) and `evals/results/`
  (CLI output), so neither is reported as a malformed case.
- `aigent validate --evals --fix` handles the mechanical ones through `fixer.rs`: quote
  `schema_version`, add the placeholder grader, write `place-files.sh` and set
  `scaffold_script`. Same write-back safety as SEC-6.
- Public API: `EvalCase`, `parse_case()`, `validate_cases()`, documented in
  [api.md](api.md), following the existing `#[must_use]` and no-`unwrap()` rules.
- Tests: one malformed fixture per code under `tests/fixtures/evals/`, and a clean case
  built from skill-creator's own templates that must produce zero diagnostics.

Done when every code has a passing fixture, JSON output carries the codes, and a case
written exactly to skill-creator's template validates clean.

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
ships when its gate passes. Track it as milestone M16 on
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
    b1["T001 to T012 checks (W1)"]
    b2["validate --evals --fix (W1)"]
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
| 5 | `src/evals/` parser and T001 to T012 | W1 | 0.9.0 | 2 |
| 6 | `validate --evals --fix` | W1 | 0.9.0 | 5 |
| 7 | Plugin hook and skill updates for evals | W5 | 0.9.0 | 5 |
| 8 | `--eval-set`, `--import`, `--export` | W2 | 0.9.0 | none |
| 9 | `lexical-unreliable` flag | W2 | 0.9.0 | 4, 8 |
| 10 | Stream-json parser with recorded streams | W3 | 0.10.0 | none |
| 11 | `--engine claude` trial runner, temp-dir install | W3 | 0.10.0 | 8, 10 |
| 12 | `--in-project` with cleanup guard | W3 | 0.10.0 | 11 |
| 13 | `test --generate --llm` | W2 | 0.10.0 | 8 |
| 14 | README comparison, model defaults, `CHANGES.md` | W5 | each release | none |

## Open decisions

1. **Which source defines the case-folder rules.** The T-codes follow skill-creator's
   `references/schemas.md`, which says it matches what `claude plugin eval` reads, with
   Claude Code v2.1.269 or later. Before writing issue 5, run the CLI against a
   malformed case for each code and adjust severities to what actually stops a case
   from loading.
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
