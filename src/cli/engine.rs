//! The `--engine` option of `probe` and `test`, and the run with `--engine claude`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use aigent::probe::{
    catch_interrupt, check_queries, check_skill, one_line, ClaudeOptions, ClaudeProbe, ProbeQuery,
    ProbeReport,
};
use aigent::AigentError;
use clap::{CommandFactory, ValueEnum};

/// How queries are judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Engine {
    /// Compares words; free, and always gives the same result
    Lexical,
    /// Asks Claude; costs money or plan usage, and varies between runs
    Claude,
}

/// Options that choose and set up the engine. The model-backed one is chosen only by the flag: no
/// default, configuration file or environment variable may do that, because it costs money.
#[derive(clap::Args)]
pub(crate) struct EngineArgs {
    /// How to judge the queries
    #[arg(long, value_enum, default_value_t = Engine::Lexical)]
    engine: Engine,
    /// With --engine claude: how often to ask each query [default: 3]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    runs: Option<u32>,
    /// With --engine claude: trigger rate from which a query counts as triggering [default: 0.5]
    #[arg(long, value_name = "RATE", value_parser = parse_threshold)]
    threshold: Option<f64>,
    /// With --engine claude: how many trials to run at the same time [default: 4]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    workers: Option<u32>,
    /// With --engine claude: model ID or alias [default: the one set in Claude Code]
    #[arg(long, value_name = "MODEL")]
    model: Option<String>,
    /// With --engine claude: time limit of one trial [default: 60]
    #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u32).range(1..))]
    timeout: Option<u32>,
    /// With --engine claude: most trials that a run may have [default: 1000]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    max_trials: Option<u32>,
    /// With --engine claude: keep the output of claude in this directory, a file for each trial
    #[arg(long, value_name = "DIR")]
    keep_streams: Option<PathBuf>,
    /// With --engine claude: run in this project, next to its other skills [default: a temporary directory]
    #[arg(long, value_name = "DIR")]
    in_project: Option<PathBuf>,
}

impl EngineArgs {
    /// The options of the model-backed engine, or `None` if it was not asked for.
    pub(crate) fn claude_options(&self) -> Option<ClaudeOptions> {
        if self.engine == Engine::Lexical {
            let given = [
                ("--runs", self.runs.is_some()),
                ("--threshold", self.threshold.is_some()),
                ("--workers", self.workers.is_some()),
                ("--model", self.model.is_some()),
                ("--timeout", self.timeout.is_some()),
                ("--max-trials", self.max_trials.is_some()),
                ("--keep-streams", self.keep_streams.is_some()),
                ("--in-project", self.in_project.is_some()),
            ];
            if let Some((flag, _)) = given.iter().find(|(_, given)| *given) {
                usage_error(&format!("{flag} needs --engine claude"));
            }
            return None;
        }
        let mut options = ClaudeOptions::default();
        if let Some(runs) = self.runs {
            options.runs = runs as usize;
        }
        if let Some(threshold) = self.threshold {
            options.threshold = threshold;
        }
        if let Some(workers) = self.workers {
            options.workers = workers as usize;
        }
        if let Some(timeout) = self.timeout {
            options.timeout = Duration::from_secs(timeout.into());
        }
        if let Some(max_trials) = self.max_trials {
            options.max_trials = max_trials as usize;
        }
        options.model = self.model.clone();
        options.project = self.in_project.clone();
        options.keep_streams = self.keep_streams.clone();
        Some(options)
    }
}

fn parse_threshold(text: &str) -> Result<f64, String> {
    match text.parse() {
        Ok(rate) if rate > 0.0 && rate <= 1.0 => Ok(rate),
        _ => Err("not a number above 0 and up to 1".to_string()),
    }
}

/// Ends the program the way clap does for a wrong command line.
pub(crate) fn usage_error(message: &str) -> ! {
    let kind = clap::error::ErrorKind::ArgumentConflict;
    super::Cli::command().error(kind, message).exit()
}

/// Exit code of a run in which something has failed
const FAILED: i32 = 1;
/// Exit code of a run that was stopped with Ctrl-C
const INTERRUPTED: i32 = 130;

/// The name of the command, the number of trials of the whole run, and the number that finished
/// for the skills before the one that is running: for [`progress`], which cannot hold them itself.
static COMMAND: OnceLock<&'static str> = OnceLock::new();
static PLANNED: AtomicUsize = AtomicUsize::new(0);
static BEFORE: AtomicUsize = AtomicUsize::new(0);

/// Says on standard error how far the run is, after each trial. A run can take long, and what it
/// prints last shows how far it came if something ends it.
fn progress(finished: usize, _of_this_skill: usize) {
    let command = COMMAND.get().copied().unwrap_or("aigent");
    let finished = BEFORE.load(Ordering::SeqCst) + finished;
    let planned = PLANNED.load(Ordering::SeqCst);
    // Trials are running and paid for: a standard error that nobody reads any more must neither
    // stop them nor bring the thread of a trial down.
    let _ = writeln!(std::io::stderr(), "{command}: {finished}/{planned} trials");
}

/// Probes each skill with its queries and passes each report to `show` as soon as it is there, so
/// that what has been paid for is not lost if a later skill fails or the run is stopped. Returns
/// the exit code: 0 if every query was decided and nothing else went wrong.
pub(crate) fn run(
    command: &'static str,
    mut options: ClaudeOptions,
    skills: Vec<(PathBuf, Vec<ProbeQuery>)>,
    eval_set: Option<&Path>,
    mut show: impl FnMut(ProbeReport, &Path),
) -> i32 {
    let mut code = 0;
    let error = |dir: &Path, e: &AigentError| {
        eprintln!(
            "{command}: {}: {}",
            super::shown(dir),
            one_line(&e.to_string())
        );
        FAILED
    };
    // Before anything is paid for
    let (skills, unusable): (Vec<_>, Vec<_>) = skills
        .into_iter()
        .map(|(dir, queries)| {
            let checked = check_skill(&dir).and_then(|()| check_queries(&queries));
            (checked, dir, queries)
        })
        .partition(|(checked, ..)| checked.is_ok());
    for (checked, dir, _) in unusable {
        if let Err(e) = checked {
            code = error(&dir, &e);
        }
    }
    let queries: usize = skills.iter().map(|(.., queries)| queries.len()).sum();
    if queries == 0 {
        if code == 0 {
            eprintln!("{command}: no queries to run");
        }
        return FAILED;
    }
    // The files with the queries decide this number, and they may be somebody else's.
    let (trials, limit) = (queries.saturating_mul(options.runs), options.max_trials);
    if trials > limit {
        eprintln!(
            "{command}: {trials} trials (queries: {queries}, runs of each: {}) are more than the \
             limit of {limit}. Each is at least one model call on your Claude plan or API credit. \
             To run them, pass --max-trials {trials}.",
            options.runs
        );
        return FAILED;
    }
    let interrupted = catch_interrupt();
    let failed = || match interrupted.load(Ordering::SeqCst) {
        true => INTERRUPTED,
        false => FAILED,
    };
    options.cancel = Some(interrupted);
    let _ = COMMAND.set(command);
    PLANNED.store(trials, Ordering::SeqCst);
    BEFORE.store(0, Ordering::SeqCst);
    options.progress = Some(progress);
    let (runs, model) = (options.runs, options.model.clone());
    let probe = match ClaudeProbe::new(options) {
        Ok(probe) => probe,
        Err(e) => {
            eprintln!("{command}: {}", one_line(&e.to_string()));
            return failed();
        }
    };
    let warn = |warnings: &[String]| {
        for warning in warnings {
            eprintln!("warning: {}", one_line(warning));
        }
    };
    warn(probe.warnings());
    eprintln!(
        "{command}: {} trials (queries: {queries}, runs of each: {runs}), each at least one model \
         call, with {}, through claude {}. They use your Claude plan or API credit.",
        probe.trials(queries),
        model.as_deref().unwrap_or("your default model"),
        probe.version(),
    );

    let mut skills = skills.into_iter();
    while let Some((_, dir, queries)) = skills.next() {
        let not_run = |skills: std::vec::IntoIter<(_, PathBuf, _)>| {
            let rest: Vec<String> = skills.map(|(_, dir, _)| super::shown(dir)).collect();
            if !rest.is_empty() {
                eprintln!("{command}: not run: {}", rest.join(", "));
            }
        };
        match probe.run(&dir, &queries, eval_set) {
            // Stopped, but with trials that were decided and paid for
            Ok(report) if report.incomplete => {
                warn(&report.warnings);
                let why = report.stopped.as_deref().unwrap_or("stopped");
                eprintln!(
                    "{command}: {}: {}; the report has the {} trials that finished",
                    super::shown(&dir),
                    one_line(why),
                    report.trials.finished
                );
                code = failed();
                show(report, &dir);
                not_run(skills);
                break;
            }
            Ok(report) => {
                BEFORE.fetch_add(report.trials.finished, Ordering::SeqCst);
                warn(&report.warnings);
                if report.summary.undecided > 0 {
                    eprintln!(
                        "{command}: {} of {} queries have no result, because every trial failed or \
                         timed out",
                        report.summary.undecided,
                        queries.len()
                    );
                    code = FAILED;
                }
                show(report, &dir);
            }
            Err(e) => {
                error(&dir, &e);
                code = failed();
                if matches!(e, AigentError::ProbeStopped { .. }) {
                    not_run(skills);
                    break;
                }
            }
        }
    }
    code
}
