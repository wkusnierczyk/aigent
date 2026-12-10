# aigent vs. skill-creator: Comparison

> Back to [README](../README.md)

- [Overview](#overview)
- [By layer](#by-layer)
- [What costs money or plan usage](#what-costs-money-or-plan-usage)
- [Recommended pipeline](#recommended-pipeline)
- [Sharing queries between the two](#sharing-queries-between-the-two)
- [What each does that the other does not](#what-each-does-that-the-other-does-not)

## Overview

**skill-creator** is Anthropic's skill for creating and improving skills, in the
[anthropics/skills](https://github.com/anthropics/skills) collection (`skills/skill-creator`).
**aigent** is a Rust CLI and library that checks skills. They overlap in the middle and
differ at the ends.

| | **aigent** | **skill-creator** |
|---|---|---|
| Nature | Rust CLI + library + Claude Code plugin | A skill: `SKILL.md`, three subagent prompts (`agents/`), Python scripts, an HTML review viewer |
| Execution | Deterministic code. The lexical checks call no model | Claude follows the skill and spawns subagents; the scripts are plain Python, some call `claude -p` |
| Strength | Fast, free, repeatable checks for every edit and CI | Measuring what a skill does, and improving it with a human in the loop |
| Author | [wkusnierczyk/aigent](https://github.com/wkusnierczyk/aigent) | Anthropic |

They are complementary, as aigent is with [plugin-dev](plugin-dev.md): skill-creator is
the workshop where a skill is drafted, run and tuned; aigent is the gate that every
change passes through.

## By layer

### Static checks

| | aigent | skill-creator |
|---|---|---|
| Tool | `aigent validate`, `aigent validate --structure`, `aigent validate-plugin` | `scripts/quick_validate.py` (also run by `package_skill.py`) |
| Checks | Frontmatter fields, name and description rules (length, reserved words, tags), body size, directory structure, cross-skill conflicts, plugin manifest, hooks, agents and commands | Frontmatter parses; only `name`, `description`, `license`, `allowed-tools`, `metadata` and `compatibility` allowed; name kebab-case and at most 64 characters; description at most 1024 characters without `<` or `>`; compatibility at most 500 |
| Output | Typed diagnostics with codes, text or JSON, exit code 1 on errors | A message and exit code 0 or 1 |
| Claude Code fields | `--target claude-code` accepts `argument-hint`, `context` and the other Claude Code fields; without it they are warnings | Rejects any key outside its list, including `argument-hint`, so a skill that uses Claude Code fields cannot be packaged as is |
| Auto-fix | `--apply-fixes` | No |
| Eval case files | `aigent validate --evals` checks the `claude plugin eval` case folders (T001 to T022), reading files only | No |

### Lint and score

| | aigent | skill-creator |
|---|---|---|
| Lint | `aigent check`: third person, trigger phrase, gerund and generic names, and the validation above | No script. The skill's text advises on description and structure, and Claude applies it while writing |
| Score | `aigent score`: weighted 0 to 100, exit code 1 below 100, usable as a CI gate | None |
| Format | `aigent format`, `--check` for CI | None |

### Triggering

Whether Claude calls the skill for a given query.

| | aigent | skill-creator |
|---|---|---|
| Free check | `aigent probe` and `aigent test` compare words (the *lexical match*). The same answer on every model, which makes it stable, and blind to model drift. It does not predict whether Claude uses the skill | None |
| Model-backed | `aigent probe` and `aigent test` with `--engine claude`: each query is put to Claude through `claude -p`, 3 runs by default, and the first tool decides ([details](cli.md#model-backed-trials)) | `scripts/run_eval.py`: the same idea, 3 runs per query by default, early detection from the stream |
| Optimising | No. aigent reports, it does not rewrite a description | `scripts/run_loop.py`: splits the eval set 60/40 into train and held-out test, has Claude propose a new description from the failures, up to 5 iterations, and keeps the best by held-out score (`improve_description.py` does the rewriting) |
| Queries | `tests.yml`, a skill-creator eval set, or `--generate`; `--generate --llm` drafts them with a model | An eval set of about 20 queries, mixing should-trigger and near-miss, written by Claude with the user, who can edit them in a page |

The two measure alike but not identically: aigent installs the whole skill in a temporary
directory or, with `--in-project`, in a project of yours, while `run_eval.py` writes a
command file with the description into the project you run it in. The
[differences](cli.md#differences-from-run_evalpy) are listed with the flags that make the two comparable.

### Output evals

Whether the skill makes Claude produce a better result.

| | aigent | skill-creator |
|---|---|---|
| Run | Does not run output evals | Runs each test prompt twice in subagents, with the skill and without it (or with the old version), in the same turn |
| Grade | No | A grader subagent checks assertions against the outputs (`agents/grader.md`); an analyzer and a blind comparator are also provided |
| Report | No | `scripts/aggregate_benchmark.py` gives pass rate, time and tokens with mean and spread; `eval-viewer/generate_review.py` shows outputs and collects the user's feedback |
| Case files | `aigent validate --evals` and `aigent validate-plugin` check the cases that `claude plugin eval` runs, before a run costs anything | Its own `evals/evals.json` format, written by the skill |

This is the layer where skill-creator does what aigent deliberately does not. A skill
can pass every check here and still not help; only an output eval says so.

### Packaging

| | aigent | skill-creator |
|---|---|---|
| Tool | `aigent build` | `scripts/package_skill.py` |
| Result | A Claude Code plugin directory: `.claude-plugin/plugin.json` and `skills/<name>/` with the skill folder copied as it is, `evals/` and `tests.yml` included | A `<name>.skill` zip, after `quick_validate.py` passes; `evals/` at the skill root, `__pycache__`, `node_modules`, `*.pyc` and `.DS_Store` are left out |
| For | Installing as a Claude Code plugin, assembling several skills into one | A single file to install or upload |

## What costs money or plan usage

| Step | Cost |
|---|---|
| `aigent validate`, `check`, `score`, `format`, `build`, `doc`, `validate --evals`, `validate-plugin` | Free. No model is called |
| `aigent probe` and `aigent test` (lexical), `--eval-set`, `--import`, `--export`, `--generate` | Free |
| `aigent new` with an API key set | One or more calls to the provider. `aigent --no-llm new` avoids them |
| `aigent test --generate --llm` | One call to the provider for each skill without `tests.yml` |
| `aigent probe` or `test` with `--engine claude` | **Queries x runs trials, each at least one model call**, on your Claude plan or API credit (aigent prints the number first, and does not ask) |
| skill-creator, writing a skill, running test prompts, grading, reviewing | **Plan usage.** The whole workflow is Claude working: every test prompt runs twice (with and without the skill), and graders and analysers are further subagents |
| skill-creator `run_eval.py` and `run_loop.py` | **Plan usage.** Queries x 3 runs for each evaluation, then train and test sets again after each of up to 5 rewrites, plus the calls that rewrite the description |
| skill-creator `quick_validate.py`, `package_skill.py`, `aggregate_benchmark.py` | Free local Python |

Both measurements of triggering vary between runs; check the model and `claude` version
in the output before comparing two of them.

## Recommended pipeline

Use aigent on every edit and in CI, because it is free and repeatable. Use skill-creator
before a release, because that is when its model-backed measurements are worth their cost.

```
# On every edit, and in CI (free)
aigent format --check skills/ --recursive
aigent check skills/ --recursive --target claude-code
aigent score skills/my-skill                       # optional gate: exit 1 below 100
aigent validate --evals skills/my-skill            # if the skill has evals/
aigent test skills/ --recursive                    # lexical, uses tests.yml

# Before a release (plan usage, with skill-creator)
#  1. Run the output evals with and without the skill, review them in the viewer
#  2. Run run_loop.py on the trigger eval set to tune the description
#  3. Optionally confirm with aigent, on the same set (costs queries x runs calls):
aigent test skills/my-skill --eval-set trigger-evals.json --engine claude
#  4. Re-run the free checks above on what changed, then package
aigent build skills/* --output ./dist --validate    # a plugin, or package_skill.py for a .skill
```

Run the free checks again after skill-creator has edited the description: it does not
know aigent's rules, and a rewritten description may lose its trigger phrase or its third
person.

## Sharing queries between the two

One set of queries serves both tools. `aigent test <skill> --eval-set file.json` runs a
skill-creator eval set; `--import` merges it into `tests.yml` and `--export` writes
`tests.yml` out as one (`min_score` and `strength` have no equivalent and are dropped
with a warning). With `--engine claude`, `--format json` has the shape of `run_eval.py`'s
output, which `improve_description.py` reads. See
[Trigger eval sets](cli.md#trigger-eval-sets).

The bundled `aigent-tester` skill teaches Claude to do this, and to ask you before any run
that costs money or plan usage ([plugin](plugin.md)).

## What each does that the other does not

**Only aigent**

1. Checks for every edit and in CI that cost nothing and give the same result each time,
   in text or JSON.
2. Numeric scoring, formatting and auto-fix.
3. Validation of whole plugins (manifest, hooks, agents, commands), cross-skill
   conflicts and token budgets.
4. Checks of `claude plugin eval` case files before a run.
5. A Rust library for embedding all of this.

**Only skill-creator**

1. Output evals: with-skill against baseline runs, graded, with benchmark statistics.
2. A review page where a person reads outputs and leaves feedback, and iteration after
   iteration of improving the skill with that feedback.
3. Description optimisation with a held-out test set.
4. A guided process for writing the skill in the first place.
5. Packaging to `.skill` for Claude.ai and the API.
