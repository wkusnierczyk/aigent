# Recorded `claude -p` streams

Output of `claude -p <query> --output-format stream-json --verbose --include-partial-messages`, used
by the tests of `src/probe/claude.rs`. Recorded with **Claude Code 2.1.332** on macOS, on 2026-12-10.

No model produced them. The real CLI ran against a stub of the Messages API on localhost, which
streams a fixed list of replies for each file; `scripts/record-streams.py` holds the stub and the
replies. The shapes and the order of the events are therefore the CLI's own. The texts and tool calls
are made up and say nothing about what a model would do.

The CLI got an empty environment, a throwaway home and config directory and a dummy API key, and
`sandbox-exec` denied it every connection except to localhost. The script prints the requests the stub
received for each file.

## Files

The trial skill is `trip-planner-1a2b3c4d`. After the replies listed, the stub answers `Done.`.

| File | Replies of the stub |
| --- | --- |
| `skill` | `Skill` call for the trial skill |
| `skill-split-input` | The same, with the input split over several `input_json_delta` events |
| `read-skill-md` | `Read` of the trial skill's `SKILL.md` |
| `thinking-then-skill` | Thinking, then the `Skill` call |
| `text-then-skill` | Text, then the `Skill` call |
| `empty-then-skill` | An empty reply; the CLI asks again and gets the `Skill` call |
| `max-tokens-then-skill` | Text cut by the token limit; the CLI resumes and gets the `Skill` call |
| `other-tool-first` | `Bash` call, then in the next reply the `Skill` call |
| `other-skill` | `Skill` call for another skill, with the trial skill's name in `args` |
| `read-other-file` | `Read` of another file, then in the next reply the `Skill` call |
| `parallel-tools` | `Read` of another file and the `Skill` call in one reply |
| `unreadable-input` | `Skill` call whose input is not valid JSON |
| `text-only` | Text |
| `refusal` | Every reply has the stop reason `refusal` |
| `api-error` | Every request fails with HTTP 401 |
| `api-error-retried` | HTTP 529, then the `Skill` call |
| `api-error-mid-text` | An error event in the middle of a text, then only HTTP 529 |
| `api-error-mid-text-retried` | An error event in the middle of a text, then the `Skill` call, not streamed |
| `api-error-mid-tool-retried` | An error event before the `Skill` call ends, then a text, not streamed |
| `api-error-mid-other-tool-retried` | An error event before a `Bash` call ends, then the `Skill` call, not streamed |
| `local-command` | None: the query is `/compact`, which the CLI handles itself |

## Scrubbing

The script replaces the temporary directory with `/work`, the stub's port with 8182 and every UUID
with zeros; drops timestamps and durations; and keeps only a few fields of the `init` event (not the
tools, commands, skills, agents and plugins) and of the `result` event. The cost and the usage of
the `result` event are among what is dropped, and the tokens of the replies are those of the stub
(one in, one out).

## Recording again

Do this when `claude --version` is newer than `NEWEST_TESTED` in `src/probe/claude.rs` (macOS only):

```bash
scripts/record-streams.py            # all files; or name the ones to record
git diff tests/fixtures/streams      # what changed in the CLI's output
```

Then set `NEWEST_TESTED` and the version above, and run `cargo test probe`. Tool results arrive in
parallel with the stream, so a `user` event may move by a line or two between recordings.
