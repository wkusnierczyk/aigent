---
name: aigent-builder
description: >-
  Generates AI agent skill definitions (SKILL.md files) from natural language
  descriptions. Creates complete skill directories with valid frontmatter and
  markdown body following the Anthropic agent skill specification. Use when
  creating new skills, generating SKILL.md files, or scaffolding skill
  directories.
context: fork
allowed-tools: Bash(aigent --no-llm new *), Bash(aigent init *), Bash(aigent validate *), Bash(command -v *), Read, Glob
argument-hint: "[skill-description]"
---

# Skill Builder

## Setup

Check if `aigent` is available:

```bash
command -v aigent
```

## With aigent CLI

If `aigent` is on `$PATH`, use the CLI for authoritative skill generation:

1. Build the skill, in deterministic mode (no model call, no API key needed):
   ```bash
   aigent --no-llm new "<purpose>" --dir .claude/skills/<name>/
   ```
   `--no-llm` is a global option: it goes before the subcommand, and is not
   accepted after `new`.

2. Validate the result:
   ```bash
   aigent validate .claude/skills/<name>/
   ```

3. If validation reports errors, fix the SKILL.md and re-validate.

Use `--name <name>` to override the derived skill name.

Without `--no-llm`, `aigent new` asks a model provider to write the skill when an
API key is set in the environment, which costs money. Run it that way only if the
user asks for it, and tell them first that it calls a paid provider. That command
is not pre-approved, so it shows a permission prompt. So does writing or editing a
file directly.

The CLI defaults to outputting in `./<name>/` in the current directory. The
`--dir` flag above overrides this to place skills in `.claude/skills/`, which
is the standard Claude Code skill location.

## Without aigent CLI

If `aigent` is not available, generate the SKILL.md directly.

### Name rules

- Lowercase letters, numbers, and hyphens only
- Maximum 64 characters
- Prefer gerund form: "processing-pdfs", "analyzing-data"
- No reserved words: "anthropic", "claude"
- No XML tags
- Must match directory name

### Description rules

- Non-empty, maximum 1024 characters
- Third person: "Processes PDFs..." not "I process PDFs..."
- Include what the skill does AND when to use it
- No XML tags

### Body guidelines

- Keep under 500 lines
- Be concise — only add context Claude doesn't already have
- Use ## headings for sections
- Link to additional files for large content

### Output

Write the SKILL.md to `.claude/skills/<name>/SKILL.md` with:

```
---
name: <kebab-case-name>
description: <what-it-does-and-when-to-use-it>
---

# <Title>

## Quick start

[Concise instructions]

## Usage

[Detailed usage]
```
