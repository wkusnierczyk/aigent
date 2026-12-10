//! Model-backed trigger probe: asks Claude each query and sees whether it calls the skill.
//!
//! **This costs money or plan usage.** Every trial is a call to a model through the `claude` CLI,
//! on the user's Claude plan or API credit. Answers also vary from one run to the next, so each
//! query is asked several times and the result is a rate. The lexical probe, which is free and
//! always gives the same result, is in [`crate::tester`].
//!
//! The method is that of skill-creator's `run_eval.py`. A copy of the skill is installed under a
//! unique name in a temporary directory, `claude -p <query>` runs there, and the first tool the
//! model calls decides: the skill, or anything else. `claude` is ended as soon as the trial is
//! decided. The tools that the model asks for are denied, so they do not run even if `claude` goes
//! on for a moment: a hook in its settings for the trial does that. Managed settings of an organization
//! can turn such hooks off. Creating a `ClaudeProbe` fails where it finds that, and a run
//! stops if the output of `claude` shows that a tool has run.
//!
//! ```rust,no_run
//! use std::path::Path;
//! use aigent::probe::{trigger_queries, ClaudeOptions, ClaudeProbe};
//!
//! # fn main() -> aigent::Result<()> {
//! let skill = Path::new("my-skill");
//! let queries = trigger_queries(skill)?;
//! let mut options = ClaudeOptions::default();
//! options.runs = 5;
//! let probe = ClaudeProbe::new(options)?;
//! println!("{} trials", probe.trials(queries.len()));
//! let report = probe.run(skill, &queries, None)?;
//! println!("{}", aigent::probe::format_report(&report));
//! # Ok(())
//! # }
//! ```
//!
//! # The skill and its queries are input from anybody
//!
//! A skill that was downloaded brings its own files and, in `tests.yml` or an eval set, its own
//! queries. Nothing of that may run or change the user's setup: the directories that Claude Code
//! reads as configuration (`.claude`, `.claude-plugin`) are not copied, a query that starts with `/`
//! is refused because `claude -p` takes it for a command
//! ([`check_queries`](crate::probe::check_queries)), and a run of more than
//! [`ClaudeOptions::max_trials`](crate::probe::ClaudeOptions::max_trials) trials is refused,
//! because the files decide that number.
//!
//! # A run that is stopped
//!
//! A run stops early when it is cancelled, when its first trials all fail the same way, and when
//! [`GIVE_UP_IN_A_ROW`](crate::probe::GIVE_UP_IN_A_ROW) trials in a row are refused by the API
//! with the same status (401, 403 or 429: no key, no access, or a usage limit). If a trial was
//! decided by then, [`ClaudeProbe::run`](crate::probe::ClaudeProbe::run) still returns a report: it
//! is marked [`ProbeReport::incomplete`](crate::probe::ProbeReport::incomplete) and holds the
//! trials that had finished, because they were paid for.
//!
//! # What is left behind
//!
//! The copy is removed and `claude` ended when a run finishes, fails, panics or is cancelled
//! (the `cancel` option). If aigent itself is killed (`kill -9`, a crash, a power cut), the
//! directory `aigent-probe-<16-hex>` stays in the system's temporary directory, and with the
//! `project` option the copy `.claude/skills/<name>-<8-hex>` stays in the project until the next
//! run there, which removes it. On Unix the
//! `claude` processes then also go on until they have answered, at most one per worker; their tool
//! calls stay denied.

pub(crate) mod claude;
mod install;
mod policy;
mod process;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::errors::{AigentError, Result};
use crate::models::SkillProperties;
use claude::{Failure, NoTrigger, Session, StreamParser, Tokens, TrialOutcome};
use install::{probe_error, Install};
pub use process::catch_interrupt;

const TOOL_RAN: &str = "stopped because claude has run a tool that the model asked for, although \
    aigent makes it deny every call. Managed settings of your organization may turn off the hook \
    for that, which 'claude' shows under /status";

/// Number of trials that must fail the same way, with none decided, before a run gives up.
const GIVE_UP_AFTER: usize = 3;

/// Number of trials in a row that the API must refuse with the same status, one that does not go
/// away by itself, before a run gives up, however many trials were decided before.
pub const GIVE_UP_IN_A_ROW: usize = 5;

/// The statuses of the API for which a run gives up: no valid key, no access, and a usage limit,
/// which `claude` has waited for and tried again by itself before it reports it.
const LASTING: [u64; 3] = [401, 403, 429];

/// Number of trials that a run may have unless [`ClaudeOptions::max_trials`] says otherwise.
pub const DEFAULT_MAX_TRIALS: usize = 1000;

/// How much of a refused query is shown.
const SHOWN_QUERY: usize = 60;

/// Settings of a model-backed probe.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClaudeOptions {
    /// Number of times each query is asked. Default: 3.
    pub runs: usize,
    /// Trigger rate from which a query counts as triggering the skill. Default: 0.5.
    pub threshold: f64,
    /// Number of trials that run at the same time, at most 256. Default: 4.
    pub workers: usize,
    /// Model ID or alias for `claude --model`. Default: the model set in Claude Code.
    pub model: Option<String>,
    /// Time limit of one trial. Default: 60 seconds.
    pub timeout: Duration,
    /// Most trials that [`ClaudeProbe::run`] starts for one skill; with more, it fails before the
    /// first. The number of queries comes from a file that may be somebody else's, and each trial
    /// is paid for. Default: [`DEFAULT_MAX_TRIALS`].
    pub max_trials: usize,
    /// Project to install the copy in, so that the skill competes with the other skills there.
    /// Default: a temporary directory.
    pub project: Option<PathBuf>,
    /// The `claude` program: a path, or a name to look up on `PATH`. Default: the first `claude`
    /// on `PATH`.
    pub program: Option<PathBuf>,
    /// Stops the run when it becomes true. See [`catch_interrupt`].
    pub cancel: Option<&'static AtomicBool>,
    /// Called after each trial that has finished, with their number so far and the number of
    /// trials of the run, from the thread of the trial. Default: nothing.
    pub progress: Option<fn(finished: usize, planned: usize)>,
    /// Directory to keep the output of `claude` in, one file for each trial:
    /// `<copy of the skill>-q<number of the query>-<n>.jsonl`. It is created if missing, and no
    /// file there is replaced. The files hold the query, what the model answered, and what `claude`
    /// says about the machine, such as paths and the names of tools and skills. Default: nothing
    /// is kept.
    pub keep_streams: Option<PathBuf>,
}

impl Default for ClaudeOptions {
    fn default() -> Self {
        Self {
            runs: 3,
            threshold: 0.5,
            workers: 4,
            model: None,
            timeout: Duration::from_secs(60),
            max_trials: DEFAULT_MAX_TRIALS,
            project: None,
            program: None,
            cancel: None,
            progress: None,
            keep_streams: None,
        }
    }
}

/// A query for the probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeQuery {
    /// The user prompt.
    pub query: String,
    /// Whether the prompt should make the model use the skill, or `None` to only measure the rate.
    pub should_trigger: Option<bool>,
}

/// Results of a model-backed probe of one skill.
///
/// Serialized, it has the keys of the output of skill-creator's `run_eval.py`, so that
/// `improve_description.py` can read it, and some more.
#[derive(Debug, serde::Serialize)]
#[non_exhaustive]
pub struct ProbeReport {
    /// Name of the skill.
    pub skill_name: String,
    /// Description of the skill.
    pub description: String,
    /// Full ID of the model that was asked, as `claude` gives it.
    pub model: Option<String>,
    /// Version of the `claude` CLI.
    pub claude_version: String,
    /// Queries with at least one decided trial.
    pub results: Vec<QueryReport>,
    /// Queries without a decided trial. They neither pass nor fail. They are kept apart from
    /// `results` because `improve_description.py` takes every query there that did not pass for
    /// one that failed.
    pub undecided: Vec<QueryReport>,
    /// Counts over all queries.
    pub summary: ProbeSummary,
    /// Whether the run was stopped before all its trials had finished. The rates are then those of
    /// the trials that had, and queries that no trial was decided for are in `undecided`.
    pub incomplete: bool,
    /// Why the run was stopped, if it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// Number of trials of the run and of those that finished.
    pub trials: TrialCount,
    /// Tokens that `claude` reported, or `None` if it reported none in any trial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    /// Cost that `claude` reported, or `None` if it reported none in any trial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    /// What the user should know about this run.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

/// Number of trials of a run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct TrialCount {
    /// Queries times runs of each.
    pub planned: usize,
    /// Trials that ended with or without a decision. Fewer than `planned` if the run was stopped.
    pub finished: usize,
}

/// Tokens that `claude` reported for the replies of the model, summed over the trials.
///
/// A trial is ended as soon as it is decided, so a reply that was still being written counts as far
/// as it had come: the output tokens are a lower bound. A reply that an error of the API broke off,
/// and that `claude` asked for again, counts as far as it was reported too. A request that failed
/// before any reply reports no tokens and is not in it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct TokenUsage {
    /// Input tokens that were neither read from nor written to the cache.
    pub input_tokens: u64,
    /// Output tokens, as far as they were reported.
    pub output_tokens: u64,
    /// Input tokens written to the cache.
    pub cache_creation_input_tokens: u64,
    /// Input tokens read from the cache.
    pub cache_read_input_tokens: u64,
    /// Number of trials that reported tokens.
    pub trials: usize,
}

/// Cost that `claude` reported, summed over the trials that reported one.
///
/// `claude` gives the cost when it finishes, and a trial is ended as soon as it is decided, so most
/// trials report none: this is not the cost of the run. On a Claude plan it is what the usage would
/// have cost through the API.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct Cost {
    /// US dollars.
    pub usd: f64,
    /// Number of trials that reported a cost.
    pub trials: usize,
}

/// Result of one query.
#[derive(Debug, Default, serde::Serialize)]
#[non_exhaustive]
pub struct QueryReport {
    /// The user prompt.
    pub query: String,
    /// Whether the prompt should make the model use the skill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub should_trigger: Option<bool>,
    /// `triggers` divided by `runs`, or `None` if no trial was decided.
    pub trigger_rate: Option<f64>,
    /// Number of trials in which the model called the skill.
    pub triggers: usize,
    /// Number of decided trials. Trials that failed or timed out are not in it.
    pub runs: usize,
    /// Whether the rate is on the expected side of the threshold. `None` without an expectation or
    /// a decided trial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass: Option<bool>,
    /// Number of trials that reached the time limit.
    pub timed_out: usize,
    /// Number of trials that failed.
    pub failed: usize,
    /// Tools that the model called first instead of the skill, with the number of trials. `Skill`
    /// and `Read` stand for another skill and another file.
    pub other_tools: BTreeMap<String, usize>,
    /// For `Skill` and `Read` in `other_tools`: the other skills and files, as the model named
    /// them, with the number of trials.
    pub other_targets: BTreeMap<String, BTreeMap<String, usize>>,
    /// Number of trials in which the model answered without calling a tool.
    pub no_tool_call: usize,
    /// What went wrong in the failed trials, each message once.
    pub errors: Vec<String>,
}

/// Counts of a [`ProbeReport`].
#[derive(Debug, Default, serde::Serialize)]
#[non_exhaustive]
pub struct ProbeSummary {
    /// Number of queries in `results`: `passed` and `failed` together.
    pub total: usize,
    /// Number of queries that passed.
    pub passed: usize,
    /// Number of queries that failed.
    pub failed: usize,
    /// Number of queries in `undecided`.
    pub undecided: usize,
}

/// Checks that a skill can be installed for a probe and that the probe can give a result, without
/// installing it or calling a model. A run does the same before its first trial.
///
/// # Errors
///
/// Returns an error if the skill cannot be read or copied, if its name cannot be changed or cannot
/// be the name of a directory, or if it has `disable-model-invocation` set to `true` or to another
/// spelling that Claude Code reads as true (`yes`, `on`, `1`).
pub fn check_skill(skill_dir: &Path) -> Result<()> {
    install::read_skill(skill_dir).map(|_| ())
}

/// Checks that every query would reach the model as a prompt. A run does the same before its first
/// trial.
///
/// `claude -p` takes a prompt that starts with `/` for a command or for a call of a skill with
/// arguments, and carries it out in the user's own setup. Queries come from files that may be
/// somebody else's, so such a query is refused, also after white space.
///
/// # Errors
///
/// Returns an error that names the first query that starts with `/`.
pub fn check_queries(queries: &[ProbeQuery]) -> Result<()> {
    let is_command = |query: &&ProbeQuery| query.query.trim_start().starts_with('/');
    let Some(at) = queries.iter().position(|query| is_command(&query)) else {
        return Ok(());
    };
    let text = queries[at].query.trim_start();
    let mut shown: String = text.chars().take(SHOWN_QUERY).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    Err(probe_error(format!(
        "query {} starts with '/', which claude would take for a command and not send to the \
         model: \"{shown}\"",
        at + 1
    )))
}

/// Reads the queries of a skill's `tests.yml`. Its `min_score` and `strength` are about word
/// overlap and have no meaning here.
///
/// # Errors
///
/// Returns an error if `tests.yml` is missing or cannot be read or parsed.
pub fn trigger_queries(skill_dir: &Path) -> Result<Vec<ProbeQuery>> {
    Ok(to_probe(crate::test_runner::read_queries(skill_dir)?))
}

/// Reads the queries of a skill-creator trigger eval set.
///
/// # Errors
///
/// Returns an error if the file cannot be read or parsed.
pub fn eval_set_queries(eval_set: &Path) -> Result<Vec<ProbeQuery>> {
    Ok(to_probe(crate::trigger_set::read_eval_set(eval_set)?))
}

fn to_probe(queries: Vec<crate::test_runner::TriggerQuery>) -> Vec<ProbeQuery> {
    let convert = |query: crate::test_runner::TriggerQuery| ProbeQuery {
        query: query.input,
        should_trigger: Some(query.should_match),
    };
    queries.into_iter().map(convert).collect()
}

/// Probes skills with the `claude` CLI.
#[derive(Debug)]
pub struct ClaudeProbe {
    options: ClaudeOptions,
    program: PathBuf,
    version: String,
    warnings: Vec<String>,
}

impl ClaudeProbe {
    /// Checks the options and the settings on this machine, finds the `claude` CLI and asks for its
    /// version, which calls no model. In a project, removes the copies that killed runs have left.
    ///
    /// # Errors
    ///
    /// Returns an error if an option is out of range, if `claude` is not found or does not run, or
    /// if managed settings of Claude Code could keep aigent from denying tool calls.
    pub fn new(options: ClaudeOptions) -> Result<Self> {
        for (name, number) in [("runs", options.runs), ("workers", options.workers)] {
            if number == 0 {
                return Err(probe_error(format!("{name} must be at least 1")));
            }
        }
        if !(options.threshold > 0.0 && options.threshold <= 1.0) {
            return Err(probe_error(
                "threshold must be above 0 and at most 1".to_string(),
            ));
        }
        if options.timeout.is_zero() {
            return Err(probe_error("timeout must be above 0".to_string()));
        }
        if let Some(project) = &options.project {
            install::check_project(project)?;
        }
        let mut options = options;
        if let Some(dir) = &options.keep_streams {
            // Relative to where the run was started, wherever it is when a trial ends.
            let dir = std::path::absolute(dir)?;
            std::fs::create_dir_all(&dir).map_err(|e| {
                let dir = dir.display();
                probe_error(format!(
                    "cannot create the directory for the streams, {dir}: {e}"
                ))
            })?;
            options.keep_streams = Some(dir);
        }
        policy::check_managed_settings()?;
        let program = match &options.program {
            // A path, unlike a bare name, would be taken from the directory of the trial.
            Some(program) if program.components().count() > 1 => std::path::absolute(program)?,
            Some(program) => program.clone(),
            None => find_claude(std::env::var_os("PATH").as_deref()).ok_or_else(|| {
                probe_error("'claude' is not on PATH; install Claude Code first".to_string())
            })?,
        };
        let output = version_output(&program, options.cancel)?;
        let (mut settings, mut swept) = (Vec::new(), Vec::new());
        if let Some(project) = &options.project {
            let config = project.join(".claude");
            settings.push(config.join("settings.local.json"));
            settings.push(config.join("settings.json"));
            swept = install::sweep(project)?;
        }
        settings.extend(policy::config_dir().map(|dir| dir.join("settings.json")));
        let removed =
            |dir: PathBuf| format!("removed what a killed run had left: {}", dir.display());
        Ok(Self {
            version: claude::ClaudeVersion::parse(&output)
                .map_or_else(|| output.trim().to_string(), |version| version.to_string()),
            warnings: claude::version_warning(&output)
                .into_iter()
                .chain(policy::hooks_warning(&settings))
                .chain(swept.into_iter().map(removed))
                .collect(),
            options,
            program,
        })
    }

    /// Version of the `claude` CLI.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// What the user should know before a run: that the `claude` CLI is newer than the newest
    /// version aigent was tested with, that hooks the user has turned off will run, or that copies
    /// of killed runs were removed from the project.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Number of trials in a run of this many queries. Each is at least one model call. `claude`
    /// makes more if it repeats one after an API error or goes on after a reply that was cut, and
    /// it may start another before it is ended.
    #[must_use]
    pub fn trials(&self, queries: usize) -> usize {
        queries.saturating_mul(self.options.runs)
    }

    /// Asks the model every query, [`ClaudeOptions::runs`] times. **This costs money or plan
    /// usage.**
    ///
    /// `eval_set` is the file the queries came from, if any. It is not given to the model.
    ///
    /// # Errors
    ///
    /// Returns an error if the skill cannot be read or installed, if a query starts with `/`
    /// ([`check_queries`]), or if there are more trials than [`ClaudeOptions::max_trials`]. No
    /// trial has run then.
    ///
    /// Returns [`AigentError::ProbeStopped`] if a tool has run in a trial although every call is
    /// denied, and if the run is stopped before any trial is decided: it is cancelled, its first
    /// trials all fail the same way, for example because nobody is logged in, or
    /// [`GIVE_UP_IN_A_ROW`] trials in a row are refused by the API with the same status. The rest
    /// of the trials is not run then, and other skills would meet the same problem.
    ///
    /// A run that is stopped after a trial was decided is not an error: the report has
    /// [`ProbeReport::incomplete`] set, and other skills would meet the same problem too.
    pub fn run(
        &self,
        skill_dir: &Path,
        queries: &[ProbeQuery],
        eval_set: Option<&Path>,
    ) -> Result<ProbeReport> {
        let props = install::read_skill(skill_dir)?;
        check_queries(queries)?;
        let (trials, limit) = (self.trials(queries.len()), self.options.max_trials);
        if trials > limit {
            return Err(probe_error(format!(
                "{trials} trials (queries: {}, runs of each: {}) are more than the limit of {limit}",
                queries.len(),
                self.options.runs
            )));
        }
        let project = self.options.project.as_deref();
        let install = Install::new(skill_dir, &props, eval_set, project)?;
        let (trials, stopped) = self.run_trials(&install, queries)?;
        let mut report = self.report(&props, &install, queries, &trials);
        report.incomplete = stopped.is_some();
        report.stopped = stopped;
        Ok(report)
    }

    /// Runs all trials and returns those that finished, with the index of their query, and why the
    /// run was stopped if it was and a trial had been decided by then.
    fn run_trials(
        &self,
        install: &Install,
        queries: &[ProbeQuery],
    ) -> Result<(Vec<Finished>, Option<String>)> {
        // Each query once, then each query again: the first trials are then about different
        // queries, and if they all fail, the reason is not the query.
        let rounds = (0..self.options.runs).flat_map(|_| 0..queries.len());
        let waiting: Mutex<VecDeque<usize>> = Mutex::new(rounds.collect());
        let done = Mutex::new(Vec::new());
        let gave_up = OnceLock::new();
        let tool_ran = AtomicBool::new(false);
        let planned = self.trials(queries.len());
        let interrupted = || {
            let cancel = self.options.cancel;
            cancel.is_some_and(|flag| flag.load(Ordering::SeqCst))
        };
        let cancelled = || gave_up.get().is_some() || interrupted();

        let work = || {
            while !cancelled() {
                // Not in the condition of a loop, which would hold the lock during the trial.
                let next = lock(&waiting).pop_front();
                let Some(index) = next else { break };
                let Some(trial) = self.trial(install, index, &queries[index].query, &cancelled)
                else {
                    break;
                };
                if trial.tool_ran {
                    tool_ran.store(true, Ordering::SeqCst);
                    let _ = gave_up.set(TOOL_RAN.to_string());
                }
                let mut done = lock(&done);
                done.push((index, trial));
                if let Some(progress) = self.options.progress {
                    progress(done.len(), planned);
                }
                let so_far = format!("stopped after {} of {planned} trials", done.len());
                let more_to_start = !lock(&waiting).is_empty();
                if let Some(message) = common_failure(&done).filter(|_| more_to_start) {
                    let _ = gave_up.set(format!(
                        "{so_far}, which all failed the same way: {message}"
                    ));
                } else if done.len() == planned {
                    // Nothing is left to stop.
                } else if let Some((status, message)) = lasting_failure(&done) {
                    // Also when every trial has started: those that still run may take their
                    // whole time limit, and would be refused as well.
                    let _ = gave_up.set(format!(
                        "{so_far}: the last {GIVE_UP_IN_A_ROW} were all refused by the API with \
                         status {status}: {message}"
                    ));
                }
            }
        };
        std::thread::scope(|scope| {
            let workers = self.options.workers.min(process::MAX_RUNNING);
            for _ in 0..workers.min(self.trials(queries.len())) {
                scope.spawn(work);
            }
        });

        let done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
        let gave_up = gave_up.into_inner();
        // A signal that comes when everything is done has stopped nothing.
        let cut_short = interrupted() && done.len() < planned;
        let decided = |(_, trial): &(usize, Trial)| trial.outcome.triggered().is_some();
        // What a run has found is of no use if its tools were not kept from running.
        let keep = !tool_ran.into_inner() && done.iter().any(decided);
        match gave_up {
            Some(message) if !keep => Err(AigentError::ProbeStopped { message }),
            None if cut_short && !keep => Err(stopped_by_user()),
            None if cut_short => {
                let so_far = format!("interrupted after {} of {planned} trials", done.len());
                Ok((done, Some(so_far)))
            }
            stopped => Ok((done, stopped)),
        }
    }

    /// Runs one trial of the query with this index. Returns `None` if it was cancelled.
    fn trial(
        &self,
        install: &Install,
        index: usize,
        query: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Trial> {
        let mut command = Command::new(&self.program);
        command
            .args(["-p", "--output-format", "stream-json", "--verbose"])
            .args(["--include-partial-messages", "--no-session-persistence"])
            // The settings deny every tool call, the permission mode those that need an approval.
            // Neither changes what is sent to the model.
            .args(["--permission-mode", "dontAsk", "--settings"])
            .arg(&install.settings);
        if let Some(model) = &self.options.model {
            command.args(["--model", model]);
        }
        command
            .args(["--", query])
            .current_dir(&install.project)
            // Set inside a Claude Code session, where it keeps `claude` from starting.
            .env_remove("CLAUDECODE");

        let mut parser = StreamParser::new(&install.name);
        let mut tokens = None;
        let mut stream = self.options.keep_streams.as_ref().map(|_| Vec::new());
        let end = process::run(&mut command, self.options.timeout, cancelled, |line| {
            if let Some(stream) = &mut stream {
                stream.extend_from_slice(line);
                if !line.ends_with(b"\n") {
                    stream.push(b'\n');
                }
            }
            // What comes after the decision depends on how fast `claude` was ended.
            let decided = parser.push_line(line).is_some();
            if decided && tokens.is_none() {
                tokens = Some(parser.tokens());
            }
            decided || parser.tool_ran()
        });
        let stream_error = match (&self.options.keep_streams, &stream) {
            (Some(dir), Some(stream)) if !stream.is_empty() => {
                let name = format!("{}-q{}", install.name, index + 1);
                keep_stream(dir, &name, stream).err()
            }
            _ => None,
        };
        let mut details = String::new();
        let timed_out = match end {
            Ok(process::End::Cancelled) => return None,
            Ok(process::End::TimedOut) => true,
            Ok(process::End::Stopped) => false,
            Ok(process::End::Closed { status, stderr }) => {
                if let Some(status) = status.filter(|status| !status.success()) {
                    details = format!(" ({status})");
                }
                if !stderr.is_empty() {
                    details = format!("{details}: {stderr}");
                }
                false
            }
            Err(e) => {
                let message = format!("cannot start {}: {e}", self.program.display());
                let status = None;
                return Some(Trial {
                    message: Some(message.clone()),
                    outcome: TrialOutcome::Failed(Failure::Reported { message, status }),
                    session: Session::default(),
                    not_understood: 0,
                    tool_ran: false,
                    tokens: None,
                    cost: None,
                    stream_error: None,
                });
            }
        };

        let session = parser.take_session();
        let not_understood = parser.malformed_lines() + parser.unknown_events();
        let tool_ran = parser.tool_ran();
        let tokens = tokens.unwrap_or_else(|| parser.tokens());
        let cost = parser.cost();
        let outcome = if timed_out {
            TrialOutcome::TimedOut
        } else {
            parser.finish()
        };
        let message = match &outcome {
            TrialOutcome::Failed(failure @ (Failure::EmptyStream | Failure::EndedEarly)) => {
                Some(format!("{failure}{details}"))
            }
            TrialOutcome::Failed(failure) => Some(failure.to_string()),
            TrialOutcome::TimedOut => Some(format!(
                "no decision within {} seconds",
                self.options.timeout.as_secs()
            )),
            _ => None,
        };
        Some(Trial {
            outcome,
            message,
            session,
            not_understood,
            tool_ran,
            tokens,
            cost,
            stream_error,
        })
    }

    fn report(
        &self,
        props: &SkillProperties,
        install: &Install,
        queries: &[ProbeQuery],
        trials: &[(usize, Trial)],
    ) -> ProbeReport {
        let mut report = ProbeReport {
            skill_name: props.name.clone(),
            description: props.description.clone(),
            model: trials.iter().find_map(|(_, t)| t.session.model.clone()),
            claude_version: self.version.clone(),
            results: Vec::new(),
            undecided: Vec::new(),
            summary: ProbeSummary::default(),
            incomplete: false,
            stopped: None,
            trials: TrialCount {
                planned: self.trials(queries.len()),
                finished: trials.len(),
            },
            usage: token_usage(trials),
            cost: cost(trials),
            warnings: warnings(props, install, trials),
        };
        for (index, query) in queries.iter().enumerate() {
            let own = trials.iter().filter(|(of, _)| *of == index);
            let result = query_report(query, own.map(|(_, t)| t), self.options.threshold);
            match result.pass {
                Some(true) => report.summary.passed += 1,
                Some(false) => report.summary.failed += 1,
                None => {}
            }
            if result.runs > 0 {
                report.results.push(result);
            } else {
                report.undecided.push(result);
            }
        }
        report.summary.total = report.results.len();
        report.summary.undecided = report.undecided.len();
        report
    }
}

/// A trial that has finished, with the index of its query.
type Finished = (usize, Trial);

/// What came out of one trial.
#[derive(Debug)]
struct Trial {
    outcome: TrialOutcome,
    /// Why there is no decision.
    message: Option<String>,
    session: Session,
    /// Number of lines and events of the stream that the parser does not know.
    not_understood: usize,
    /// The output shows that a tool has run, which should be impossible.
    tool_ran: bool,
    /// Tokens of the replies up to the decision, if `claude` reported any.
    tokens: Option<Tokens>,
    /// Cost of the trial, if `claude` reported it.
    cost: Option<f64>,
    /// Why the output of `claude` was not kept, although that was asked for.
    stream_error: Option<String>,
}

impl Trial {
    /// What identifies a failure that may hit every trial alike, or `None` if this is not one. An
    /// API error is known by its status, as its message may hold the ID of the request.
    fn failure_kind(&self) -> Option<String> {
        match &self.outcome {
            TrialOutcome::TimedOut
            | TrialOutcome::Failed(
                Failure::Reported { status: None, .. }
                | Failure::EmptyStream
                | Failure::EndedEarly
                | Failure::SkillNotLoaded,
            ) => self.message.clone(),
            TrialOutcome::Failed(Failure::Reported {
                status: Some(status),
                ..
            }) => Some(status.to_string()),
            // These depend on the query.
            TrialOutcome::Failed(Failure::NoReply | Failure::UnreadableCall)
            | TrialOutcome::Triggered
            | TrialOutcome::NotTriggered(_) => None,
        }
    }
}

/// The message of the trials so far if there are enough of them and they all failed the same way.
fn common_failure(trials: &[(usize, Trial)]) -> Option<&str> {
    let (_, first) = trials.first()?;
    let kind = first.failure_kind()?;
    let all = trials
        .iter()
        .all(|(_, trial)| trial.failure_kind().as_ref() == Some(&kind));
    (all && trials.len() >= GIVE_UP_AFTER)
        .then_some(first.message.as_deref())
        .flatten()
}

/// The status and the message of the last trial if the last [`GIVE_UP_IN_A_ROW`] trials were all
/// refused by the API with that status, and it is one that does not go away by itself.
fn lasting_failure(trials: &[(usize, Trial)]) -> Option<(u64, &str)> {
    let status = |(_, trial): &(usize, Trial)| match &trial.outcome {
        TrialOutcome::Failed(Failure::Reported { status, .. }) => *status,
        _ => None,
    };
    let last = trials.len().checked_sub(GIVE_UP_IN_A_ROW)?;
    let last = &trials[last..];
    let common = status(last.first()?).filter(|status| LASTING.contains(status))?;
    let all = last.iter().all(|trial| status(trial) == Some(common));
    let message = trials.last()?.1.message.as_deref()?;
    all.then_some((common, message))
}

/// Sums the tokens of the trials that reported any.
fn token_usage(trials: &[(usize, Trial)]) -> Option<TokenUsage> {
    let mut usage = TokenUsage::default();
    for tokens in trials.iter().filter_map(|(_, trial)| trial.tokens) {
        usage.input_tokens += tokens.input;
        usage.output_tokens += tokens.output;
        usage.cache_creation_input_tokens += tokens.cache_creation;
        usage.cache_read_input_tokens += tokens.cache_read;
        usage.trials += 1;
    }
    (usage.trials > 0).then_some(usage)
}

/// Sums the cost of the trials that reported one.
fn cost(trials: &[(usize, Trial)]) -> Option<Cost> {
    let costs: Vec<f64> = trials.iter().filter_map(|(_, trial)| trial.cost).collect();
    (!costs.is_empty()).then(|| Cost {
        usd: costs.iter().sum(),
        trials: costs.len(),
    })
}

/// Writes the output of one trial to a new file `<name>-<n>.jsonl` in the directory, with the first
/// `n` that is free.
fn keep_stream(dir: &Path, name: &str, stream: &[u8]) -> std::result::Result<(), String> {
    for n in 1..=DEFAULT_MAX_TRIALS * 10 {
        let path = dir.join(format!("{name}-{n}.jsonl"));
        // Never through a link, and never over a file that is there.
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                return file
                    .write_all(stream)
                    .map_err(|e| format!("{}: {e}", path.display()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("{}: too many files of {name}", dir.display()))
}

fn query_report<'a>(
    query: &ProbeQuery,
    trials: impl Iterator<Item = &'a Trial>,
    threshold: f64,
) -> QueryReport {
    let mut report = QueryReport {
        query: query.query.clone(),
        should_trigger: query.should_trigger,
        ..QueryReport::default()
    };
    for trial in trials {
        match &trial.outcome {
            TrialOutcome::Triggered => report.triggers += 1,
            TrialOutcome::NotTriggered(NoTrigger::NoToolCall) => report.no_tool_call += 1,
            TrialOutcome::NotTriggered(NoTrigger::OtherToolFirst { tool, target }) => {
                *report.other_tools.entry(tool.clone()).or_default() += 1;
                if let Some(target) = target {
                    let targets = report.other_targets.entry(tool.clone()).or_default();
                    *targets.entry(target.clone()).or_default() += 1;
                }
            }
            TrialOutcome::TimedOut => report.timed_out += 1,
            TrialOutcome::Failed(_) => {
                report.failed += 1;
                report.errors.extend(trial.message.clone());
            }
        }
        report.runs += usize::from(trial.outcome.triggered().is_some());
    }
    report.errors.sort_unstable();
    report.errors.dedup();
    if report.runs > 0 {
        let rate = report.triggers as f64 / report.runs as f64;
        report.trigger_rate = Some(rate);
        report.pass = query
            .should_trigger
            .map(|should| should == (rate >= threshold));
    }
    report
}

fn warnings(props: &SkillProperties, install: &Install, trials: &[(usize, Trial)]) -> Vec<String> {
    let mut warnings: Vec<String> = install
        .too_large
        .iter()
        .map(|path| format!("not copied for the trials, over 1 MiB: {}", path.display()))
        .collect();

    let skills: BTreeSet<&String> = trials
        .iter()
        .filter_map(|(_, trial)| trial.session.skills.as_ref())
        .flatten()
        .collect();
    for skill in skills {
        // A skill of a plugin is called `<plugin>:<name>`, and only its plugin can be turned off.
        let what = if skill.rsplit(':').next() == Some(&props.name) {
            "the skill is also installed as"
        } else if *skill != install.name && install::same_start(skill, &install.name) {
            "another run has its copy of the skill in the same project,"
        } else {
            continue;
        };
        warnings.push(format!(
            "{what} '{skill}'; a call to that one counts as another skill, so the rates may be too \
             low"
        ));
    }

    let not_kept: BTreeSet<&String> = trials
        .iter()
        .filter_map(|(_, trial)| trial.stream_error.as_ref())
        .collect();
    for error in not_kept {
        warnings.push(format!("cannot keep the output of claude: {error}"));
    }

    let not_understood: usize = trials.iter().map(|(_, t)| t.not_understood).sum();
    if not_understood > 0 {
        warnings.push(format!(
            "{not_understood} lines of the output of claude were not understood"
        ));
    }
    warnings
}

/// Finds the `claude` program. Directories that are not absolute are skipped, so that a project
/// cannot bring its own.
fn find_claude(path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    // What npm installs on Windows is a batch file.
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|file| is_executable(file))
}

fn is_executable(file: &Path) -> bool {
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    #[cfg(unix)]
    let runs = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let runs = true;
    metadata.is_file() && runs
}

/// The output of `claude --version`.
fn version_output(program: &Path, cancel: Option<&AtomicBool>) -> Result<String> {
    let mut output = String::new();
    let cannot = |what: String| probe_error(format!("cannot run {}: {what}", program.display()));
    let end = process::run(
        Command::new(program)
            .arg("--version")
            .env_remove("CLAUDECODE"),
        Duration::from_secs(30),
        || cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)),
        |line| {
            output.push_str(&String::from_utf8_lossy(line));
            false
        },
    )
    .map_err(|e| cannot(e.to_string()))?;
    match end {
        process::End::Closed {
            status: Some(status),
            stderr,
        } if !status.success() => Err(cannot(format!("{status} {stderr}"))),
        process::End::Closed { .. } | process::End::Stopped => Ok(output),
        process::End::TimedOut => Err(cannot("no answer to --version".to_string())),
        process::End::Cancelled => Err(stopped_by_user()),
    }
}

fn stopped_by_user() -> AigentError {
    AigentError::ProbeStopped {
        message: "interrupted".to_string(),
    }
}

/// Locks a mutex. What it guards is whole even if a thread panicked while holding it.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Replaces control characters, such as line breaks, and those that change the direction of the text
/// by their escapes. Queries and messages come from files and other programs, and could otherwise
/// print lines that look like results.
#[must_use]
pub fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            c if c.is_control() => out.extend(c.escape_default()),
            '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                out.extend(c.escape_unicode());
            }
            c => out.push(c),
        }
    }
    out
}

/// Formats a report as text: a line for each query, then the totals.
#[must_use]
pub fn format_report(report: &ProbeReport) -> String {
    let mut out = String::new();
    for result in report.results.iter().chain(&report.undecided) {
        let status = match result.pass {
            Some(true) => "PASS",
            Some(false) => "FAIL",
            None if result.runs > 0 => "RATE",
            None => "UNDECIDED",
        };
        out.push_str(&format!(
            "[{status}] \"{}\" (triggered {}/{})\n",
            one_line(&result.query),
            result.triggers,
            result.runs
        ));
        if result.pass == Some(false) {
            let not = if result.should_trigger == Some(true) {
                ""
            } else {
                "not "
            };
            out.push_str(&format!("      → expected the skill {not}to trigger\n"));
        }
        for detail in details(result) {
            out.push_str(&format!("      → {detail}\n"));
        }
    }
    let summary = &report.summary;
    out.push_str(&format!(
        "\n{} passed, {} failed, {} undecided, {} total\n{}\n",
        summary.passed,
        summary.failed,
        summary.undecided,
        summary.total + summary.undecided,
        measured_with(report),
    ));
    for line in spent(report) {
        out.push_str(&format!("{line}\n"));
    }
    if summary.undecided > 0 {
        let why = if report.incomplete {
            "no trial was decided before the run stopped"
        } else {
            "every trial failed or timed out"
        };
        out.push_str(&format!(
            "{} undecided: {why}, so these queries neither pass nor fail\n",
            summary.undecided
        ));
    }
    if let Some(stopped) = incomplete(report) {
        out.push_str(&format!("{stopped}\n"));
    }
    out
}

/// Formats the report of a single query without an expectation, as `aigent probe` shows it.
#[must_use]
pub fn format_rate(report: &ProbeReport) -> String {
    let mut out = format!(
        "Skill:        {}\nDescription:  {}\n",
        one_line(&report.skill_name),
        one_line(&report.description)
    );
    for result in report.results.iter().chain(&report.undecided) {
        let rate = match result.trigger_rate {
            Some(rate) => format!(
                "{rate:.2} (the model called the skill in {} of {} trials)",
                result.triggers, result.runs
            ),
            None if report.incomplete => {
                "unknown: no trial was decided before the run stopped".to_string()
            }
            None => "unknown: every trial failed or timed out".to_string(),
        };
        out.push_str(&format!(
            "Query:        \"{}\"\n\nTrigger rate: {rate}\n",
            one_line(&result.query)
        ));
        for detail in details(result) {
            out.push_str(&format!("              {detail}\n"));
        }
    }
    out.push_str(&format!("Measured:     {}\n", measured_with(report)));
    for line in spent(report) {
        out.push_str(&format!("              {line}\n"));
    }
    if let Some(stopped) = incomplete(report) {
        out.push_str(&format!("{stopped}\n"));
    }
    out
}

/// The line that says that a report does not have all its trials, and why.
fn incomplete(report: &ProbeReport) -> Option<String> {
    let why = report.stopped.as_deref().unwrap_or("stopped");
    report.incomplete.then(|| {
        one_line(&format!(
            "INCOMPLETE: {why}. The rates are those of the {} trials that finished.",
            report.trials.finished
        ))
    })
}

/// What `claude` reported as tokens and cost, a line each, and nothing where it reported none.
fn spent(report: &ProbeReport) -> Vec<String> {
    let of = |trials: usize| format!("claude reported for {trials} of {}", report.trials.finished);
    let mut lines = Vec::new();
    if let Some(usage) = &report.usage {
        lines.push(format!(
            "tokens: {} input, {} cache write, {} cache read, {} output ({} trials, up to their \
             decision)",
            usage.input_tokens,
            usage.cache_creation_input_tokens,
            usage.cache_read_input_tokens,
            usage.output_tokens,
            of(usage.trials),
        ));
    }
    if let Some(cost) = &report.cost {
        // `claude` gives the cost when it finishes, and most trials are ended before that.
        let rest = if cost.trials < report.trials.finished {
            "; the others were ended before claude gave one"
        } else {
            ""
        };
        lines.push(format!(
            "cost: ${:.4} ({} trials{rest})",
            cost.usd,
            of(cost.trials),
        ));
    }
    lines
}

/// What happened in the trials that did not trigger.
fn details(result: &QueryReport) -> Vec<String> {
    let mut details = Vec::new();
    if !result.other_tools.is_empty() {
        let mut tools = Vec::new();
        for (tool, n) in &result.other_tools {
            // Each skill or file by its name, and what is left of the tool's trials without one.
            let targets = result.other_targets.get(tool);
            let mut unnamed = *n;
            for (target, n) in targets.into_iter().flatten() {
                tools.push(format!("{} '{}' ({n})", one_line(tool), one_line(target)));
                unnamed = unnamed.saturating_sub(*n);
            }
            if unnamed > 0 {
                tools.push(format!("{} ({unnamed})", one_line(tool)));
            }
        }
        details.push(format!("first tool instead: {}", tools.join(", ")));
    }
    if result.no_tool_call > 0 {
        details.push(format!("answered without a tool: {}", result.no_tool_call));
    }
    if result.timed_out > 0 {
        details.push(format!("timed out: {}", result.timed_out));
    }
    if result.failed > 0 {
        let errors = one_line(&result.errors.join("; "));
        details.push(format!("failed: {} ({errors})", result.failed));
    }
    details
}

fn measured_with(report: &ProbeReport) -> String {
    let model = report.model.as_deref().unwrap_or("unknown model");
    one_line(&format!("{model}, claude {}", report.claude_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_elsewhere_stays_on_its_line() {
        assert_eq!(
            one_line("Plan a trip – in “Łódź” 👩‍💻"),
            "Plan a trip – in “Łódź” 👩‍💻"
        );
        assert_eq!(
            one_line("a\r\n[PASS] \"b\"\t\u{1b}[2K\u{202e}"),
            "a\\r\\n[PASS] \"b\"\\t\\u{1b}[2K\\u{202e}"
        );
    }

    #[test]
    fn only_a_query_that_starts_with_a_slash_is_refused() {
        let queries = |texts: &[&str]| -> Vec<ProbeQuery> {
            let query = |text: &&str| ProbeQuery {
                query: text.to_string(),
                should_trigger: None,
            };
            texts.iter().map(query).collect()
        };
        let fine = ["", "a/b", "and/or", "what does /clear do?", "-/x", "\\/x"];
        assert!(check_queries(&queries(&fine)).is_ok());
        for command in ["/", "/clear", "/config a=b", "//x", " /x", "\u{a0}\t\r\n/x"] {
            let error = check_queries(&queries(&["fine", command])).unwrap_err();
            assert!(error.to_string().starts_with("query 2 starts"), "{error}");
        }
        let long = format!("\n/x {}", "ü".repeat(100));
        let error = check_queries(&queries(&[&long])).unwrap_err().to_string();
        let shown = format!(": \"/x {}…\"", "ü".repeat(SHOWN_QUERY - 3));
        assert!(error.ends_with(&shown), "{error}");
    }

    #[test]
    fn claude_is_taken_only_from_absolute_directories() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "claude.cmd"
        } else {
            "claude"
        };
        let file = dir.path().join(name);
        std::fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let search = |dirs: &[&Path]| find_claude(Some(&std::env::join_paths(dirs).unwrap()));
            assert_eq!(search(&[dir.path()]), None, "not executable");
            std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
        }
        let search = |dirs: &[&Path]| find_claude(Some(&std::env::join_paths(dirs).unwrap()));
        assert_eq!(search(&[Path::new(""), dir.path()]), Some(file));
        assert_eq!(search(&[Path::new(""), Path::new(".")]), None);
        assert_eq!(find_claude(None), None);
    }
}
