# Security policy

## Supported versions

Security fixes go into the latest release. Older versions are not patched: update to the
latest one.

## Reporting a vulnerability

Please do not report a vulnerability in a public issue, pull request or discussion.

Report it privately through GitHub:
[Report a vulnerability](https://github.com/wkusnierczyk/aigent/security/advisories/new)
(the repository's **Security** tab, then **Report a vulnerability**). Only the maintainer sees
the report.

Private vulnerability reporting is being enabled for this repository. If the link above does
not offer a form yet, open a public issue that asks for a private contact and says nothing
about the problem itself.

A useful report says:

- the version (`aigent --version`), the operating system, and how aigent was installed;
- what happens, and what an attacker gains;
- the steps or the input that show it, as small as possible.

You can expect an answer within a week. Once a fix is released, the advisory is published
and credits you, unless you prefer otherwise.

## Scope

In scope:

- the `aigent` CLI and library, in particular how they handle skills, plugins and eval
  files that come from someone else (reading, validating, formatting, building, testing);
- the Claude Code plugin in this repository (skills and hooks);
- `install.sh`, the release workflow and the published binaries.

Out of scope: vulnerabilities in the model providers, in Claude Code itself, or in a
dependency with no effect on aigent (report those upstream).

## Dependencies

`Cargo.lock` is checked weekly against the [RustSec advisory database](https://rustsec.org/)
(`.github/workflows/audit.yml`), and Dependabot proposes updates of the crates and of the
GitHub Actions, which are pinned to commit hashes.
