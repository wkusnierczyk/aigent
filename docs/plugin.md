# Claude Code plugin

> Back to [README](../README.md)

- [Skills](#skills)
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
tells Claude to ask you first, with the number of calls, before either option. For the
same reason `aigent-builder` approves only `aigent new` (also with `--no-llm`), `init` and `validate`, not every
`aigent` command. See
[Permissions](https://code.claude.com/docs/en/permissions.md#wildcard-patterns).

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
