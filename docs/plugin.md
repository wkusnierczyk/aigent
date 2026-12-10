# Claude Code plugin

> Back to [README](../README.md)

- [Skills](#skills)
- [Hook](#hook)
- [Plugin installation](#plugin-installation)

This repository is a
[Claude Code plugin](https://docs.anthropic.com/en/docs/agents-and-tools/claude-code/extensions#custom-slash-commands).
It provides four skills that Claude can use to build, validate, score, and test
SKILL.md files interactively.

## Skills

| Skill | Description |
|-------|-------------|
| `aigent-builder` | Generates `SKILL.md` definitions from natural language. Triggered by "create a skill", "build a skill", etc. |
| `aigent-validator` | Validates `SKILL.md` files against the Anthropic specification. Triggered by "validate a skill", "check a skill", etc. |
| `aigent-scorer` | Scores `SKILL.md` files against best-practices checklist. Triggered by "score a skill", "rate a skill", etc. |
| `aigent-tester` | Runs `aigent test`: `tests.yml` fixtures, skill-creator trigger eval sets (`--eval-set`, `--import`, `--export`), `--generate`. Triggered by "test a skill", "run tests.yml", "import an eval set", etc. It asks you before any run that costs money or plan usage (`--engine claude`, `--generate --llm`), and has no `allowed-tools` rule for `aigent test`, so every run shows a permission prompt (see below) |

All skills operate in **hybrid mode**: they use the `aigent` CLI when it is
installed, and fall back to Claude-based generation/validation when it is not.
This means the plugin works out of the box — no installation required — but
produces higher-quality results with `aigent` available.

### Why `aigent-tester` has no `allowed-tools` for `aigent test`

A skill's `allowed-tools` pre-approves tool calls. A Bash rule matches the command text
with `*` standing for any text, spaces included, so `Bash(aigent test *)` would also
approve `aigent test --engine claude` and `aigent test --generate --llm`, which cost
money or plan usage, and no pattern with a `*` can exclude them. The skill therefore
approves nothing for `aigent test`: every run shows a permission prompt, and the skill
tells Claude to ask you first, with the number of calls, before either option. See
[Permissions](https://code.claude.com/docs/en/permissions.md#wildcard-patterns).

### What `aigent-builder` pre-approves

For the same reason `aigent-builder` approves only `aigent --no-llm new`, `aigent init`
and `aigent validate`, not every `aigent` command:

- `aigent new` without `--no-llm` asks a model provider to write the skill when an API
  key is set, which costs money. The skill uses `--no-llm` by default; a run without it
  shows a permission prompt, and the skill tells Claude to say first that it calls a
  paid provider.
- `Write` is not pre-approved either: the skill may create or change a file directly
  (when `aigent` is not installed, or to fix a validation error), and each such change
  shows a permission prompt, as it does outside the skill.

## Hook

The plugin's `PostToolUse` hook runs after Claude writes or edits a file. It needs `jq`
and `aigent` on `PATH`, and does nothing without them.

| Edited file | Command |
|-------------|---------|
| `SKILL.md` | `aigent validate <skill>` |
| A file under a skill's `evals/` folder | `aigent validate --evals <skill>` |

- Validation errors (exit status 1) are shown to Claude, which can fix them.
- Any other failure of `aigent`, such as an installed version too old for `--evals`,
  is not a finding. The hook then tells you in one line that the file was not checked,
  with the status and the first line of the output, and lets Claude continue.

## Plugin installation

To use the plugin in Claude Code, add it to your project's
`.claude/settings.json`:

```json
{
  "permissions": {
    "allow": []
  },
  "plugins": [
    "wkusnierczyk/aigent"
  ]
}
```
