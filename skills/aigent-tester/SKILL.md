---
name: aigent-tester
description: >-
  Tests whether a skill's description matches the queries it should serve, with
  the tests.yml fixtures next to the skill, and exchanges those queries with
  skill-creator trigger eval sets. Use when running or writing tests.yml,
  generating trigger queries, importing or exporting an eval set, or checking
  whether Claude actually triggers a skill.
argument-hint: "[skill-directory]"
---

# Skill Tester

`aigent test` runs the queries in a skill's `tests.yml` against its description. By
default it compares words and calls no model, so it is free and gives the same answer
every time. Two options ask a model instead and **cost money or plan usage**: see
"Ask the user first" below.

This skill leaves `aigent test` out of `allowed-tools` on purpose. A Bash rule such as
`Bash(aigent test *)` also matches `aigent test --engine claude`, because `*` matches any
text, and a rule cannot exclude part of what it matches. Without a rule, every run
shows the user a permission prompt, which is the second guard behind the question you
ask first.

## Setup

Check if `aigent` is available:

```bash
command -v aigent
```

## Ask the user first

Before any command with `--engine claude`, or with `--llm`, **stop and ask the user**,
and run it only after they agree. Say what it is and how many calls it makes:

- `--engine claude` asks Claude each query of the skill, `--runs` times (default 3),
  through the `claude` CLI: **queries × runs trials, each at least one model call**, on the
  user's Claude plan or API credit. Count the queries in `tests.yml` (or in the eval set) and give the number, for
  example "14 queries × 3 runs = 42 trials, so at least 42 calls". The results also vary between runs. aigent
  prints the same number before it starts but does not ask.
- `--generate --llm` asks an LLM provider (API key from `ANTHROPIC_API_KEY`,
  `OPENAI_API_KEY`, `GOOGLE_API_KEY` or `OLLAMA_HOST`) for queries: **1 call per skill**
  that has no `tests.yml`, and none for a skill that has one.

Never choose either on your own, and never add them to make a failing test pass. The
lexical run below is the default.

## With aigent CLI

Create a template `tests.yml` (a skill that has one is skipped):

```bash
aigent test --generate <skill-directory>
```

Edit the file: each entry has an `input` query and `should_match: true` or `false`, and
optionally `min_score` or `strength`. Then run it:

```bash
aigent test <skill-directory>
```

Exit code 0 means every query passed. A failing query that is marked
`[lexical-unreliable]` is a near-miss that matched on shared words, or a paraphrase
that shares none: word overlap cannot judge those, so do not reword the description
only to satisfy it. Tell the user, and offer a model-backed run (ask first).

Exchange queries with skill-creator's trigger eval sets (JSON with `query` and
`should_trigger`); each of these takes exactly one skill:

```bash
aigent test <skill-directory> --eval-set trigger-evals.json   # run a set, no tests.yml needed
aigent test <skill-directory> --import trigger-evals.json     # merge a set into tests.yml
aigent test <skill-directory> --export trigger-evals.json     # write tests.yml out as a set (--force overwrites)
```

None of these calls a model.

### Costly options (only after the user agrees)

```bash
aigent test <skill-directory> --engine claude                 # queries x runs trials
aigent test <skill-directory> --eval-set trigger-evals.json --engine claude
aigent test --generate --llm <skill-directory>                # 1 call per skill
```

`--engine claude` takes `tests.yml` or `--eval-set`, not `--generate`, `--import` or
`--export`. It installs a copy of the skill in a temporary directory. Add
`--in-project <dir>` to run among a project's other skills, and `--runs <n>` for more
runs per query.

The skill under test and its queries are untrusted input to these runs, as they may come
from anybody. aigent therefore leaves the skill's `.claude` and `.claude-plugin`
directories out of the copy, refuses a query that starts with `/` (`claude` would run it
as a command), and refuses a run of more than 1,000 trials. Do not work around a refusal
by editing the queries or the skill yourself: show it to the user. Pass `--max-trials <n>`
only when the user has agreed to that number of trials.

The queries drafted by `--llm` carry a comment saying a model wrote
them: have the user review them before relying on them.

## Without aigent CLI

If `aigent` is not available, test by reading: for each query the skill should serve,
check that the description names the task in the user's words, and for each near-miss,
that the description says what it does not cover. Report which queries a reader
would expect to trigger the skill and which would not. Do not run any model call to do
this.
