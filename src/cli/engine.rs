//! The `--engine` option of `probe` and `test`, and the run with `--engine claude`.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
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

/// Probes each skill with its queries and passes each report to `show` as soon as it is there, so
/// that what has been paid for is not lost if a later skill fails. Returns the exit code: 0 if every
/// query was decided and nothing else went wrong.
pub(crate) fn run(
    command: &str,
    mut options: ClaudeOptions,
    skills: Vec<(PathBuf, Vec<ProbeQuery>)>,
    eval_set: Option<&Path>,
    mut show: impl FnMut(ProbeReport, &Path),
) -> i32 {
    let mut code = 0;
    let error = |dir: &Path, e: &AigentError| {
        eprintln!("{command}: {}: {}", dir.display(), one_line(&e.to_string()));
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
        match probe.run(&dir, &queries, eval_set) {
            Ok(report) => {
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
                    let rest: Vec<String> = skills
                        .map(|(_, dir, _)| dir.display().to_string())
                        .collect();
                    if !rest.is_empty() {
                        eprintln!("{command}: not run: {}", rest.join(", "));
                    }
                    break;
                }
            }
        }
    }
    code
}
