//! The `--engine` option of `probe` and `test`, and the run with `--engine claude`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use aigent::probe::{
    catch_interrupt, check_skill, ClaudeOptions, ClaudeProbe, ProbeQuery, ProbeReport,
};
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
    #[arg(long, value_name = "RATE")]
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
        options.model = self.model.clone();
        options.project = self.in_project.clone();
        Some(options)
    }
}

/// Ends the program the way clap does for a wrong command line.
pub(crate) fn usage_error(message: &str) -> ! {
    let kind = clap::error::ErrorKind::ArgumentConflict;
    super::Cli::command().error(kind, message).exit()
}

/// Probes each skill with its queries and passes the reports to `show`. Returns whether every
/// query was decided and nothing else went wrong.
pub(crate) fn run(
    command: &str,
    mut options: ClaudeOptions,
    skills: Vec<(PathBuf, Vec<ProbeQuery>)>,
    eval_set: Option<&Path>,
    mut show: impl FnMut(ProbeReport, &Path),
) -> bool {
    let mut ok = true;
    // Before anything is paid for
    let (skills, unusable): (Vec<_>, Vec<_>) = skills
        .into_iter()
        .map(|(dir, queries)| (check_skill(&dir), dir, queries))
        .partition(|(checked, ..)| checked.is_ok());
    for (checked, dir, _) in unusable {
        if let Err(e) = checked {
            eprintln!("{command}: {}: {e}", dir.display());
            ok = false;
        }
    }
    let queries: usize = skills.iter().map(|(.., queries)| queries.len()).sum();
    if queries == 0 {
        if ok {
            eprintln!("{command}: no queries to run");
        }
        return false;
    }
    let interrupted = catch_interrupt();
    options.cancel = Some(interrupted);
    let (runs, model) = (options.runs, options.model.clone());
    let probe = match ClaudeProbe::new(options) {
        Ok(probe) => probe,
        Err(e) => {
            eprintln!("{command}: {e}");
            exit_if(interrupted);
            return false;
        }
    };
    if let Some(warning) = probe.version_warning() {
        eprintln!("warning: {warning}");
    }
    eprintln!(
        "{command}: {} model calls (queries: {queries}, runs of each: {runs}) with {}, through \
         claude {}. They use your Claude plan or API credit.",
        probe.calls(queries),
        model.as_deref().unwrap_or("your default model"),
        probe.version(),
    );

    for (_, dir, queries) in &skills {
        match probe.run(dir, queries, eval_set) {
            Ok(report) => {
                for warning in &report.warnings {
                    eprintln!("warning: {warning}");
                }
                if report.summary.undecided > 0 {
                    eprintln!(
                        "{command}: {} of {} queries have no result, because every trial failed or \
                         timed out",
                        report.summary.undecided,
                        queries.len()
                    );
                    ok = false;
                }
                show(report, dir);
            }
            Err(e) => {
                eprintln!("{command}: {}: {e}", dir.display());
                ok = false;
                exit_if(interrupted);
                // The other skills would meet the same problem, each at a cost.
                break;
            }
        }
    }
    ok
}

/// Ends the program with the exit code of a command that was stopped with Ctrl-C.
fn exit_if(interrupted: &AtomicBool) {
    if interrupted.load(Ordering::SeqCst) {
        std::process::exit(130);
    }
}
