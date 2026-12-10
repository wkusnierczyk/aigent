//! Reads the event stream of one `claude -p` trial and decides whether the skill triggered.
//!
//! The stream is the output of `claude -p <query> --output-format stream-json --verbose
//! --include-partial-messages`: one JSON object per line. Its shapes are not a stable contract, so
//! everything that knows them is in this module, and the tests run over streams recorded from the
//! CLI in `tests/fixtures/streams/`.
//!
//! # Decision rule
//!
//! The first complete tool call of the main agent decides:
//!
//! - `Skill` naming the trial skill, or `Read` of a file in the trial skill's folder: triggered.
//! - Any other tool, another skill or another file: not triggered, even if the trial skill is
//!   called later or in the same reply.
//! - Text and thinking before the tool call decide nothing. The model often says what it is about
//!   to do and then calls the skill.
//! - A reply that ends by itself (`end_turn`) with text and no tool call: not triggered.
//!
//! A call is complete when the CLI prints the `assistant` message that holds it, or its
//! `content_block_stop`. Both come before the tool runs, but only just, so the runner does not rely
//! on killing the process in time: it also makes the CLI deny every call (`install.rs`). A call that an API error breaks off decides nothing, whatever the tool: the CLI
//! drops it and repeats the request, and the new reply may call another tool.
//!
//! A reply that ends in any other way decides nothing, because the CLI goes on after it: it
//! resumes a reply cut by the token limit, asks again after an empty or refused one, and repeats
//! the request after an API error. A reply broken off by an API error looks like a finished one
//! (`message_stop` follows the text) except that no stop reason was sent.
//!
//! Skill-creator's `run_eval.py` uses the same first-tool rule, but it decides on another tool as
//! soon as its name arrives, takes every `message_stop` and every stream that ends as "not
//! triggered", and looks for the skill's name anywhere in the tool input.

use std::fmt;

use serde_json::Value;

/// Newest `claude --version` the parser was tested with: the one that recorded the fixtures.
pub(crate) const NEWEST_TESTED: ClaudeVersion = ClaudeVersion(2, 1, 332);

/// How one trial ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrialOutcome {
    /// The model called the trial skill.
    Triggered,
    /// The model answered the query without calling the trial skill first.
    NotTriggered(NoTrigger),
    /// The time limit passed before the outcome was decided. Set by the runner, never by the parser.
    TimedOut,
    /// The trial says nothing about the skill.
    Failed(Failure),
}

impl TrialOutcome {
    /// Whether the skill triggered, or `None` when the trial must not count either way.
    #[must_use]
    pub(crate) fn triggered(&self) -> Option<bool> {
        match self {
            Self::Triggered => Some(true),
            Self::NotTriggered(_) => Some(false),
            Self::TimedOut | Self::Failed(_) => None,
        }
    }
}

/// Why a trial counts as not triggered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoTrigger {
    /// The first tool call was not for the trial skill.
    OtherToolFirst {
        /// The tool's name, which is `Skill` or `Read` when the call was for another skill or file.
        tool: String,
        /// The other skill or file, as the model named it, cut to [`MAX_TARGET`] characters.
        target: Option<String>,
    },
    /// The model answered without calling a tool.
    NoToolCall,
}

/// Most characters that are kept of the skill or file another call was for.
pub(crate) const MAX_TARGET: usize = 200;

/// Tokens that the CLI reported for the replies of one trial.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tokens {
    pub(crate) input: u64,
    pub(crate) output: u64,
    pub(crate) cache_creation: u64,
    pub(crate) cache_read: u64,
}

impl Tokens {
    /// Takes the counts that a `usage` object has. Counts of one reply only grow while it is
    /// streamed, so the larger one stands. Returns whether there was any.
    fn read(&mut self, usage: &Value) -> bool {
        let mut any = false;
        for (count, key) in [
            (&mut self.input, "input_tokens"),
            (&mut self.output, "output_tokens"),
            (&mut self.cache_creation, "cache_creation_input_tokens"),
            (&mut self.cache_read, "cache_read_input_tokens"),
        ] {
            if let Some(reported) = usage[key].as_u64() {
                *count = (*count).max(reported);
                any = true;
            }
        }
        any
    }
}

/// Why a trial has no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The CLI gave up and reported an error, such as an API error after its retries.
    Reported {
        /// The CLI's message.
        message: String,
        /// HTTP status of the API's response, if there was one.
        status: Option<u64>,
    },
    /// The process printed nothing.
    EmptyStream,
    /// The stream ended before the outcome was decided, so the process died or was killed.
    EndedEarly,
    /// The CLI finished without asking the model, as it does for a query that is a slash command.
    NoReply,
    /// The only `Skill` or `Read` call had an input that does not say what it was for.
    UnreadableCall,
    /// The CLI did not load the trial skill, so the model could not have called it.
    SkillNotLoaded,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Reported { message, .. } => message,
            Self::EmptyStream => "claude printed nothing",
            Self::EndedEarly => "claude ended before the model had answered",
            Self::NoReply => {
                "claude handled the query itself, as it does with a slash command, and did not \
                 ask the model"
            }
            Self::UnreadableCall => "the model called a skill or file, but not in a readable way",
            Self::SkillNotLoaded => "claude did not load the skill",
        })
    }
}

/// Decides the outcome of a trial from its stream, a line at a time.
///
/// Feed it with [`push_line`](Self::push_line) until that returns an outcome, then kill the
/// process. If the stream ends first, [`finish`](Self::finish) gives the outcome.
#[derive(Debug)]
pub(crate) struct StreamParser {
    skill: String,
    outcome: Option<TrialOutcome>,
    tool_ran: bool,
    session: Session,
    reply: Reply,
    /// The tokens of each reply that reported any, with the ID of the reply.
    replies: Vec<(String, Tokens)>,
    /// What the CLI gave as the cost of the whole trial, which it does when it finishes.
    cost: Option<f64>,
    /// The model has answered at least once.
    replied: bool,
    unreadable_call: bool,
    lines: usize,
    malformed_lines: usize,
    unknown_events: usize,
}

/// What the CLI says about its session before it asks the model.
#[derive(Debug, Default)]
pub(crate) struct Session {
    /// The full model ID, also when the model was given as an alias or not at all.
    pub(crate) model: Option<String>,
    /// Names of the skills that are loaded, whether or not the model is told about them.
    pub(crate) skills: Option<Vec<String>>,
}

/// What has been seen of the reply being streamed.
#[derive(Debug, Default)]
struct Reply {
    /// The tool call being streamed, with its input so far.
    call: Option<(String, String)>,
    /// The ID of the reply, for its tokens.
    id: String,
    has_text: bool,
    stop_reason: Option<String>,
}

impl StreamParser {
    /// Creates a parser for a trial of the skill installed under the unique name `skill`. No other
    /// part of the installation path may be equal to that name, or every `Read` there would match.
    #[must_use]
    pub(crate) fn new(skill: &str) -> Self {
        Self {
            skill: skill.to_string(),
            outcome: None,
            tool_ran: false,
            session: Session::default(),
            reply: Reply::default(),
            replies: Vec::new(),
            cost: None,
            replied: false,
            unreadable_call: false,
            lines: 0,
            malformed_lines: 0,
            unknown_events: 0,
        }
    }

    /// Reads the next line and returns the outcome if it is decided. Later lines do not change it,
    /// but [`tool_ran`](Self::tool_ran) looks at them too.
    pub(crate) fn push_line(&mut self, line: impl AsRef<[u8]>) -> Option<&TrialOutcome> {
        let line = line.as_ref().trim_ascii();
        if line.is_empty() {
            return self.outcome.as_ref();
        }
        let event = serde_json::from_slice::<Value>(line)
            .ok()
            .filter(|event| event["type"].is_string());
        self.tool_ran |= event.as_ref().is_some_and(has_tool_run);
        // The CLI may still finish after the decision, and only then says what the trial cost.
        if let Some(cost) = event.as_ref().and_then(reported_cost) {
            self.cost = Some(cost);
        }
        if self.outcome.is_none() {
            self.lines += 1;
            self.outcome = match event {
                Some(event) => self.event(&event),
                None => {
                    self.malformed_lines += 1;
                    None
                }
            };
        }
        self.outcome.as_ref()
    }

    /// The outcome so far.
    #[cfg(test)]
    fn finish_ref(&self) -> Option<&TrialOutcome> {
        self.outcome.as_ref()
    }

    /// Whether a line so far shows that a tool has run. The runner makes the CLI deny every call, so
    /// this must never be true.
    #[must_use]
    pub(crate) fn tool_ran(&self) -> bool {
        self.tool_ran
    }

    /// The outcome at the end of the stream.
    #[must_use]
    pub(crate) fn finish(self) -> TrialOutcome {
        let failure = if self.lines == 0 {
            Failure::EmptyStream
        } else {
            Failure::EndedEarly
        };
        self.outcome.unwrap_or(TrialOutcome::Failed(failure))
    }

    /// The tokens of the replies up to the decision, or `None` if the CLI reported none. A trial is
    /// ended at its decision, so a reply that was still being written counts as far as it had come.
    #[must_use]
    pub(crate) fn tokens(&self) -> Option<Tokens> {
        let sum = |mut sum: Tokens, (_, reply): &(String, Tokens)| {
            sum.input += reply.input;
            sum.output += reply.output;
            sum.cache_creation += reply.cache_creation;
            sum.cache_read += reply.cache_read;
            sum
        };
        (!self.replies.is_empty()).then(|| self.replies.iter().fold(Tokens::default(), sum))
    }

    /// What the CLI gave as the cost of the trial in US dollars, if it got to finish.
    #[must_use]
    pub(crate) fn cost(&self) -> Option<f64> {
        self.cost
    }

    /// Adds the counts of a `usage` object to those of the reply with this ID.
    fn count_tokens(&mut self, id: &str, usage: &Value) {
        let at = self.replies.iter().position(|(of, _)| of == id);
        let mut tokens = at.map_or_else(Tokens::default, |at| self.replies[at].1);
        if tokens.read(usage) {
            match at {
                Some(at) => self.replies[at].1 = tokens,
                None => self.replies.push((id.to_string(), tokens)),
            }
        }
    }

    /// Takes what the CLI has said about its session so far.
    #[must_use]
    pub(crate) fn take_session(&mut self) -> Session {
        std::mem::take(&mut self.session)
    }

    /// Number of lines so far that are not JSON objects with a `type`. They are skipped.
    #[must_use]
    pub(crate) fn malformed_lines(&self) -> usize {
        self.malformed_lines
    }

    /// Number of events so far of a type this module does not know. They are skipped.
    #[must_use]
    pub(crate) fn unknown_events(&self) -> usize {
        self.unknown_events
    }

    fn event(&mut self, event: &Value) -> Option<TrialOutcome> {
        // Set on the events of a subagent, which is the work of an earlier tool call.
        if event["parent_tool_use_id"].is_string() {
            return None;
        }
        match event["type"].as_str()? {
            "stream_event" => self.stream_event(&event["event"]),
            "assistant" => self.message(event),
            "result" => Some(self.result(event)),
            "system" if event["subtype"] == "init" => self.init(event),
            "system" | "user" | "rate_limit_event" | "tool_progress" | "tool_use_summary"
            | "auth_status" | "prompt_suggestion" => None,
            _ => {
                self.unknown_events += 1;
                None
            }
        }
    }

    /// The CLI has started and is about to ask the model.
    fn init(&mut self, event: &Value) -> Option<TrialOutcome> {
        self.session.model = event["model"].as_str().map(str::to_string);
        self.session.skills = event["skills"].as_array().map(|skills| {
            let names = skills.iter().filter_map(Value::as_str);
            names.map(str::to_string).collect()
        });
        // The recordings leave the list out, and other versions may not have it.
        let missing = matches!(&self.session.skills, Some(s) if !s.contains(&self.skill));
        missing.then_some(TrialOutcome::Failed(Failure::SkillNotLoaded))
    }

    /// An event of the Messages API, passed on as it arrives.
    fn stream_event(&mut self, event: &Value) -> Option<TrialOutcome> {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.reply = Reply::default();
                let message = &event["message"];
                self.reply.id = message["id"].as_str().unwrap_or_default().to_string();
                let id = self.reply.id.clone();
                self.count_tokens(&id, &message["usage"]);
            }
            "content_block_start" => {
                let block = &event["content_block"];
                if block["type"] == "tool_use" {
                    // Even another tool's name is not enough: the reply may break off before the
                    // block ends, and the CLI then drops the call and repeats the request.
                    self.reply.call = Some((block["name"].as_str()?.to_string(), String::new()));
                }
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                if let Some(text) = delta["text"].as_str() {
                    self.reply.has_text |= !text.trim().is_empty();
                }
                if let (Some((_, input)), Some(part)) =
                    (&mut self.reply.call, delta["partial_json"].as_str())
                {
                    input.push_str(part);
                }
            }
            "content_block_stop" => {
                let (tool, input) = self.reply.call.take()?;
                let input = serde_json::from_str(&input).unwrap_or_default();
                return self.call(&tool, &input);
            }
            "message_delta" => {
                let id = self.reply.id.clone();
                self.count_tokens(&id, &event["usage"]);
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.reply.stop_reason = Some(reason.to_string());
                    self.replied = true;
                }
            }
            "message_stop" => {
                let reply = std::mem::take(&mut self.reply);
                let ended = matches!(
                    reply.stop_reason.as_deref(),
                    Some("end_turn" | "stop_sequence")
                );
                if ended && reply.has_text {
                    return Some(self.no_call());
                }
            }
            "ping" | "error" => {}
            _ => self.unknown_events += 1,
        }
        None
    }

    /// A content block in full. The CLI prints it just before the block's `content_block_stop`, and
    /// it is all there is when the CLI repeats a broken-off request without streaming.
    fn message(&mut self, event: &Value) -> Option<TrialOutcome> {
        let message = &event["message"];
        // Written by the CLI itself: an error message or the output of a slash command.
        if message["model"] == "<synthetic>" {
            return None;
        }
        self.replied = true;
        let id = message["id"].as_str().unwrap_or_default();
        self.count_tokens(id, &message["usage"]);
        let call = message["content"]
            .as_array()?
            .iter()
            .find(|block| block["type"] == "tool_use")?;
        self.call(call["name"].as_str()?, &call["input"])
    }

    /// The last event: the CLI has finished.
    fn result(&self, event: &Value) -> TrialOutcome {
        let failed = event["is_error"]
            .as_bool()
            .unwrap_or_else(|| event["subtype"] != "success");
        if failed {
            let message = [&event["result"], &event["errors"][0], &event["subtype"]]
                .iter()
                .find_map(|text| text.as_str().filter(|text| !text.is_empty()))
                .unwrap_or("unknown error");
            TrialOutcome::Failed(Failure::Reported {
                message: message.to_string(),
                status: event["api_error_status"].as_u64(),
            })
        } else if self.replied {
            self.no_call()
        } else {
            TrialOutcome::Failed(Failure::NoReply)
        }
    }

    /// Judges a tool call. An unreadable one decides nothing: the CLI tells the model, which may
    /// repeat the call.
    fn call(&mut self, tool: &str, input: &Value) -> Option<TrialOutcome> {
        let Some(field) = target_field(tool) else {
            return Some(other_tool(tool, None));
        };
        let Some(target) = input[field].as_str() else {
            self.unreadable_call = true;
            return None;
        };
        let triggered = if tool == "Skill" {
            // A skill of a plugin or a subdirectory is called as `<scope>:<name>`.
            target.trim().rsplit([':', '/']).next() == Some(&self.skill)
        } else {
            target.split(['/', '\\']).any(|part| part == self.skill)
        };
        Some(if triggered {
            TrialOutcome::Triggered
        } else {
            other_tool(tool, Some(target))
        })
    }

    /// The outcome when the model has finished and no call decided the trial.
    fn no_call(&self) -> TrialOutcome {
        if self.unreadable_call {
            TrialOutcome::Failed(Failure::UnreadableCall)
        } else {
            TrialOutcome::NotTriggered(NoTrigger::NoToolCall)
        }
    }
}

/// Whether an event has the result of a tool call that was neither denied nor refused as invalid.
/// In doubt, such as for an error of unknown origin, the tool counts as run.
fn has_tool_run(event: &Value) -> bool {
    let Some(content) = event["message"]["content"].as_array() else {
        return false;
    };
    event["type"] == "user"
        && content
            .iter()
            .filter(|block| block["type"] == "tool_result")
            .any(|result| {
                // The text of a result is a string or a list of blocks.
                let text = match &result["content"] {
                    Value::Array(blocks) => blocks[..]
                        .iter()
                        .find_map(|block| block["text"].as_str())
                        .unwrap_or_default(),
                    content => content.as_str().unwrap_or_default(),
                };
                // `PreToolUse:Bash hook error: [exit 2]: ...`, as the hooks documentation has it
                let denied = text.trim_start().starts_with("PreToolUse:");
                let invalid = text.trim_start().starts_with("<tool_use_error>");
                let refused = event["tool_result_meta"].as_array().is_some_and(|meta| {
                    meta.iter().any(|meta| {
                        let decision = &meta["permission_decision"]["decision"];
                        meta["id"] == result["tool_use_id"]
                            && decision.is_string()
                            && decision != "accept"
                    })
                });
                !(result["is_error"] == true && (denied || invalid || refused))
            })
}

/// The input field that names what the tool acts on, for the two tools that can load a skill.
fn target_field(tool: &str) -> Option<&'static str> {
    match tool {
        "Skill" => Some("skill"),
        "Read" => Some("file_path"),
        _ => None,
    }
}

fn other_tool(tool: &str, target: Option<&str>) -> TrialOutcome {
    let target = target.map(|target| {
        let mut kept: String = target.chars().take(MAX_TARGET).collect();
        if kept.len() < target.len() {
            kept.push('…');
        }
        kept
    });
    TrialOutcome::NotTriggered(NoTrigger::OtherToolFirst {
        tool: tool.to_string(),
        target,
    })
}

/// The cost in US dollars that the last event of the main agent gives for the whole trial.
fn reported_cost(event: &Value) -> Option<f64> {
    let last = event["type"] == "result" && !event["parent_tool_use_id"].is_string();
    let cost = event["total_cost_usd"].as_f64();
    cost.filter(|cost| last && cost.is_finite() && *cost >= 0.0)
}

/// Version of the Claude Code CLI: major, minor, patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ClaudeVersion(pub(crate) u64, pub(crate) u64, pub(crate) u64);

impl ClaudeVersion {
    /// Reads the output of `claude --version`, such as `2.1.332 (Claude Code)`. A suffix like
    /// `-beta.1` is ignored.
    #[must_use]
    pub(crate) fn parse(output: &str) -> Option<Self> {
        output.split_whitespace().find_map(|word| {
            let mut parts = word.splitn(3, '.');
            let major = parts.next()?.parse().ok()?;
            let minor = parts.next()?.parse().ok()?;
            let patch = parts.next()?.split(|c: char| !c.is_ascii_digit()).next()?;
            Some(Self(major, minor, patch.parse().ok()?))
        })
    }
}

impl fmt::Display for ClaudeVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Returns the warning to show when the installed CLI, given the output of `claude --version`, is
/// newer than [`NEWEST_TESTED`] or its version cannot be read.
#[must_use]
pub(crate) fn version_warning(output: &str) -> Option<String> {
    match ClaudeVersion::parse(output) {
        Some(version) if version <= NEWEST_TESTED => None,
        Some(version) => Some(format!(
            "claude {version} is newer than {NEWEST_TESTED}, the newest version tested; \
             its output may be misread"
        )),
        None => Some(format!(
            "cannot read the version of claude from '{}'; the newest version tested is {NEWEST_TESTED}",
            output.trim()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SKILL: &str = "trip-planner-1a2b3c4d";

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/streams")
    }

    fn lines(name: &str) -> Vec<String> {
        let path = fixtures().join(format!("{name}.jsonl"));
        let content = std::fs::read_to_string(&path).unwrap();
        content.lines().map(str::to_string).collect()
    }

    /// Runs the parser as the runner does: until it has decided or the stream ends.
    fn run<L: AsRef<[u8]>>(lines: &[L]) -> TrialOutcome {
        let mut parser = StreamParser::new(SKILL);
        for line in lines {
            if let Some(outcome) = parser.push_line(line) {
                return outcome.clone();
            }
        }
        parser.finish()
    }

    /// Number of lines read before the outcome was decided.
    fn lines_needed(lines: &[String]) -> usize {
        let mut parser = StreamParser::new(SKILL);
        1 + lines
            .iter()
            .position(|line| parser.push_line(line).is_some())
            .unwrap()
    }

    fn other(tool: &str) -> TrialOutcome {
        other_tool(tool, None)
    }

    fn other_for(tool: &str, target: &str) -> TrialOutcome {
        other_tool(tool, Some(target))
    }

    fn no_tool_call() -> TrialOutcome {
        TrialOutcome::NotTriggered(NoTrigger::NoToolCall)
    }

    /// Every recorded stream with its outcome. Those with an error the CLI reported are separate.
    fn expected() -> Vec<(&'static str, TrialOutcome)> {
        use TrialOutcome::{Failed, Triggered};
        vec![
            ("skill", Triggered),
            ("skill-split-input", Triggered),
            ("read-skill-md", Triggered),
            ("thinking-then-skill", Triggered),
            ("text-then-skill", Triggered),
            ("empty-then-skill", Triggered),
            ("max-tokens-then-skill", Triggered),
            ("api-error-retried", Triggered),
            ("api-error-mid-text-retried", Triggered),
            ("api-error-mid-other-tool-retried", Triggered),
            ("other-tool-first", other("Bash")),
            ("other-skill", other_for("Skill", "no-such-skill")),
            (
                "read-other-file",
                other_for("Read", "/work/project/notes.md"),
            ),
            (
                "parallel-tools",
                other_for("Read", "/work/project/notes.md"),
            ),
            ("text-only", no_tool_call()),
            ("api-error-mid-tool-retried", no_tool_call()),
            ("unreadable-input", Failed(Failure::UnreadableCall)),
            ("local-command", Failed(Failure::NoReply)),
        ]
    }

    const REPORTED: [(&str, Option<u64>, &str); 3] = [
        ("api-error", Some(401), "Invalid API key"),
        ("api-error-mid-text", Some(529), "API Error: 529 Overloaded"),
        ("refusal", None, "API Error: Sonnet 5.5's safeguards"),
    ];

    #[test]
    fn recorded_streams_give_the_expected_outcome() {
        for (name, outcome) in expected() {
            assert_eq!(run(&lines(name)), outcome, "{name}");
        }
    }

    #[test]
    fn reported_errors_are_failures() {
        for (name, expected_status, start) in REPORTED {
            let outcome = run(&lines(name));
            assert_eq!(outcome.triggered(), None, "{name}");
            let TrialOutcome::Failed(Failure::Reported { message, status }) = outcome else {
                panic!("{name}: {outcome:?}");
            };
            assert_eq!(status, expected_status, "{name}");
            assert!(message.starts_with(start), "{name}: {message}");
        }
    }

    #[test]
    fn every_recorded_stream_is_tested_and_fully_known() {
        let mut names: Vec<String> = std::fs::read_dir(fixtures())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .map(|path| path.file_stem().unwrap().to_str().unwrap().to_string())
            .collect();
        names.sort();
        let mut tested: Vec<&str> = expected().iter().map(|(name, _)| *name).collect();
        tested.extend(REPORTED.iter().map(|(name, ..)| name));
        tested.sort_unstable();
        assert_eq!(names, tested);

        for name in names {
            let mut parser = StreamParser::new(SKILL);
            for line in lines(&name) {
                // Look at every event, also after the outcome is decided.
                parser.outcome = None;
                parser.push_line(line);
            }
            assert_eq!(parser.malformed_lines(), 0, "{name}");
            assert_eq!(parser.unknown_events(), 0, "{name}");
        }
    }

    #[test]
    fn newest_tested_version_made_the_recordings() {
        for (name, _) in expected() {
            let init: Value = serde_json::from_str(&lines(name)[0]).unwrap();
            let version = init["claude_code_version"].as_str().unwrap();
            assert_eq!(ClaudeVersion::parse(version), Some(NEWEST_TESTED), "{name}");
        }
    }

    #[test]
    fn tool_calls_are_decided_before_any_tool_result() {
        for (name, outcome) in expected() {
            if matches!(outcome, TrialOutcome::Failed(_)) || outcome == no_tool_call() {
                continue;
            }
            let lines = lines(name);
            let result = lines.iter().position(|l| l.contains("\"tool_result\""));
            assert!(lines_needed(&lines) <= result.unwrap(), "{name}");
        }
    }

    #[test]
    fn another_tool_is_decided_when_its_call_is_complete() {
        let lines = lines("other-tool-first");
        let decided = &lines[lines_needed(&lines) - 1];
        assert!(decided.contains("\"type\":\"assistant\""), "{decided}");
    }

    #[test]
    fn a_text_answer_is_decided_before_the_result_event() {
        let lines = lines("text-only");
        assert_eq!(lines_needed(&lines), lines.len() - 1);
    }

    #[test]
    fn a_stream_that_ends_early_is_never_a_no_trigger() {
        let reported = REPORTED.iter().map(|(name, ..)| (*name, run(&lines(name))));
        for (name, outcome) in expected().into_iter().chain(reported) {
            let lines = lines(name);
            let needed = lines_needed(&lines);
            assert_eq!(
                run(&lines[..0]),
                TrialOutcome::Failed(Failure::EmptyStream),
                "{name}"
            );
            for end in 1..needed {
                assert_eq!(
                    run(&lines[..end]),
                    TrialOutcome::Failed(Failure::EndedEarly),
                    "{name}, {end} lines"
                );
            }
            assert_eq!(run(&lines[..needed]), outcome, "{name}");
        }
    }

    #[test]
    fn without_partial_messages_the_full_messages_decide() {
        for (name, outcome) in expected() {
            let whole: Vec<String> = lines(name)
                .into_iter()
                .filter(|line| !line.contains("\"type\":\"stream_event\""))
                .collect();
            assert_eq!(run(&whole), outcome, "{name}");
        }
    }

    #[test]
    fn without_full_messages_the_partial_ones_decide() {
        for (name, outcome) in [
            ("skill", TrialOutcome::Triggered),
            ("skill-split-input", TrialOutcome::Triggered),
            ("read-skill-md", TrialOutcome::Triggered),
            ("thinking-then-skill", TrialOutcome::Triggered),
            ("other-tool-first", other("Bash")),
        ] {
            let partial: Vec<String> = lines(name)
                .into_iter()
                .filter(|line| !line.contains("\"type\":\"assistant\""))
                .collect();
            assert_eq!(run(&partial), outcome, "{name}");
        }
    }

    #[test]
    fn malformed_lines_and_unknown_events_are_counted_and_skipped() {
        let mut parser = StreamParser::new(SKILL);
        for line in [
            &b"not json"[..],
            b"{\"type\":\"assis",
            b"[1, 2]",
            b"{\"no\":\"type\"}",
            b"{\"type\":\"system\",\"x\":\"\xff\"}",
            b"",
            b"  \r\n",
            b"{\"type\":\"from_the_future\"}",
            b"{\"type\":\"stream_event\",\"event\":{\"type\":\"from_the_future\"}}",
            b"{\"type\":\"stream_event\"}",
        ] {
            assert_eq!(parser.push_line(line), None);
        }
        assert_eq!(parser.malformed_lines(), 5);
        assert_eq!(parser.unknown_events(), 3);
        let outcome = lines("skill")
            .iter()
            .find_map(|line| parser.push_line(format!("{line}\r\n")).cloned());
        assert_eq!(outcome, Some(TrialOutcome::Triggered));
    }

    #[test]
    fn the_first_decision_stands() {
        let mut parser = StreamParser::new(SKILL);
        for line in lines("other-tool-first") {
            parser.push_line(line);
        }
        assert_eq!(parser.finish(), other("Bash"));
    }

    fn call(tool: &str, field: &str, target: &str) -> TrialOutcome {
        let block = serde_json::json!({"type": "tool_use", "name": tool, "input": {field: target}});
        run(&[serde_json::json!({
            "type": "assistant",
            "message": {"model": "claude-sonnet-5-5", "content": [block]},
        })
        .to_string()])
    }

    #[test]
    fn the_skill_is_matched_by_its_whole_name() {
        for target in [
            "trip-planner-1a2b3c4d",
            "/trip-planner-1a2b3c4d",
            "some-plugin:trip-planner-1a2b3c4d",
        ] {
            assert_eq!(
                call("Skill", "skill", target),
                TrialOutcome::Triggered,
                "{target}"
            );
        }
        for target in ["trip-planner", "trip-planner-1a2b3c4d-x", ""] {
            let expected = other_for("Skill", target);
            assert_eq!(call("Skill", "skill", target), expected, "{target}");
        }
        for target in [
            "/t/.claude/skills/trip-planner-1a2b3c4d/SKILL.md",
            "C:\\t\\.claude\\skills\\trip-planner-1a2b3c4d\\SKILL.md",
        ] {
            assert_eq!(
                call("Read", "file_path", target),
                TrialOutcome::Triggered,
                "{target}"
            );
        }
        let target = "/t/trip-planner-1a2b3c4d.md";
        assert_eq!(call("Read", "file_path", target), other_for("Read", target));
    }

    #[test]
    fn a_long_name_of_another_file_is_cut() {
        let long = "ü".repeat(MAX_TARGET + 1);
        let cut = format!("{}…", "ü".repeat(MAX_TARGET));
        let outcome = call("Read", "file_path", &long);
        assert_eq!(
            outcome,
            TrialOutcome::NotTriggered(NoTrigger::OtherToolFirst {
                tool: "Read".into(),
                target: Some(cut),
            })
        );
    }

    /// The parser after the lines of a recording up to the decision, as the runner feeds it.
    fn decided(name: &str) -> StreamParser {
        let mut parser = StreamParser::new(SKILL);
        for line in lines(name) {
            if parser.push_line(line).is_some() {
                break;
            }
        }
        parser
    }

    #[test]
    fn tokens_are_those_of_the_replies_up_to_the_decision() {
        let tokens = |input, output| Tokens {
            input,
            output,
            ..Tokens::default()
        };
        // One reply each, although its counts come in up to three events.
        assert_eq!(decided("skill").tokens(), Some(tokens(1, 1)));
        assert_eq!(decided("text-only").tokens(), Some(tokens(1, 1)));
        // The reply that was cut and the one that went on
        let resumed = decided("max-tokens-then-skill").tokens();
        assert_eq!(resumed, Some(tokens(2, 2)));
        // A reply that an API error broke off was asked for and reported, so it counts next to
        // the one that replaced it.
        let repeated = decided("api-error-mid-text-retried").tokens();
        assert_eq!(repeated, Some(tokens(2, 2)));
        // What the CLI writes itself is no reply, and it reports no tokens of its own.
        for name in ["api-error", "local-command"] {
            assert_eq!(decided(name).tokens(), None, "{name}");
        }
        assert_eq!(StreamParser::new(SKILL).tokens(), None);
    }

    #[test]
    fn the_counts_of_a_reply_grow_and_include_the_cache() {
        let mut parser = StreamParser::new(SKILL);
        let event =
            |event: Value| serde_json::json!({"type": "stream_event", "event": event}).to_string();
        parser.push_line(event(serde_json::json!({
            "type": "message_start",
            "message": {"id": "m1", "usage": {
                "input_tokens": 7, "output_tokens": 1,
                "cache_creation_input_tokens": 300, "cache_read_input_tokens": 9000,
            }},
        })));
        parser.push_line(event(serde_json::json!({
            "type": "message_delta", "delta": {}, "usage": {"output_tokens": 42},
        })));
        // The full message of the same reply, and one that was not streamed
        for (id, output) in [("m1", 5), ("m2", 3)] {
            parser.push_line(
                serde_json::json!({
                    "type": "assistant",
                    "message": {"id": id, "model": "m", "content": [],
                                "usage": {"input_tokens": 7, "output_tokens": output}},
                })
                .to_string(),
            );
        }
        assert_eq!(
            parser.tokens(),
            Some(Tokens {
                input: 14,
                output: 45,
                cache_creation: 300,
                cache_read: 9000,
            })
        );
    }

    #[test]
    fn the_cost_is_taken_only_from_a_result_that_has_one() {
        // The recordings keep no cost.
        for (name, _) in expected() {
            let mut parser = StreamParser::new(SKILL);
            for line in lines(name) {
                parser.push_line(line);
            }
            assert_eq!(parser.cost(), None, "{name}");
        }
        let result = |cost: Value| {
            let mut parser = decided("text-only");
            // After the decision, as the CLI finishes just then.
            parser.push_line(
                serde_json::json!({"type": "result", "subtype": "success", "total_cost_usd": cost})
                    .to_string(),
            );
            assert_eq!(parser.finish_ref(), Some(&no_tool_call()));
            parser.cost()
        };
        assert_eq!(result(0.0125.into()), Some(0.0125));
        assert_eq!(result(0.into()), Some(0.0));
        for cost in [Value::Null, "0.5".into(), (-1).into()] {
            assert_eq!(result(cost.clone()), None, "{cost}");
        }
    }

    #[test]
    fn a_tool_that_ran_is_noticed_also_after_the_decision() {
        let ran = |name: &str| {
            let mut parser = StreamParser::new(SKILL);
            for line in lines(name) {
                parser.push_line(line);
            }
            parser.tool_ran()
        };
        // Recorded without the settings that deny every call
        for name in ["skill", "other-tool-first", "read-other-file"] {
            assert!(ran(name), "{name}");
        }
        for name in ["text-only", "unreadable-input", "other-skill", "api-error"] {
            assert!(!ran(name), "{name}");
        }

        let result = |text: Value, is_error: Value, decision: &str| {
            let mut parser = StreamParser::new(SKILL);
            let block = serde_json::json!({
                "type": "tool_result", "tool_use_id": "t", "content": text, "is_error": is_error,
            });
            parser.push_line(
                serde_json::json!({
                    "type": "user",
                    "message": {"content": [block]},
                    "tool_result_meta": [{"id": "t", "permission_decision": {"decision": decision}}],
                    "parent_tool_use_id": "a subagent has run already",
                })
                .to_string(),
            );
            parser.tool_ran()
        };
        let denial = "PreToolUse:Bash hook error: [exit 2]: No stderr output";
        assert!(!result(denial.into(), true.into(), "accept"));
        let blocks = serde_json::json!([{"type": "text", "text": denial}]);
        assert!(!result(blocks, true.into(), "accept"));
        assert!(!result("Permission denied".into(), true.into(), "reject"));
        // The command ran and failed, or printed what looks like a denial.
        assert!(result("Exit code 1".into(), true.into(), "accept"));
        assert!(result(denial.into(), false.into(), "accept"));
        assert!(result(denial.into(), Value::Null, "accept"));
    }

    #[test]
    fn events_of_a_subagent_are_ignored() {
        let mut event: Value = serde_json::from_str(
            lines("other-tool-first")
                .iter()
                .find(|line| line.contains("\"type\":\"assistant\""))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(run(&[event.to_string()]), other("Bash"));
        event["parent_tool_use_id"] = "toolu_1".into();
        assert_eq!(
            run(&[event.to_string()]),
            TrialOutcome::Failed(Failure::EndedEarly)
        );
    }

    #[test]
    fn an_error_result_without_text_gives_its_subtype() {
        assert_eq!(
            run(&[r#"{"type":"result","subtype":"error_during_execution"}"#]),
            TrialOutcome::Failed(Failure::Reported {
                message: "error_during_execution".into(),
                status: None
            })
        );
    }

    #[test]
    fn the_session_gives_the_model_and_must_have_the_skill() {
        let mut parser = StreamParser::new(SKILL);
        parser.push_line(&lines("skill")[0]);
        let session = parser.take_session();
        assert_eq!(session.model.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(session.skills, None);

        let init = |skills: &[&str]| {
            serde_json::json!({"type": "system", "subtype": "init", "skills": skills}).to_string()
        };
        let mut parser = StreamParser::new(SKILL);
        assert_eq!(parser.push_line(init(&["pdf", SKILL])), None);
        assert_eq!(
            run(&[init(&["pdf", "trip-planner"])]),
            TrialOutcome::Failed(Failure::SkillNotLoaded)
        );
    }

    #[test]
    fn only_decided_trials_count() {
        assert_eq!(TrialOutcome::Triggered.triggered(), Some(true));
        assert_eq!(no_tool_call().triggered(), Some(false));
        assert_eq!(other("Bash").triggered(), Some(false));
        assert_eq!(TrialOutcome::TimedOut.triggered(), None);
        assert_eq!(TrialOutcome::Failed(Failure::EndedEarly).triggered(), None);
    }

    #[test]
    fn versions_are_read_and_compared() {
        let parse = ClaudeVersion::parse;
        assert_eq!(
            parse("2.1.332 (Claude Code)\n"),
            Some(ClaudeVersion(2, 1, 332))
        );
        assert_eq!(parse("2.2.0-beta.1"), Some(ClaudeVersion(2, 2, 0)));
        for output in ["", "claude", "2.1", "2.1.x", "a.b.c"] {
            assert_eq!(parse(output), None, "{output}");
        }
        assert!(parse("2.1.1000") > parse("2.1.999"));
        assert!(parse("2.10.0") > parse("2.9.9"));
    }

    #[test]
    fn warns_about_newer_and_unreadable_versions() {
        assert_eq!(version_warning("2.1.332 (Claude Code)"), None);
        assert_eq!(version_warning("1.0.100 (Claude Code)"), None);
        let warning = version_warning("2.1.333 (Claude Code)").unwrap();
        assert!(
            warning.starts_with("claude 2.1.333 is newer than 2.1.332"),
            "{warning}"
        );
        let warning = version_warning("command not found\n").unwrap();
        assert!(warning.contains("'command not found'"), "{warning}");
    }
}
