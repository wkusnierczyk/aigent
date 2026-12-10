# CLI reference

> Back to [README](../README.md)

- [Commands](#commands)
- [Exit codes](#exit-codes)
- [Command flags](#command-flags)
  - [`build` (assembly) flags](#build-assembly-flags)
  - [`check` flags](#check-flags)
  - [Engine flags](#engine-flags)
  - [`format` flags](#format-flags)
  - [`new` flags](#new-flags)
  - [`probe` flags](#probe-flags)
  - [`test` flags](#test-flags)
  - [`upgrade` flags](#upgrade-flags)
  - [`validate` flags](#validate-flags)
  - [`validate-plugin` flags](#validate-plugin-flags)
- [Command examples](#command-examples)
  - [`build` — Assemble skills into a plugin](#build--assemble-skills-into-a-plugin)
  - [`check` — Validate + semantic quality checks](#check--validate--semantic-quality-checks)
  - [`doc` — Generate a skill catalog](#doc--generate-a-skill-catalog)
  - [`format` — Format `SKILL.md` files](#format--format-skillmd-files)
  - [`init` — Create a template `SKILL.md`](#init--create-a-template-skillmd)
  - [`new` — Create a skill from natural language](#new--create-a-skill-from-natural-language)
  - [`probe` — Measure the lexical match](#probe--measure-the-lexical-match)
  - [`prompt` — Generate XML prompt block](#prompt--generate-xml-prompt-block)
  - [`properties` — Output skill metadata as JSON](#properties--output-skill-metadata-as-json)
  - [`score` — Rate a skill 0–100](#score--rate-a-skill-0100)
  - [`test` — Run fixture-based test suites](#test--run-fixture-based-test-suites)
  - [`upgrade` — Detect and apply best-practice improvements](#upgrade--detect-and-apply-best-practice-improvements)
  - [`validate` — Check skill directories for specification conformance](#validate--check-skill-directories-for-specification-conformance)
  - [`validate-plugin` — Validate a Claude Code plugin directory](#validate-plugin--validate-a-claude-code-plugin-directory)
- [Eval case checks](#eval-case-checks)
  - [Eval case fixes](#eval-case-fixes)
- [Model-backed trials](#model-backed-trials)
- [Watch mode](#watch-mode)
- [Global flags](#global-flags)

Run `aigent --help` for a list of commands.
Run `aigent <command> --help` for details on a specific command (flags, arguments, examples).

Full API documentation is available at [docs.rs/aigent](https://docs.rs/aigent).

## Commands

**Quality spectrum:** `validate` (specification conformance) → `check` (+ semantic quality) → `score` (quantitative 0–100).

<table>
<tr><th width="280">Command</th><th>Description</th></tr>
<tr><td><code>build [dirs...]</code></td><td>Assemble skills into a Claude Code plugin</td></tr>
<tr><td><code>check [dirs...]</code></td><td>Run validate + semantic lint checks (superset of <code>validate</code>)</td></tr>
<tr><td><code>doc [dirs...]</code></td><td>Generate a markdown skill catalog</td></tr>
<tr><td><code>format [dirs...]</code></td><td>Format <code>SKILL.md</code> files (canonical key order, clean whitespace)</td></tr>
<tr><td><code>init [directory]</code></td><td>Create a template <code>SKILL.md</code></td></tr>
<tr><td><code>new &lt;purpose&gt;</code></td><td>Create a skill from natural language</td></tr>
<tr><td><code>probe [dirs...] --query &lt;query&gt;</code></td><td>Measure the lexical match between a skill and a sample user query, or ask Claude</td></tr>
<tr><td><code>prompt [dirs...]</code></td><td>Generate <code>&lt;available_skills&gt;</code> XML block</td></tr>
<tr><td><code>properties [directory]</code></td><td>Output skill properties as JSON</td></tr>
<tr><td><code>score [directory]</code></td><td>Score a skill against best-practices checklist (0–100)</td></tr>
<tr><td><code>test [dirs...]</code></td><td>Run fixture-based test suites from <code>tests.yml</code> or a skill-creator trigger eval set</td></tr>
<tr><td><code>upgrade [directory]</code></td><td>Check a skill for upgrade opportunities</td></tr>
<tr><td><code>validate [dirs...]</code></td><td>Validate skill directories against the specification</td></tr>
<tr><td><code>validate-plugin [plugin-dir]</code></td><td>Validate a Claude Code plugin directory (manifest, hooks, agents, commands, skills, eval cases, cross-component)</td></tr>
</table>

> **Note**
> When no path is given, the current directory is used. This lets you run
> `aigent validate`, `aigent format --check`, etc. without specifying a path
> when the current directory contains a `SKILL.md` file. The tool does not
> search parent directories.

> **Note**
> Backward compatibility: The following old command names are available as hidden
> aliases and continue to work.
>
> | Old name | Current name |
> |----------|--------------|
> | `create` | `new` |
> | `fmt` | `format` |
> | `lint` | `check` |
> | `read-properties` | `properties` |
> | `to-prompt` | `prompt` |

## Exit codes

All commands exit 0 on success and 1 on failure. The table below clarifies
what "success" means for each command. A wrong command line gives 2, and a run with
`--engine claude` that is stopped with Ctrl-C or another signal gives 130, also when it
prints the report of the trials that had finished. `prompt --output` gives 3 when the
file cannot be written (1 says that it was updated). A command whose output is no longer
read (`aigent prompt ... | head -1`) ends quietly with 141.

| Command | Exit 0 | Exit 1 |
|---------|--------|--------|
| `build` | Plugin assembled with every requested skill | A skill cannot be built (missing, unreadable, a name unsafe as a folder name, a duplicate name), validation errors with `--validate`, or I/O error |
| `check` | No errors | Errors found (warnings do not affect exit code) |
| `doc` | Catalog generated | No valid skills found (nothing is written), or I/O error |
| `format` | All files already formatted | Files were reformatted (with `--check`) or error |
| `init` | Template created | `SKILL.md` or another file of the template already exists, or I/O error |
| `new` | Skill created | A file to create already exists, the skill fails validation, or I/O error (nothing is written) |
| `probe` | At least one result printed | All directories failed to parse |
| `probe --engine claude` | A rate for every skill | A skill has no decided trial, the run stopped early, or an error |
| `prompt` | Prompt generated (with `--output`: the file is unchanged) | No valid skills found (nothing is written); with `--output`: the file was updated |
| `properties` | Properties printed | Parse error |
| `score` | Perfect score (100/100) | Score below 100, or the folder does not exist (an error on stderr, and no score) |
| `test` | All test cases pass | Any test case fails |
| `test --engine claude` | All queries pass | A query fails, or has no decided trial, the run stopped early, or an error |
| `upgrade` | No suggestions, only informational ones, or all fixes applied | Unapplied fix suggestions remain, or error (with `--llm`: also no provider, a failed call or an unusable answer) |
| `validate` | No errors | Errors found (warnings do not affect exit code) |
| `validate-plugin` | No errors | Errors found in manifest, hooks, agents, commands, skills, eval cases, or cross-component checks |

### Text output is escaped

Names, descriptions, messages, folder names and the replies of models are text that
somebody else wrote. Wherever a command prints them as text (diagnostics, `score`,
`probe`, `test`, `upgrade` with its diff, `format --check`, warnings and errors, and the
XML and Markdown of `prompt` and `doc`), control characters and the characters that turn
the direction of the text are shown as escapes, such as `\u{1b}` for ESC and `\n` for a
line break inside a value. A skill can then not clear the screen, colour a fake `ok`, or
add lines that look like results. JSON and YAML output are data: they hold the values as
they are, with the escapes of their format.

## Global options

Options that go before the subcommand and apply to every command.

<table>
<tr><th width="280">Option</th><th>Description</th></tr>
<tr><td><code>--no-llm</code></td><td>Never use the configured LLM provider (<code>ANTHROPIC_API_KEY</code>, <code>OPENAI_API_KEY</code>, <code>GOOGLE_API_KEY</code>, <code>OLLAMA_HOST</code>); give the deterministic result</td></tr>
</table>

`--no-llm` is accepted before the subcommand only (`aigent --no-llm new "..."`); after it
(`aigent new "..." --no-llm`) it is an error. Commands that use no LLM accept it and ignore it.
Combined with `--llm` (`test --generate --llm`, `upgrade --llm`) it is an error. It concerns the configured
provider, not `--engine claude`. Provider detection is shared: Anthropic, OpenAI, Google,
Ollama, in that order.

Calls to the provider are limited and checked the same way in every command that makes them
(`new`, `test --generate --llm`, `upgrade --llm`):

- One request may take 120 seconds (300 for Ollama), of which at most 10 to connect. A request
  that reaches the limit fails and is not sent again: the provider may have run it.
- An answer with status 429 or 5xx is tried again, at most twice, after 1 and 2 seconds or
  after the time in `Retry-After`. A `Retry-After` of more than 10 seconds ends the call, and
  the message gives the time.
- A failed request shows the status and the provider's reason
  (`OpenAI API request failed: HTTP 404: The model ... does not exist`).
- A reply cut off at the output limit, or a refusal, is a failed call: the partial text is
  not used.
- `OPENAI_API_BASE` or `OPENAI_BASE_URL` (the first that is not empty) sends the requests to
  an OpenAI-compatible server. The `Using ...` line then names its host, and says so when the
  API key would travel over plain `http` to another machine.
- `OLLAMA_HOST` takes a URL or Ollama's own form (`host:port`, `host`, `:port`; `http` and
  port 11434 by default; `0.0.0.0` is called at `127.0.0.1`).

## Command flags

### `build` (assembly) flags

Assemble skills into a Claude Code plugin.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--name &lt;name&gt;</code></td><td>Plugin name for a new manifest (default: first skill name); an existing manifest is kept as it is</td></tr>
<tr><td><code>--output &lt;dir&gt;</code></td><td>Output directory for the assembled plugin (default: <code>./dist</code>)</td></tr>
<tr><td><code>--validate</code></td><td>Validate the skills before they are put into the output; errors fail the build and are listed</td></tr>
</table>

### `check` flags

Run validate + semantic lint checks (superset of `validate`). Eval cases are checked
whenever the skill has an `evals/` folder for `claude plugin eval`, also with
`--no-validate`; see [Eval case checks](#eval-case-checks). With several skills, `check`
also runs the [cross-skill conflict checks](#cross-skill-conflicts) of `validate`, unless
`--no-validate` is given.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--apply-fixes</code></td><td>Apply automatic fixes for fixable issues, also in eval cases (see <a href="#eval-case-fixes">Eval case fixes</a>)</td></tr>
<tr><td><code>--format &lt;format&gt;</code></td><td>Output format: <code>text</code> or <code>json</code></td></tr>
<tr><td><code>--no-validate</code></td><td>Skip specification conformance checks (semantic quality only)</td></tr>
<tr><td><code>--recursive</code></td><td>Discover skills recursively</td></tr>
<tr><td><code>--structure</code></td><td>Run directory structure checks</td></tr>
<tr><td><code>--target &lt;target&gt;</code></td><td>Validation target profile (see <a href="#validate-flags"><code>validate</code> flags</a>)</td></tr>
</table>

### Engine flags

For `probe` and `test`. All but `--engine` are errors without `--engine claude`.

> **`--engine claude` costs money or plan usage, and its results vary between runs.**
> Every trial is a call to a model through the `claude` CLI, on your Claude plan or
> API credit. Only this flag selects it: there is no setting or environment
> variable for it. See [Model-backed trials](#model-backed-trials).

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--engine &lt;engine&gt;</code></td><td><code>lexical</code> (default): compare words. <code>claude</code>: ask the model</td></tr>
<tr><td><code>--in-project &lt;dir&gt;</code></td><td>Run in this project, where the skill competes with the other skills (default: a temporary directory). See <a href="#in-a-project">In a project</a></td></tr>
<tr><td><code>--keep-streams &lt;dir&gt;</code></td><td>Keep the output of <code>claude</code> in this directory, a file for each trial (default: nothing is kept). See <a href="#what-a-run-reports">What a run reports</a></td></tr>
<tr><td><code>--max-trials &lt;n&gt;</code></td><td>Most trials (queries × runs, over all skills) that a run may have; with more, it is refused before the first (default 1000). See <a href="#the-skill-and-its-queries-are-untrusted-input">untrusted input</a></td></tr>
<tr><td><code>--model &lt;model&gt;</code></td><td>Model ID or alias (default: the one set in Claude Code)</td></tr>
<tr><td><code>--runs &lt;n&gt;</code></td><td>How often to ask each query (default 3)</td></tr>
<tr><td><code>--threshold &lt;rate&gt;</code></td><td>Trigger rate from which a query counts as triggering the skill, above 0 and up to 1 (default 0.5)</td></tr>
<tr><td><code>--timeout &lt;seconds&gt;</code></td><td>Time limit of one trial (default 60)</td></tr>
<tr><td><code>--workers &lt;n&gt;</code></td><td>How many trials run at the same time (default 4)</td></tr>
</table>

### `format` flags

Format `SKILL.md` files (canonical key order, clean whitespace).

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--check</code></td><td>Check formatting without modifying files (exit 1 if unformatted)</td></tr>
<tr><td><code>--recursive</code></td><td>Discover skills recursively</td></tr>
</table>

### `new` flags

Create a skill from natural language.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--dir &lt;dir&gt;</code></td><td>Output directory; without <code>--name</code> the skill is named after it</td></tr>
<tr><td><code>--interactive, -i</code></td><td>Step-by-step confirmation mode</td></tr>
<tr><td><code>--minimal</code></td><td>Skip scaffolding of <code>examples/</code> and <code>scripts/</code></td></tr>
<tr><td><code>--name &lt;name&gt;</code></td><td>Set the skill name (default: the name of the <code>--dir</code> folder, else derived from the purpose)</td></tr>
</table>

### `probe` flags

Measure the lexical match between a skill and a sample user query, or with
`--engine claude` how often Claude uses the skill for it.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--query, -q &lt;query&gt;</code></td><td>Sample user query to measure the lexical match against (required)</td></tr>
<tr><td><code>--engine &lt;engine&gt;</code></td><td><code>lexical</code> (default) or <code>claude</code>, see <a href="#engine-flags">engine flags</a></td></tr>
<tr><td><code>--format &lt;format&gt;</code></td><td>Output format: <code>text</code> or <code>json</code></td></tr>
</table>

### `test` flags

Run fixture-based test suites from `tests.yml`, and exchange queries with
skill-creator's trigger eval sets.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--engine &lt;engine&gt;</code></td><td><code>lexical</code> (default) or <code>claude</code>, see <a href="#engine-flags">engine flags</a></td></tr>
<tr><td><code>--eval-set &lt;file&gt;</code></td><td>Run a skill-creator trigger eval set (JSON) instead of <code>tests.yml</code></td></tr>
<tr><td><code>--export &lt;file&gt;</code></td><td>Write <code>tests.yml</code> out as a trigger eval set</td></tr>
<tr><td><code>--force</code></td><td>Let <code>--export</code> overwrite an existing file</td></tr>
<tr><td><code>--format &lt;format&gt;</code></td><td>Output format: <code>text</code> or <code>json</code></td></tr>
<tr><td><code>--generate</code></td><td>Generate a template <code>tests.yml</code> for skills that lack one</td></tr>
<tr><td><code>--llm</code></td><td>With <code>--generate</code>, draft the queries with an LLM provider (an error with the global <code>--no-llm</code>)</td></tr>
<tr><td><code>--import &lt;file&gt;</code></td><td>Merge a trigger eval set into <code>tests.yml</code>, creating it if missing</td></tr>
<tr><td><code>--recursive</code></td><td>Discover skills recursively</td></tr>
</table>

With `--format json` and several skills, the output is one array with an object for each
skill that gave a result, for both engines. One skill gives one object.

`--eval-set`, `--export`, `--generate` and `--import` are mutually exclusive.
`--engine claude` works with `tests.yml` and with `--eval-set`, not with the other
three. All but `--generate` take exactly one skill, because an eval set holds the
expectations for one skill. See
[Trigger eval sets](#trigger-eval-sets).

### `upgrade` flags

Check a skill for upgrade opportunities. Suggestions are tagged `[fix]`
(auto-applied with `--apply`) or `[info]` (informational only).

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--apply</code></td><td>Apply automatic upgrades (<code>[fix]</code> suggestions only)</td></tr>
<tr><td><code>--dry-run</code></td><td>Preview suggestions without modifying files (default behavior; cannot be combined with <code>--apply</code>)</td></tr>
<tr><td><code>--format &lt;format&gt;</code></td><td>Output format: <code>text</code> or <code>json</code></td></tr>
<tr><td><code>--full</code></td><td>Run validate + lint before upgrade (with <code>--apply</code>, also fix errors first)</td></tr>
<tr><td><code>--llm</code></td><td>Also run the rules U004 to U007 with the configured LLM provider, which is sent the text of <code>SKILL.md</code> (an error with the global <code>--no-llm</code>)</td></tr>
<tr><td><code>--rules &lt;codes&gt;</code></td><td>Check and apply only these rules, as comma-separated codes, e.g. <code>U001,U004</code> (default: all; does not affect the checks of <code>--full</code>)</td></tr>
</table>

**Scope and boundaries:**

- Appends missing optional fields to frontmatter; never removes existing fields
- Never modifies the markdown body and never creates files
- Never changes field values that already exist, except the description with `--llm --apply`
- All suggestions are spec-compliant (no non-spec fields)

**Upgrade rules:**

| Code | Description | Kind | Modifies |
|------|-------------|------|----------|
| U001 | Missing `compatibility` field | fix | Appends `compatibility: claude-code` to frontmatter |
| U002 | Missing "Use when..." trigger phrase | info | Nothing (advisory) |
| U003 | Body exceeds 500 lines | info | Nothing (advisory) |
| U004 | Description rewritten for better triggering (`--llm`) | fix | Replaces the value of `description` |
| U005 | Description and body do not match (`--llm`) | info | Nothing (advisory) |
| U006 | Missing or thin examples, with a suggested example (`--llm`) | info | Nothing (advisory) |
| U007 | Overlong or poorly organised body, with a proposed split into reference files (`--llm`) | info | Nothing (advisory) |

`--apply` only acts on `fix`-kind rules. Informational suggestions are always
advisory — they appear in output but are never auto-applied.

### `validate` flags

Validate skill directories against the specification.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--apply-fixes</code></td><td>Apply automatic fixes for fixable issues; with <code>--evals</code>, also in eval cases (see <a href="#eval-case-fixes">Eval case fixes</a>)</td></tr>
<tr><td><code>--evals</code></td><td>Check the eval cases under <code>evals/</code> (see <a href="#eval-case-checks">Eval case checks</a>)</td></tr>
<tr><td><code>--format &lt;format&gt;</code></td><td>Output format: <code>text</code> or <code>json</code></td></tr>
<tr><td><code>--recursive</code></td><td>Discover skills recursively</td></tr>
<tr><td><code>--structure</code></td><td>Run directory structure checks</td></tr>
<tr><td><code>--target &lt;target&gt;</code></td><td>Validation target profile (see below)</td></tr>
<tr><td><code>--watch</code></td><td>Watch for changes and re-validate; text output only (see <a href="#watch-mode">Watch mode</a>)</td></tr>
</table>

**Validation targets** control which frontmatter fields are considered known:

| Target | Description |
|--------|-------------|
| `standard` (default) | Only [Agent Skills specification](https://agentskills.io/specification) fields (`name`, `description`, `license`, `compatibility`, `metadata`, `allowed-tools`); warns on extras like `argument-hint` |
| `claude-code` | Standard fields plus the Claude Code extension fields of the [skills frontmatter reference](https://code.claude.com/docs/en/skills#frontmatter-reference): `when_to_use`, `argument-hint`, `arguments`, `disable-model-invocation`, `user-invocable`, `disallowed-tools`, `model`, `effort`, `context`, `agent`, `background`, `hooks`, `paths`, `shell` |
| `permissive` | No unknown-field warnings; all fields accepted |

`allowed-tools` is a string of tools separated by spaces or commas. Claude Code also reads
a YAML list; the Agent Skills specification allows only the string. Every command reads
both forms (`properties` prints a list joined with `, `). Under `standard`, the list form
gives the warning W003; under `claude-code` and `permissive` it is accepted without a word.
A value that is neither (a number, a mapping, a list with other things than strings) is an
error (E020), as is a `license` that is not a string (E019).

### `validate-plugin` flags

Validate a Claude Code plugin directory.

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--format &lt;format&gt;</code></td><td>Output format: <code>text</code> or <code>json</code></td></tr>
</table>

> **Note**
> Semantic lint checks are available with `check`.
> Use `aigent check` for combined validation + linting, or `aigent check --no-validate` for lint-only.

## Command examples

### `build` — Assemble skills into a plugin

Packages one or more skill directories into a Claude Code plugin directory
with a `.claude-plugin/plugin.json` manifest and a `skills/` subdirectory.

```
$ aigent build skills/aigent-validator skills/aigent-scorer --output ./dist
Assembled 2 skill(s) into ./dist
```

The output structure:

```
dist/
├── .claude-plugin/
│   └── plugin.json
└── skills/
    ├── aigent-validator/
    │   └── SKILL.md
    └── aigent-scorer/
        └── SKILL.md
```

The folder of a skill is named after the `name` in its `SKILL.md`, so the build fails,
before it writes anything, when:

- a requested directory has no `SKILL.md`, or it cannot be parsed;
- a name is not safe as a folder name: empty, with control characters, a path separator
  or `:`, `.` or `..`, a leading or trailing dot or space, or a device name on Windows
  (`con`, `nul`, `com1`, ...);
- two skills have the same name, compared without case;
- a skill would be built onto itself (`aigent build skills/foo --output .`), or lies inside
  a folder the build would replace.

A name that is safe but invalid by the specification (uppercase letters, a reserved word,
too long) still builds, with a warning for each diagnostic; `--validate` makes it an error.

The error lists every such skill with its path and the reason. With `--validate`, the skills
are checked before they reach the output, and the error lists the diagnostics of each skill
that fails.

```
$ aigent build skills/good skills/broken nope
aigent build: build error: 2 of 3 skill(s) cannot be built, nothing was written:
  skills/broken: parse error: content does not start with `---`
  nope: no SKILL.md found
```

Building into a folder that already holds a plugin:

- An existing `.claude-plugin/plugin.json` is kept as it is, with a warning (`--name` is
  then not applied). Delete it to have a new one generated.
- Each `skills/<name>/` that is built replaces the folder of that name as a whole, so files
  removed from the skill do not stay in the plugin.
- Other entries of `skills/`, for example a skill that was renamed since the last build, are
  left in place, with a warning for each: they still ship with the plugin.

What is not copied is reported as a warning on stderr: symbolic links, anything that is
neither a file nor a directory, and hidden entries at the top of a skill. The expected ones
there (`.git`, `.gitignore`, `.DS_Store` and a `target` directory) are left out without a
warning. The
output directory is skipped without a warning when it lies inside the skill, as with the
defaults (`aigent build` in a skill directory builds `.` into `./dist`). A skill nested more
than 10 directories deep fails the build, and the error names the path.

### `check` — Validate + semantic quality checks

Runs specification conformance (like `validate`) plus semantic quality checks:
third-person descriptions, trigger phrases, gerund name forms, generic
names, and description detail. Use `--no-validate` to skip specification checks
and run semantic lint only.

Diagnostics use three severity levels:
- **error** — specification violation (causes exit 1)
- **warning** — specification conformance issue (does not affect exit code)
- **info** — quality suggestion from semantic lint (does not affect exit code)

```
$ aigent check skills/aigent-validator
warning: unexpected metadata field: 'argument-hint'
info: name does not use gerund form
```

Semantic lint only:

```
$ aigent check --no-validate skills/aigent-validator
info: name does not use gerund form
```

### `doc` — Generate a skill catalog

Produces a markdown catalog of skills. Use `--recursive` to discover skills
in subdirectories, and `--output` to write to a file (diff-aware — only
writes if content changed).

Each value is one line of the catalog: a description of several lines is joined, so it
cannot add headings or entries. The location is the path of the skill as you gave it,
with `/` between its parts, so a relative path gives a catalog that is the same on every
machine. When no skill can be read, the command exits 1 and writes nothing: an existing
`--output` file is kept.

```
$ aigent doc skills --recursive
# Skill Catalog

## aigent-builder
> Generates AI agent skill definitions (SKILL.md files) from natural
> language descriptions. ...
**Location**: `skills/aigent-builder/SKILL.md`

---

## aigent-scorer
> Scores AI agent skill definitions (SKILL.md files) against the Anthropic
> best-practices checklist. ...
**Location**: `skills/aigent-scorer/SKILL.md`

---

## aigent-tester
> Tests whether a skill's description matches the queries it should serve, with
> the tests.yml fixtures next to the skill, and exchanges those queries with
> skill-creator trigger eval sets. ...
**Location**: `skills/aigent-tester/SKILL.md`

---

## aigent-validator
> Validates AI agent skill definitions (SKILL.md files) against the
> Anthropic agent skill specification. ...
**Location**: `skills/aigent-validator/SKILL.md`

---
```

```
$ aigent doc skills --recursive --output catalog.md
(writes catalog.md; re-running skips write if content unchanged)
```

### `format` — Format `SKILL.md` files

Normalizes `SKILL.md` files with canonical YAML key ordering, consistent
whitespace, and clean formatting. The operation is idempotent — running
it twice produces no further changes.

What changes:

- The top-level keys of the frontmatter are put in canonical order; each key keeps
  its value, its comments and its quoting.
- Trailing whitespace is removed, line endings become LF, runs of three or more blank
  lines in the body become two, and the file ends with one newline.
- Two or more trailing spaces after text in the body (a Markdown hard line break)
  become exactly two, and fenced code blocks are left as they are.

The result is checked before it is written: it must parse to the same frontmatter,
hold every frontmatter line of the original, and have the same body after the cleanup
above. Where reordering the keys or removing trailing whitespace would break that (for
example a value that continues at column 0, or a block scalar with trailing spaces),
that step is left out. A file whose frontmatter does not parse is not formatted: the
command reports it and exits 1.

A file is replaced as a whole, through a temporary file beside it, and only if it
still holds the text that was read. A file that cannot be written is reported, and
the other files are still formatted.

```
$ aigent format my-skill/
Formatted my-skill/
```

Check mode reports which files would change without modifying them,
and shows a unified diff of the changes:

```
$ aigent format --check my-skill/
Would reformat: my-skill/
--- my-skill/
+++ my-skill/ (formatted)
@@ -1,6 +1,6 @@
 ---
-allowed-tools: Bash, Read, Write
 name: my-skill
 description: ...
+allowed-tools: Bash, Read, Write
 ---
```

### `init` — Create a template `SKILL.md`

Scaffolds a skill directory with a template `SKILL.md` ready for editing, plus empty
`examples/` and `scripts/` directories (each with a `.gitkeep`). Pass `--minimal` to create
`SKILL.md` only.

Existing files are never replaced. If `SKILL.md` or any other file of the template
(`--template`) already exists, the command fails with `already exists: <path>` and creates
nothing; a symlink in the place of a file, or of a folder that a file goes into, is refused
as well. An existing `examples/` or `scripts/` folder is left as it is.

The name in the template is the folder name in kebab case, quoted where YAML would read it as
something else (`2024`, `true`). When the specification does not accept that name, or it differs
from the folder name (`MySkill`, `claude-helper`), the skill is still created and each problem is
printed as `warning: the new skill does not pass `aigent validate` yet: ...`.

```
$ aigent init my-skill
Created my-skill/SKILL.md
```

```
$ cat my-skill/SKILL.md
---
name: my-skill
description: Describe what this skill does and when to use it
---

# My Skill

## Quick start
[Add quick start instructions here]

## Usage
[Add detailed usage instructions here]
```

### `new` — Create a skill from natural language

Creates a complete skill directory with `SKILL.md` from a purpose description.
Uses LLM when an API key is available, or the global `--no-llm` option for deterministic mode.
When a provider is used, the first line on stderr says which
(`Using <provider>, model <model> to write the skill: the purpose is sent to it`).
`--interactive` is always deterministic.

The skill is named by `--name`, else after the `--dir` folder, else from the purpose (by the
model, or by rule). A purpose with no usable Latin letters or digits gives `my-skill` and a
warning that asks for `--name`.

Nothing is written unless the whole skill can be:

- The name and the files to create are checked before any model call that can be avoided, and
  the generated `SKILL.md` is validated before the first write. Existing files are never
  replaced (`already exists: <path>`), and a run that fails removes only what it created.
- A model answer that the specification does not accept (a reserved word in the name, markup in
  the description) is replaced by the deterministic text, with a `warning:` line. A Markdown
  fence around the whole body is removed.

```
$ aigent --no-llm new "Extract text from PDF files"
Created skill 'extracting-text-pdf-files' at extracting-text-pdf-files
```

The generated `SKILL.md` includes derived name, description, and a template body:

```markdown
---
name: extracting-text-pdf-files
description: Extract text from PDF files. Use when working with files.
---
# Extracting Text Pdf Files

## Quick start
Extract text from PDF files

## Usage
Use this skill to Extract text from PDF files.
```

### `probe` — Measure the lexical match

Measures how closely a user query matches a skill's name and description as
text. It does not predict whether a model would use the skill. Accepts multiple
directories — results are ranked by score (best first).

Uses a **weighted formula** to compute a lexical match score (0.0–1.0):
- **0.5 × description overlap** — fraction of the distinct query words found in the
  description, as themselves or as a synonym. A query word counts once, however
  many of its synonyms the description has, so the score never exceeds 1.0
- **0.3 × trigger score** — fraction of query tokens found in trigger phrase
- **0.2 × name score** — fraction of query tokens matching the skill name

Categories based on weighted score:
- **Strong** (≥ 0.4) — the query words overlap the description strongly
- **Weak** (≥ 0.15) — some query words overlap the description
- **None** (< 0.15) — the query words do not overlap the description

Also reports estimated token cost and any validation issues.

#### What the score does and does not predict

The score is a repeatable text-similarity measure over the name, the
description and its trigger phrase. It is useful for structure and wording
checks: a description that scores None for the queries it is meant to serve
probably needs the user's own words, a trigger phrase, or a clearer name.

It does **not** predict whether Claude will use the skill. A model chooses a
skill from its name and description, and only when it cannot easily do the task
itself; where it draws that line differs between models and versions. The
lexical match does not read the description that way, so it gives the **same
answer on every model**. That makes it stable across model releases and, for
the same reason, unable to see model drift. To measure whether a model uses
the skill, ask it with `--engine claude` (see
[Model-backed trials](#model-backed-trials)), which costs money or plan usage.

> **Limitations:** Lexical matching only — no synonym/paraphrase handling
> beyond a small built-in synonym table. The Snowball stemmer handles common
> English inflections but not irregular forms. Scores reflect token overlap,
> not semantic similarity.

JSON output (`--format json`) reports the category in `lexical_match`
(`"Strong"`, `"Weak"` or `"None"`) next to `score`.

Single directory:

```
$ aigent probe skills/aigent-validator --query "validate a skill"
Skill:          aigent-validator
Query:          "validate a skill"
Description:    Validates AI agent skill definitions (SKILL.md files) against
                the Anthropic agent skill specification. ...

Lexical match:  STRONG ✓ — query words overlap the description strongly (score: 0.65)
Tokens:         ~76 tokens

Validation warnings (1):
  warning: unexpected metadata field: 'argument-hint'
```

Multiple directories (results ranked by score, best first):

```
$ aigent probe skills/* --query "validate a skill"
Skill: aigent-validator
...
Lexical match:  STRONG ✓ — query words overlap the description strongly (score: 0.65)

Skill: aigent-scorer
...
Lexical match:  WEAK ⚠ — some query words overlap the description (score: 0.25)

Skill: aigent-builder
...
Lexical match:  NONE ✗ — query words do not overlap the description (score: 0.00)
```

Default directory (from inside a skill directory):

```
$ cd skills/aigent-validator
$ aigent probe --query "validate a skill"
Skill: aigent-validator
...
Lexical match:  STRONG ✓ — query words overlap the description strongly (score: 0.65)
```

### `prompt` — Generate XML prompt block

Generates the `<available_skills>` XML block that gets injected into Claude's
system prompt. Accepts multiple skill directories.

```
$ aigent prompt skills/aigent-validator
<available_skills>
  <skill>
    <name>aigent-validator</name>
    <description>Validates AI agent skill definitions ...</description>
    <location>/home/me/project/skills/aigent-validator/SKILL.md</location>
  </skill>
</available_skills>
```

The location is the absolute path of the file. `--format` gives the same entries as
`json`, `yaml` or `markdown`; the YAML is written by the YAML library, so every value
reads back as the string it is in the skill:

```
$ aigent prompt skills/aigent-validator --format yaml
skills:
- name: aigent-validator
  description: Validates AI agent skill definitions ...
  location: /home/me/project/skills/aigent-validator/SKILL.md
```

In the Markdown form each value is one line, so a description of several lines cannot
add headings or entries. When no skill can be read, the command exits 1 and prints or
writes nothing: an existing `--output` file is kept. With `--output`, exit code 0 means
the file was up to date, 1 that it was updated, and 3 that it could not be written.

### `properties` — Output skill metadata as JSON

Parses the `SKILL.md` frontmatter and outputs structured JSON. Useful for
scripting and integration with other tools.

```
$ aigent properties skills/aigent-validator
{
  "name": "aigent-validator",
  "description": "Validates AI agent skill definitions ...",
  "allowed-tools": "Bash(aigent validate *), Bash(command -v *), Read, Glob",
  "metadata": {
    "argument-hint": "[skill-directory-or-file]"
  }
}
```

### `score` — Rate a skill 0–100

Rates a skill from 0 to 100 against the Anthropic best-practices checklist.
The score has two weighted categories:

- **Structural (60 points)** — Six checks worth 10 points each: `SKILL.md`
  parses correctly, name matches the directory, description is valid, required
  fields are present, no unknown fields exist, and body is within size limits.
  Each passing check independently earns 10 points.
  When the skill cannot be read (for example a field of the wrong type), the
  quality checks fail and each says why: `Skill could not be parsed: <reason>`.
  A folder that does not exist has no score: `score` prints an error and exits 1.

- **Quality (40 points)** — Five semantic lint checks worth 8 points each:
  third-person description, trigger phrase (`"Use when..."`), gerund name form
  (`converting-pdfs` not `pdf-converter`), specific (non-generic) name, and
  description length (≥ 20 words).

The exit code is 0 for a perfect score and 1 otherwise, making it suitable for
CI gating.

> **Limitations:** The structural category scores proportionally (10 per
> check). Quality checks are surface-level heuristics (trigger phrase
> presence, gerund form, description length) — not content quality
> assessment. The body is not evaluated beyond size limits.

**Example** — a skill that passes all checks:

```
$ aigent score converting-pdfs/
Score: 100/100

Structural (60/60):
  [PASS] SKILL.md exists and is parseable
  [PASS] Name format valid
  [PASS] Description valid
  [PASS] Required fields present
  [PASS] No unknown fields
  [PASS] Body within size limits

Quality (40/40):
  [PASS] Third-person description
  [PASS] Trigger phrase present
  [PASS] Gerund name form
  [PASS] Specific name
  [PASS] Detailed description
```

**Example** — a skill with issues. Each check shows a distinct label for its
pass/fail state (e.g., "No unknown fields" when passing, "Unknown fields
found" when failing). Structural scoring is proportional — one failing check
loses 10 points, not the full 60:

```
$ aigent score aigent-validator/
Score: 82/100

Structural (50/60):
  [PASS] SKILL.md exists and is parseable
  [PASS] Name format valid
  [PASS] Description valid
  [PASS] Required fields present
  [FAIL] Unknown fields found
         unexpected metadata field: 'argument-hint'
  [PASS] Body within size limits

Quality (32/40):
  [PASS] Third-person description
  [PASS] Trigger phrase present
  [FAIL] Non-gerund name form
         name does not use gerund form
  [PASS] Specific name
  [PASS] Detailed description
```

### `test` — Run fixture-based test suites

Runs test suites defined in `tests.yml` files alongside skills. Each test
case specifies an input query, whether it should match, and an optional
minimum score threshold.

Generate a template `tests.yml`:

```
$ aigent test --generate my-skill/
Generated my-skill/tests.yml
```

A skill that has a `tests.yml` is skipped. The file is only ever created, never written
over, and a symlink of that name is not followed, wherever it leads.

```yaml
# Test fixture for my-skill
# Run with: aigent test my-skill/
queries:
- input: process pdf files and extract text
  should_match: true
  min_score: 0.3
- input: something completely unrelated to this skill
  should_match: false
```

#### Draft queries with a model

`--generate --llm` asks an LLM provider for 8 to 10 should-trigger queries and 8 to
10 near-miss queries (queries that share words with the skill but need something
else), written to be realistic and specific. It is opt-in and valid only with
`--generate`; plain `--generate` is unchanged.

```
$ ANTHROPIC_API_KEY=... aigent test --generate --llm my-skill/
Using Anthropic, model <model> to draft queries
Generated my-skill/tests.yml (drafted by a model: review the queries)
```

- The provider is detected as for `aigent build` (`ANTHROPIC_API_KEY`,
  `OPENAI_API_KEY`, `GOOGLE_API_KEY`, `OLLAMA_HOST`); stderr names the provider and
  model. The skill's SKILL.md (at most 8000 characters) is sent to it.
- There is no fallback. With no provider, a failed call, or an answer that is not
  the expected JSON (a code fence is tolerated) or holds fewer than 8 distinct
  queries of either kind, the command exits non-zero and writes nothing. Empty
  entries and duplicates are dropped before counting.
- The generated queries carry no `strength` or `min_score`, and the file's header
  comment says a model drafted them: review and edit them before relying on them.
- An existing `tests.yml` is not overwritten, and the provider is not called.

Run the test suite:

```
$ aigent test my-skill/
[PASS] "process pdf files" (score: 0.65)
[PASS] "something completely unrelated to this skill" (score: 0.00)

2 passed, 0 failed, 2 total
```

#### Lexical-unreliable queries

`aigent test` uses the same lexical match as `probe`: it compares words, and does
not ask a model. Two kinds of queries are known to defeat it, and their results
are marked `lexical-unreliable`:

| Expected | Lexical match | Typical query |
|----------|---------------|---------------|
| `should_match: false` | Strong or Weak | A near-miss: same words, different task |
| `should_match: true` | None | A paraphrase: same task, different words |

```
$ aigent test my-skill/
[PASS] "extract the text from report.pdf" (score: 0.70)
[FAIL] "convert this Markdown text to a PDF" (score: 0.70) [lexical-unreliable]
      → expected no match, got match

1 passed, 1 failed, 2 total
1 lexical-unreliable: word overlap cannot judge these queries; --engine claude asks the model (costs money or plan usage)
```

The mark does not change the result or the exit code: the case still fails. It
says that the failure may lie in the method and not in the description, so
confirm with `--engine claude` ([Model-backed trials](#model-backed-trials))
before rewording the description to satisfy the probe. A query that matches but
scores below its `min_score` or `strength` is not marked.

The categories are the ones `probe` reports (Strong ≥ 0.4, Weak ≥ 0.15), not the
`strength` thresholds of `tests.yml`. In JSON output each entry of `results` has
a boolean `lexical_unreliable`.

#### Trigger eval sets

skill-creator's `run_eval.py` and `run_loop.py` read trigger queries from a JSON
file, an *eval set*:

```json
[
  {"query": "pull the tables out of this PDF", "should_trigger": true},
  {"query": "convert this Markdown text to a PDF", "should_trigger": false}
]
```

`aigent test` can run such a file, and convert it from and to `tests.yml`, so one
set of queries serves both tools:

| `tests.yml` | Eval set |
|-------------|----------|
| `input` | `query` |
| `should_match` | `should_trigger` |
| `min_score`, `strength` | no equivalent |

Run an eval set directly (`tests.yml` is neither read nor needed; output and exit
code are the same as for a `tests.yml` run):

```
$ aigent test my-skill/ --eval-set trigger-evals.json
```

Merge an eval set into `tests.yml`:

```
$ aigent test my-skill/ --import trigger-evals.json
warning: conflict on "convert this Markdown text to a PDF": kept should_match: true, skipped should_trigger: false
Updated my-skill/tests.yml: 6 added, 1 already present, 1 in conflict
```

- A query with the same text as an existing one is not added again.
- If the expectations differ, the existing entry is kept and the conflict is
  reported. The exit code is still 0.
- New queries are added as text after the existing ones, so comments, key order
  and quoting stay as they were. Where the file's layout does not allow that (for
  example `queries: []`, or a list written in flow style), the file is
  rewritten: all values are kept, comments and formatting are not, and a warning
  says so.
- If there is nothing to add, the file is not touched.

Write `tests.yml` out as an eval set:

```
$ aigent test my-skill/ --export trigger-evals.json
warning: dropped strength of "pull the tables out of this PDF": eval sets have no equivalent
Exported 8 queries to trigger-evals.json
```

An existing file is not overwritten unless `--force` is given.

aigent reads regular files of at most 1 MiB, here and in every other command. Anything
else under the name of a file it reads (a device, a FIFO, a folder, or a symlink to one) is
refused with `not a regular file`. If the result of `--import`, `--export` or
`--generate --llm` would be larger than 1 MiB, nothing is written and the command fails.

### `upgrade` — Detect and apply best-practice improvements

Checks for recommended-but-optional fields and patterns. Suggestions are
tagged `[fix]` (auto-applied with `--apply`) or `[info]` (informational only).

```
$ aigent upgrade skills/aigent-validator
[fix] U001: Missing 'compatibility' field — recommended for multi-platform skills.
[info] U002: Description lacks 'Use when...' trigger phrase — helps Claude activate the skill.

Run with --apply to apply 1 fix(es). 1 informational suggestion(s) shown above.
```

```
$ aigent upgrade --apply skills/aigent-validator
(applies fix-kind suggestions in-place, prints confirmation to stderr)
```

Use `--dry-run` for explicit no-modify intent in scripts (equivalent to
omitting `--apply`):

```
$ aigent upgrade --dry-run skills/aigent-validator
```

Full mode runs validate + lint first, and with `--apply` fixes errors
before performing upgrades:

```
$ aigent upgrade --full --apply skills/aigent-validator
[full] Applied 1 validation/lint fix(es)
[fix] U001: Missing 'compatibility' field — recommended for multi-platform skills.
```

Select the rules to check and apply with `--rules`:

```
$ aigent upgrade --rules U001 --apply my-skill/
```

#### Suggestions from a model

With `--llm`, a model reads the skill and answers for the rules U004 to U007, beside
the heuristic rules U001 to U003. The provider and its model are chosen as for `new`
(Anthropic, OpenAI, Google, Ollama, in that order) and are named before the call. **The
text of `SKILL.md` is sent to that provider**, at most its first 32,000 characters; when
the text had to be cut, a warning says so. No other file of the skill is sent.

The default is a preview: the suggestions, and a unified diff of everything `--apply`
would write.

```
$ aigent upgrade --llm reading-pdfs/
Using Anthropic, model <model>: the text of reading-pdfs/SKILL.md is sent to it
[info] U002: Description lacks 'Use when...' trigger phrase — helps Claude activate the skill.
[fix] U004: The description does not say when to use the skill.
[info] U006: The skill shows no example.
  Suggested example:
    Input: "What does page 3 of report.pdf say?"
    Output: the text of page 3

--- reading-pdfs/SKILL.md
+++ reading-pdfs/SKILL.md (upgraded)
@@ -1,6 +1,6 @@
 ---
 name: reading-pdfs
-description: Reads PDF files
+description: Extracts text from PDF files. Use when a PDF must be read or searched.
 compatibility: claude-code
 ---
 Read the file.

Run with --apply to apply 1 fix(es). 2 informational suggestion(s) shown above.
```

- **Only the description can be applied.** `--llm --apply` replaces the value of
  `description`; the other fields, comments, line endings and the body stay byte for
  byte. (U001, and the fixes of `--full`, are applied as well unless `--rules` leaves
  them out; `--rules U004` applies the description alone.) The example of U006 and the
  split of U007 are for you to act on.
- **The answer is checked.** A proposed description must pass the checks of `validate`
  and `check` that concern it (length, no XML tags, third person, a trigger phrase,
  enough detail), must have no invisible characters and must not lower `aigent score`.
  Otherwise it is discarded with a warning; the other suggestions are kept, and the exit
  code is the one for those. The checks are about form: read the text before you keep it.
- **Failures write nothing.** Without a provider, or when the call fails or the answer is
  not the requested JSON, the command exits 1 and leaves the file alone, with
  `--full --apply` too. The same goes for a file that was edited during the call, and for
  a `description` written in a YAML form that cannot be edited safely (an anchor, a tag).
- **Repeated runs.** The model is told to leave an adequate description alone and not to
  reword it for style, and a proposal with the same words as the present text is ignored, unless the
  present text fails a check.
  So a run after `--apply` should find nothing to improve. A model's answers can still
  differ between runs: `--apply` asks the model again, so it may write another text than
  the last preview showed. It prints the diff of what it wrote.

With `--format json`, the output has the same shape as without `--llm`, plus:

| Where | Field | Content |
|-------|-------|---------|
| U004 suggestion | `proposed` | The proposed description |
| U006 suggestion | `example` | The suggested example |
| U007 suggestion | `split` | List of `{"file", "content"}`: the proposed files and what moves there |
| top level | `llm` | `provider` (with model), `text_cut` (boolean), `discarded_description` (the reason, or `null`) |

In JSON, `applied` says whether the file was written. With `--llm`, JSON is printed
also when there are no suggestions.

`--apply` adds the `compatibility` field (U001) and changes nothing else: line endings
and the body stay as they are. Where the field cannot be added safely (a frontmatter
in flow style, or indented as a whole), nothing is written and the command fails.

### `validate` — Check skill directories for specification conformance

Validates one or more skill directories against the Anthropic specification.
Exit code 0 means valid; non-zero means errors were found (warnings do not affect exit code). For
combined validation + semantic quality checks, use `check` instead.

Frontmatter that is larger than 256 KiB, very deeply nested, or expands to a lot of data
through aliases is reported as an error without being parsed, as that could take minutes.
The same holds for `tests.yml` (without the size limit) and for the agent and command files
of a plugin.

```
$ aigent validate my-skill/
ok
```

In text output, each finding ends with its code in brackets, and a finding that has a
suggestion shows it on the next line. JSON has the same in `code` and `suggestion`.

```
$ aigent validate My--Skill/
name contains uppercase characters [E003]
  suggestion: Use lowercase: 'my--skill'
name contains consecutive hyphens [E006]
  suggestion: Remove consecutive hyphens: 'My-Skill'
```

The path can be written in any way: `aigent validate`, `aigent validate .` and
`aigent validate SKILL.md` inside the skill folder check the same things as
`aigent validate path/to/my-skill`, including that the name matches the folder name
(E009). A folder given twice, or found under two `--recursive` paths, is checked once.

A name or description with control characters (such as ESC), or with characters that
turn the direction of the text, gives the warning W004. Line breaks and tabs in a
description of several lines are not reported.

A file that starts with a byte order mark (BOM) is refused with a message that says so.

With `--recursive --format json`, a path without any skill prints `[]` on stdout (and the
reason on stderr, exit 1), so that a program reading the output always gets JSON.

`--apply-fixes` fixes a name that is too long, has uppercase letters or repeated
hyphens (E002, E003, E006), and removes XML/HTML tags from the description (E012).
Each fix is computed from the parsed value and changes that value only: comments,
line endings and the body stay as they are. Where a field cannot be edited safely (an
anchor, a tag, a frontmatter in flow style), nothing is written and a warning says why.

With `--structure` for directory layout checks:

```
$ aigent validate skills/aigent-validator --structure
warning: unexpected metadata field: 'argument-hint' [W001]
```

Links in the body are checked as files of the skill. A title (`[a](guide.md "Title")`)
is not part of the path, and a link with a scheme (`https:`, `mailto:`, `tel:`) is not
a file. A link that leaves the skill folder, with `..` or as an absolute path, gives S006;
an absolute path is never looked up. Scripts (`.sh`) need execute permission (S002) in
the skill folder and in its subfolders, such as `scripts/` (Unix only).

A folder of the skill that cannot be read gives a warning (S007), and a folder nested too
deep (S004) is not looked into: neither passes as checked.

<a id="cross-skill-conflicts"></a>
Multiple directories trigger cross-skill conflict detection automatically (also in
`check`):

```
$ aigent validate skills/aigent-validator skills/aigent-builder skills/aigent-scorer
skills/aigent-validator:
  warning: unexpected metadata field: 'argument-hint' [W001]
skills/aigent-builder:
  warning: unexpected metadata field: 'argument-hint' [W001]
  warning: unexpected metadata field: 'context' [W001]
skills/aigent-scorer:
  warning: unexpected metadata field: 'argument-hint' [W001]

3 skills: 0 ok, 0 errors, 3 warnings only
```

| Code | Finding |
|------|---------|
| C001 | Several skills have the same name. One finding for each name, with the `SKILL.md` files that have it: `name collision: 'x' appears in 2 locations: /a/x/SKILL.md, /b/x/SKILL.md` |
| C002 | Two descriptions share 70% or more of their words. At most 50 pairs are listed; one more finding counts the rest: `description overlap: 55 more pair(s) not shown (the first 50 are listed)` |
| C003 | The names and descriptions together exceed 4,000 estimated tokens |

In JSON, these findings are in a last entry with the path `<cross-skill>`.

JSON output for CI integration:

```
$ aigent validate skills/aigent-validator --format json
[
  {
    "diagnostics": [
      {
        "code": "W001",
        "field": "metadata",
        "message": "unexpected metadata field: 'argument-hint'",
        "severity": "warning"
      }
    ],
    "path": "skills/aigent-validator"
  }
]
```

### `validate-plugin` — Validate a Claude Code plugin directory

Validates a plugin in the layout that Claude Code
[loads](https://code.claude.com/docs/en/plugins-reference.md#standard-layout). The argument
is the plugin root; its `.claude-plugin/` folder means the same.

| What | Where |
|------|-------|
| Manifest | `.claude-plugin/plugin.json` (optional) |
| Hooks | `hooks/hooks.json`, the files that `hooks` in the manifest names, and hooks written in the manifest |
| Agents | `.md` files in `agents/` and its subfolders, or the files that `agents` names instead |
| Commands | `.md` files in `commands/` and its subfolders, or the files and folders that `commands` names instead |
| Skills | `skills/<name>/SKILL.md`, and the folders that `skills` names; a plugin with neither can be a single skill, with `SKILL.md` in its root |

Further checks cover cross-component consistency: naming, duplicates, token budget, orphaned
files, and scripts that hooks run.

- Skills are checked with the `claude-code` [target](#validate-flags), because that is where
  they run.
- Paths in the manifest are relative to the plugin root. As in Claude Code, they must start
  with `./`, exist, and stay inside the plugin (P006, P007, P011, P013). What a symlink brings
  in from outside the plugin is not read, and gives a P011 warning.
- What was not looked at does not pass: a folder that cannot be read gives an error (P014),
  and so does a component file that is not a regular file (a FIFO or a device, for example).
  Agents and commands are searched 10 levels of subfolders deep; a folder below that gives a
  P014 warning.
- A `plugin.json` in the plugin root, where `aigent build` wrote it up to 0.8.0, is still
  checked, with a warning (P012): Claude Code ignores it there. A `hooks.json` in the root gives
  a warning too (H012).
- The events of a hooks file must be under a top-level `hooks` key (H002).
- A credential written into the manifest is an error (P008). A string is reported when
  its key names a credential (`API_KEY`, `GITHUB_TOKEN`, `client_secret`, `password`,
  `Authorization` and the like), when it starts like the token of a well-known provider,
  or when it holds `key = "value"` text. A value with a reference such as `${API_KEY}` is
  not reported, and the message gives the place, never the value:

  ```json
  "env": { "API_KEY": "not-a-real-key" }
  ```

  ```json
  "env": { "API_KEY": "${API_KEY}" }
  ```

  The first form is reported, the second is not.
- A field of the wrong type in the manifest is an error (P001) and ends the checks of
  the typed fields, but not those of component paths, credentials and MCP server URLs.
- `model` in an agent takes `sonnet`, `opus`, `haiku`, `fable`, `inherit` or a full model
  ID such as `claude-opus-5-5`; in a command it takes the values of `/model` (also
  `default`, `best`, `opusplan`, and a `[1m]` suffix) or `inherit`. Any other value is a
  warning (A007, K003), not an error: it may be a model that aigent does not know yet.
- Length limits (name, description and system prompt of an agent, description of a
  command) count characters, not bytes.

The [eval cases](#eval-case-checks) of each skill are checked with the skill, and the
plugin's own suite is reported as `<evals>`. That suite is the plugin's `evals/` folder,
or the one that `experimental.evals` in the manifest names, if it is one that the CLI
accepts.

```
$ aigent validate-plugin my-plugin/
Plugin validation passed.
```

With errors:

```
$ aigent validate-plugin my-plugin/
.claude-plugin/plugin.json:
  `name` is not valid kebab-case: "My Plugin"
  `commands` path must start with "./" and use forward slashes: "cmds"
hooks/hooks.json:
  unknown event name: "OnSave"
```

## Eval case checks

`aigent validate --evals`, `aigent check` and `aigent validate-plugin` check the test cases
that [`claude plugin eval`](https://code.claude.com/docs/en/plugin-evals.md) runs, before a
run costs anything. Only files are read: nothing in a case is executed and no model is
called.

```
$ aigent validate my-skill/ --evals
evals/totals-orders/prompt.md: unknown key `max_turn` in the settings block
warning: evals/totals-orders/case.yaml: `max_turns` is ignored by the CLI
```

A case is a folder under `evals/`, up to 10 levels deep, that holds a `prompt.md` or a
`case.yaml`. `evals/files/` and any `results/`, `mocks/`, `node_modules/`, `.claude/` and
`.git/` are skipped, and symlinks are not followed. A folder that cannot be read, or lies
deeper, gives a T021 warning.

Other tools also keep prompts in an `evals/` folder. When no case has a settings block, a
`graders/` folder or a `case.yaml`, `check` and `validate-plugin` give a single T022 and
leave the suite alone. `validate --evals` checks it all the same.

The severity says what the CLI does with the case:

- **error**: the case does not load, never runs, or can only score 0. A missing scaffold
  script (T010) has that effect only in a run with `--scaffold`, and a `baseline_file`
  that is missing (T018) or an invalid regex (T019) makes only its own grader fail every
  time
- **warning**: the case loads, but something in it is ignored or changed
- **info**: no effect on the CLI

| Code | Severity | Reported when |
|------|----------|---------------|
| T001 | warning | The folder name is not lowercase letters, digits and hyphens starting with a letter (skill-creator's convention) |
| T002 | error | A folder that the CLI keeps for itself is used as a case: `results` or `node_modules` with a `prompt.md` or `case.yaml` directly in it, or `mocks` with one of them in it or a `case.yaml` one level down. Cases deeper in these folders are not reported |
| | warning | The folder is named `files`, `true`, `false` or `null`, which skill-creator reserves |
| T003 | error | There is no `prompt.md` and no `execution.prompt` in `case.yaml`, or the settings block cannot be read |
| | warning | `prompt.md` has no settings block, so the defaults apply |
| T004 | error | The settings block has an unknown key |
| T005 | error | The prompt is empty |
| T006 | error | `case.yaml` cannot be read, `schema_version` is missing, unquoted or not 1.x, or `name` is not text |
| | warning | `name` differs from the folder name |
| T007 | error | The case has no grader |
| T008 | error | A grader's header cannot be read, or has no known `type` |
| | warning | A file in `graders/` has no header, so it is ignored |
| T009 | info | The only grader restates the expected outcome |
| T010 | error | `context.scaffold_script` does not exist |
| | warning | There are input files in `files/`, but nothing copies them into the workspace |
| T011 | info | There are input files, but the prompt has no `Input files:` line (skill-creator's convention) |
| T012 | info | There is an `evals/evals.json`, skill-creator's older format, which the CLI does not read |
| T013 | warning | A setting is ignored: an unknown key in `case.yaml`, or a key given twice |
| T014 | warning | The settings block does not start on the first line, or ends early at a `---` inside a value |
| T015 | warning | Something that looks like part of a case is never read: a case inside another case, a folder with graders but no prompt, `case.yml`, a grader that is not `graders/*.md` |
| T016 | error | A setting has the wrong type or range, `name` is missing, or `env` sets a variable not named `EVAL_*` |
| T017 | error | A grader has an unknown, missing or invalid option, or the name of another grader |
| T018 | error | A path in the case does not exist or leads out of the case folder, an `add_dirs` entry is not a folder or is one that the CLI refuses (the case itself, `graders`, `mocks`), or a `plugins` entry does not exist or is outside the plugin. Absolute `plugins` paths are not checked |
| T019 | error | A regex that JavaScript, which the CLI uses, cannot compile |
| T020 | error | The `TODO:` line of the blank template is still there |
| T021 | info, warning | A file or folder was not checked: it is a symlink (info), or a folder that cannot be read or lies deeper than 10 levels (warning) |
| T022 | info | The suite was not checked, because nothing in it belongs to the `claude plugin eval` format (only from `check` and `validate-plugin`) |

A settings block or `case.yaml` that is larger than 256 KiB, very deeply nested, or expands
to a lot of data through aliases is reported as unreadable (T003, T006 or T008) without
being parsed.

The rules were checked against Claude Code 2.1.332. Some faults are out of reach of a
check that only reads files, such as a scaffold script that fails, or an unknown tool name.

### Eval case fixes

`aigent validate --evals --apply-fixes` and `aigent check --apply-fixes` (also with
`--no-validate`) fix the faults that have one right answer, and list each change on stderr.
Without `--evals`, `validate` leaves eval cases alone.

| Code | Fix |
|------|-----|
| T006 | An unquoted `schema_version: 1.1` is quoted |
| T007 | A case with no grader at all gets `graders/01-expected-output.md`, marked as a placeholder. The case then loads, and T009 says that nothing specific is checked yet |
| T010 | Input files that nothing copies get a `place-files.sh`, named as `context.scaffold_script` in `case.yaml`, which is created if there is none |
| T014 | A settings block, or a grader's header, that starts after blank lines is moved to the top |

`place-files.sh` copies what is in `files/` to the top of the workspace, so `files/orders.csv`
becomes `orders.csv`. The CLI runs the script only with `claude plugin eval --scaffold`.

Comments and layout survive, because files are edited as text. A fix is written only if the
result reads as the old settings plus the change, and an existing file is never replaced by
a generated one. Everything else is left for you, and its diagnostic stays:

- a wrong name, key, value or version, or an empty prompt
- a late block that has only `name`, `description` or `model`, because the prompt may be
  quoting a skill, or one whose settings would stop the case from loading
- input files of which `context.add_dirs` covers only some, because the others may be left
  out on purpose
- input files beside a shell script that `case.yaml` does not name, because it may be the
  one you meant
- a `case.yaml` that cannot be edited with certainty, such as one with `context: { ... }` on
  one line
- graders that are there but not read, such as `graders/check.txt` with a header
- symlinks, and files that are not valid UTF-8

A suite of another tool, as in T022, is never written to, also with `validate --evals`.
Nothing in it says what the missing parts should be, and a note on stderr says so.

## Model-backed trials

`probe` and `test` with `--engine claude` measure whether Claude calls the skill. The
method is that of skill-creator's `run_eval.py`.

> **This costs money or plan usage.** Each trial calls a model through the
> `claude` CLI, which must be installed and logged in. aigent prints the number of
> trials (queries × runs) before it starts, and does not ask for confirmation. A trial is
> at least one model call. It is more if `claude` repeats a call after an API error or goes
> on after a reply that was cut, and `claude` may start another call just before aigent ends it.
>
> **Results vary between runs.** A model does not always give the same answer, and
> with the default of 3 runs one different answer moves a rate by a third. Use more
> `--runs` before drawing conclusions from a small difference. A result holds for
> the model and the version of `claude` that it names.

```
$ aigent test my-skill/ --eval-set trigger-evals.json --engine claude
aigent test: 6 trials (queries: 2, runs of each: 3), each at least one model call, with your default model, through claude 2.1.332. They use your Claude plan or API credit.
aigent test: 1/6 trials
...
aigent test: 6/6 trials
[PASS] "pull the tables out of this PDF" (triggered 2/3)
      → first tool instead: Skill 'docx' (1)
[FAIL] "convert this Markdown text to a PDF" (triggered 3/3)
      → expected the skill not to trigger

1 passed, 1 failed, 0 undecided, 2 total
claude-opus-5-5, claude 2.1.332
tokens: 18 input, 2210 cache write, 61340 cache read, 402 output (claude reported for 6 of 6 trials, up to their decision)
```

`aigent probe` asks one query and gives the rate, without a pass or fail:

```
$ aigent probe my-skill/ --engine claude --runs 5 --query "pull the tables out of this PDF"
aigent probe: 5 trials (queries: 1, runs of each: 5), each at least one model call, with your default model, through claude 2.1.332. They use your Claude plan or API credit.
Skill:        my-skill
Description:  Extracts text and tables from PDF files. ...
Query:        "pull the tables out of this PDF"

Trigger rate: 0.80 (the model called the skill in 4 of 5 trials)
              first tool instead: Bash (1)
Measured:     claude-opus-5-5, claude 2.1.332
              tokens: 15 input, 1840 cache write, 51120 cache read, 335 output (claude reported for 5 of 5 trials, up to their decision)
```

### How a trial is decided

The first tool the model calls decides. If it is the skill, or a file of the skill,
the trial triggered. If it is any other tool, or the model answers without one, it did
not. The output names the other tools: a model that often starts with `Read` or `Bash`
may look at the files before it chooses a skill, and the rate is then too low. For `Skill`
and `Read` it also names the other skill or file, which with `--in-project` shows which
skill of the project was taken instead, and it counts the trials in which the model
answered without a tool.

A trial that fails or reaches `--timeout` says nothing about the skill, so it does not
count: the rate is taken over the decided trials. A query without any is *undecided*.
It neither passes nor fails, and the exit code is 1. If the first three trials all fail
the same way (nobody is logged in, the model does not exist), the run stops and prints
the message of `claude`. It also stops when five trials in a row are refused by the API
with the same status 401, 403 or 429 (no valid key, no access, a usage limit), however
many trials were decided before: `claude` has waited and tried again by itself by then,
and further trials would fail the same way. Trials that are still running then are ended.

`min_score` and `strength` in `tests.yml` are about word overlap and are ignored.

### What a run reports

- **Progress.** After each trial, a line `aigent test: 7/30 trials` goes to standard
  error, counted over all skills of the run. What is printed last shows how far a run came
  if something ends it.
- **A run that is stopped.** After Ctrl-C, a signal such as the one a CI job gets at its
  time limit, or when the run gives up (see above), the trials that had finished are not
  lost: if at least one was decided, the report of that skill is printed, marked
  `INCOMPLETE` with the reason and the number of trials that finished. Its rates are those
  of fewer trials than `--runs`, and queries that no trial was decided for are undecided.
  The exit code is 130 after a signal and 1 otherwise, and the skills after it are not
  run. If no trial was decided, there is only the message.
- **Tokens.** `claude` reports the tokens of each reply, and the report sums them: input,
  written to and read from the cache, and output. A trial is ended as soon as it is
  decided, so the output tokens are those reported up to then, a lower bound. A reply
  that an API error broke off counts as far as it was reported, next to the one `claude`
  then asked for again; a request that failed before any reply reports no tokens.
- **Cost.** `claude` gives the cost of a session when it finishes, and most trials are
  ended before that. So the report shows the cost only of the trials that reported one,
  with their number: it is not the cost of the run. On a Claude plan it is what the usage
  would have cost through the API.
- Where `claude` reports no tokens or no cost, the line and the JSON key are left out.
  Nothing is shown as zero that was not reported as zero.
- **The output of `claude`.** With `--keep-streams <dir>`, the events that `claude`
  printed in each trial are kept in `<dir>/<name>-<8-hex>-q<query>-<n>.jsonl`, where
  `<query>` is the number of the query and `<n>` counts its trials. The directory is
  created if missing, and no file in it is replaced. A trial that a tool call decided ends
  there, so its file does too. The files hold the queries, what the model answered, and
  what `claude` says about your machine (paths, the names of your tools, skills and
  plugins): look at them before you share them.

### The skill and its queries are untrusted input

A skill that you downloaded brings its own files, and its own queries in `tests.yml` or
in an eval set. aigent treats all of that as input from anybody: it may decide what the
model is asked, but not what runs on your machine or how much you pay.

- **Files.** `.claude` and `.claude-plugin` directories of the skill are not copied, at
  any level, because Claude Code reads them as settings, or loads the directory as a
  plugin with hooks and MCP servers of its own. Symbolic links are not copied either.
- **Queries.** A query that starts with `/`, also after white space, is refused before
  the first trial: `claude -p` would take it for a command or for a call of a skill with
  arguments, and carry it out in your own setup. The run names the query; the skill is
  left out, as one that cannot be copied is.
- **Number of trials.** A run of more than 1,000 trials is refused before the first, with
  exit code 1, because the files decide that number. If you do want that many, pass
  `--max-trials <n>` with a higher limit. A lower one works too, as a budget.
- **Trials that cannot trigger.** A skill with `disable-model-invocation` set to `true`,
  `yes`, `on` or `1` is refused, as the model can never call it and every trial would be
  paid for nothing.

This limits what the skill can do through aigent. It does not make the skill safe to
install, and the text of the skill and of its queries still goes to the model.

### What runs on your machine

- A copy of the skill is installed in a temporary directory, under the name
  `<name>-<8-hex>`, and `claude -p` runs there. `evals/`, `tests.yml`, the eval set,
  `.git`, `.claude`, `.claude-plugin`, `.gitignore`, symbolic links and files over 1 MiB
  are not copied.
- Your own Claude Code setup applies as in any session: personal skills, plugins,
  hooks, MCP servers and settings. If the skill is also installed as a personal skill,
  that one is hidden during the trials. One from a plugin cannot be hidden; aigent
  warns about it. There is one exception: if you have turned hooks off with
  `disableAllHooks`, they are on during the trials, yours too, because aigent needs
  a hook. aigent warns about that.
- The tools that the model asks for are denied. `claude` is ended as soon as the trial is
  decided, but the denial does not depend on being fast enough: a `PreToolUse` hook for the
  trials denies every tool call, also those that your permission settings allow. The
  model sees the same tools as without it. Your own hooks, plugins and MCP servers may
  still do things that the model did not ask for, as in any session.
- The **managed settings** of an organization can turn such a hook off
  (`allowManagedHooksOnly`, `disableAllHooks`). aigent looks for them on your machine and
  refuses to start if it finds that. It cannot see settings that `claude` gets from a
  server for the first time during the run. So it also watches the output of `claude`,
  and if that shows that a tool has run, the whole run stops with an error. That comes
  after the fact: the tool has run then.
- Sessions are not saved, so they do not show up in `claude --resume`.
- The copy is removed at the end, also after an error, and after Ctrl-C or another signal
  that ends a program, which also ends `claude` at once. It stays if aigent is killed
  (`kill -9`), or if you press Ctrl-C again a second or more after the first time, which
  ends aigent without waiting: then the directory `aigent-probe-<16-hex>` stays in the
  temporary directory. After `kill -9` on Unix, the `claude` processes of that moment also
  go on until they have answered.

### Several skills

Every skill is checked before the first trial. One that cannot be read or copied is
reported and left out; the others are run. Each result is printed as soon as it is there,
in the order of the arguments. If a run stops early, the skills that were not run are
named, and the results of those before stay.

### In a project

In the temporary directory, the skill competes only with the skills you have everywhere.
With `--in-project <dir>` the trials run in a project of yours, next to its skills and
with its `CLAUDE.md`, settings, hooks and MCP servers:

```
$ aigent test my-skill/ --engine claude --in-project ~/dev/my-app
```

- The copy is installed in `<dir>/.claude/skills/<name>-<8-hex>/`, and removed when a
  copy in the temporary directory would be (see above). aigent changes nothing else in
  the project. If `.claude/skills` is missing it is created, and removed at the end, but
  it can stay behind empty if several runs overlap. The project's own hooks and MCP
  servers, and `claude` itself, may write where they always do.
- Git ignores the copy. If you work in the project at the same time, Claude may see it
  there too. If several runs work on the same skill in the same project, their models see
  all the copies, and the rates may be too low; aigent warns about that.
- If the skill is one of the project's own, the original is hidden during the trials.
- `<dir>` must have a `.claude` directory. Your home directory is refused, as its `.claude`
  holds your personal skills, and so is a `.claude` or `.claude/skills` that is a
  symbolic link.
- `claude -p` does not ask whether you trust the project, and runs its hooks, also if the
  project has `disableAllHooks`. Use it only with projects you trust. The skill under
  test need not be one of them: see
  [untrusted input](#the-skill-and-its-queries-are-untrusted-input).
- **If aigent is killed** (`kill -9`, a crash, a power cut), the copy stays. The next run
  with `--in-project` there, on the same machine, removes it before its first trial and
  says so. It removes only directories that hold the marker file `.aigent-probe` with
  their own name and the name of the machine, and whose run is not alive any more. In
  doubt, the directory stays, and you can remove it yourself.

### JSON output

`aigent test --engine claude --format json` has the shape of `run_eval.py`'s output, so
skill-creator's `improve_description.py` can read it:

```json
{
  "skill_name": "my-skill",
  "description": "Extracts text and tables from PDF files. ...",
  "model": "claude-opus-5-5",
  "claude_version": "2.1.332",
  "results": [
    {
      "query": "pull the tables out of this PDF",
      "should_trigger": true,
      "trigger_rate": 0.5,
      "triggers": 1,
      "runs": 2,
      "pass": true,
      "timed_out": 1,
      "failed": 0,
      "other_tools": {"Bash": 1},
      "other_targets": {},
      "no_tool_call": 0,
      "errors": []
    }
  ],
  "undecided": [],
  "summary": {"total": 1, "passed": 1, "failed": 0, "undecided": 0},
  "incomplete": false,
  "trials": {"planned": 3, "finished": 3},
  "usage": {
    "input_tokens": 9,
    "output_tokens": 201,
    "cache_creation_input_tokens": 1105,
    "cache_read_input_tokens": 30670,
    "trials": 3
  }
}
```

- `runs` is the number of decided trials. `timed_out` and `failed` come on top.
- Undecided queries are in `undecided`, with the same keys but no `pass`, and are not
  in `summary.total`: `improve_description.py` takes every query in `results` that did
  not pass for one that failed.
- `other_targets` has, for `Skill` and `Read` in `other_tools`, the other skills and files
  with the number of trials, such as `{"Skill": {"docx": 1}}`. Names longer than 200
  characters are cut. `no_tool_call` is the number of trials in which the model answered
  without a tool.
- `incomplete` is true if the run was stopped; `stopped` then gives the reason, and
  `trials.finished` is lower than `trials.planned`.
- `usage` is there if `claude` reported tokens, and `cost` (`{"usd": 0.0412, "trials": 2}`)
  if it reported a cost; `trials` in each is the number of trials that did. See
  [What a run reports](#what-a-run-reports).
- For several skills, the objects are in one array, as with `probe`. It is closed also
  when the run stops early.

`aigent probe --engine claude --format json` gives one object per skill with `name`,
`description`, `query`, `model`, `claude_version` and the keys above from
`trigger_rate` to `errors`, without `pass`, and `incomplete`, `stopped`, `trials`, `usage`
and `cost` as above. For several skills the objects are in an array.

### Differences from `run_eval.py`

| | `aigent` | `run_eval.py` |
|---|---|---|
| Installed | The whole skill | A command file with the description |
| Where | A temporary directory, or a project with `--in-project` | The project you run it in |
| At the same time | One copy for all trials | One for each running trial, all visible to each other |
| Timeout or failure | Not counted | Counted as not triggered |
| Time limit | 60 seconds | 30 seconds |

With `--num-workers` above 1, `run_eval.py` counts a call to the file of another
trial as not triggered, so use `--num-workers 1` to compare the two.

## Watch mode

The `--watch` flag on `validate` monitors skill directories for filesystem
changes and re-validates automatically on each edit — a live feedback loop
while developing skills.

```
$ aigent validate --watch --recursive skills/
skills/other-skill:
  name contains uppercase characters [E003]
    suggestion: Use lowercase: 'other-skill'

2 skills: 1 ok, 1 errors, 0 warnings only
Watching for changes... (press Ctrl+C to stop)
```

- **Each pass is a plain `validate`.** It takes the same options (`--recursive`,
  `--structure`, `--evals`, `--target`, `--apply-fixes`) and prints the same report,
  cross-skill conflicts and warnings included. In a terminal the screen is cleared
  before each new report; when the output goes to a file or a pipe, the reports
  follow each other, each one ended by the `Watching for changes...` line.
- **What is watched** is each path you gave, with everything below it (for a path to
  a `SKILL.md` file, its folder). Nothing beside it is watched. With `--recursive`,
  the skills are looked up again on every pass, so a skill added later is noticed,
  also when there was none at the start.
- **A pass waits for the changes to stop.** A save is often several writes: the pass
  starts when nothing has changed for 300 ms (at the latest 2 seconds after the first
  change), so it shows the last state and not a half-written file. A change made while
  a pass runs causes another pass. Reading a file causes none.
- **A path that cannot be watched** (one that does not exist, for example) ends the
  command with exit code 1 before anything is validated.
- **A watched path that is deleted later** does not end the command. The next pass
  reports it as `validate` does for a path that is not there; the path is looked for
  about once a second, and when it is back it is watched again and a pass shows what
  is in it. The same holds when a folder is replaced by a new one of the same name.
- **`--format json` is rejected** with `--watch` (exit code 2): a report after each
  change is not one JSON document. Run `validate --format json` without `--watch`
  for output a program reads.
- **`--apply-fixes`** fixes on every pass. A fix changes a watched file, so it is
  followed by one more pass.

Watch mode runs until it is interrupted (Ctrl+C).

Watch mode is behind a **Cargo feature gate** because it pulls in
platform-specific filesystem notification libraries (`notify`, `fsevent-sys`
on macOS, `inotify` on Linux). Without the feature, the binary is smaller
and has fewer dependencies.

**Building with watch mode:**

```bash
# Build with watch support
cargo build --release --features watch

# Run with watch support (--features must be passed every time)
cargo run --release --features watch -- validate --watch skills/

# Or install with watch support
cargo install aigent --features watch
```

> **Note**
> Cargo feature flags are per-invocation — they are not remembered
> between builds. You must pass `--features watch` on every `cargo build` or
> `cargo run` invocation. Building debug with `--features watch` does not
> enable it for release builds, and vice versa.

Without the `watch` feature, using `--watch` prints a helpful error:

```
$ aigent validate --watch my-skill/
Watch mode requires the 'watch' feature. Rebuild with: cargo build --features watch
```

## Global flags

<table>
<tr><th width="280">Flag</th><th>Description</th></tr>
<tr><td><code>--about</code></td><td>Show project information</td></tr>
<tr><td><code>--version</code></td><td>Print version</td></tr>
<tr><td><code>--help</code></td><td>Print help</td></tr>
</table>
