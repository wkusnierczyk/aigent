use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

use aigent::builder::template::SkillTemplate;
use aigent::diagnostics::ValidationTarget;

mod build;
mod check;
mod doc;
mod engine;
mod format;
mod init;
mod new;
mod probe;
mod prompt;
mod properties;
mod score;
mod test;
mod upgrade;
mod validate;
mod validate_plugin;
#[cfg(feature = "watch")]
mod watch;

#[derive(Parser)]
#[command(
    name = "aigent",
    version,
    about = "AI agent skill builder and validator"
)]
pub struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Show project information
    #[arg(long)]
    about: bool,

    /// Never use the configured LLM provider (an API key or OLLAMA_HOST); give the deterministic result. Goes before the subcommand
    #[arg(long)]
    no_llm: bool,
}

/// Output format for validation results.
#[derive(Debug, Clone, Copy, ValueEnum, Default)]
enum Format {
    /// Human-readable text output (default)
    #[default]
    Text,
    /// JSON array of diagnostic objects
    Json,
}

/// Validation target profile for controlling known-field detection.
#[derive(Debug, Clone, Copy, ValueEnum, Default)]
enum Target {
    /// Anthropic specification fields only (default)
    #[default]
    Standard,
    /// Specification fields plus Claude Code extension fields
    ClaudeCode,
    /// No unknown-field warnings (all fields accepted)
    Permissive,
}

impl From<Target> for ValidationTarget {
    fn from(t: Target) -> Self {
        match t {
            Target::Standard => ValidationTarget::Standard,
            Target::ClaudeCode => ValidationTarget::ClaudeCode,
            Target::Permissive => ValidationTarget::Permissive,
        }
    }
}

/// Output format for prompt generation.
#[derive(Debug, Clone, Copy, ValueEnum, Default)]
enum PromptOutputFormat {
    /// XML format (default, matches Anthropic spec)
    #[default]
    Xml,
    /// JSON array
    Json,
    /// YAML document
    Yaml,
    /// Markdown document
    Markdown,
}

impl From<PromptOutputFormat> for aigent::prompt::PromptFormat {
    fn from(f: PromptOutputFormat) -> Self {
        match f {
            PromptOutputFormat::Xml => aigent::prompt::PromptFormat::Xml,
            PromptOutputFormat::Json => aigent::prompt::PromptFormat::Json,
            PromptOutputFormat::Yaml => aigent::prompt::PromptFormat::Yaml,
            PromptOutputFormat::Markdown => aigent::prompt::PromptFormat::Markdown,
        }
    }
}

#[derive(Subcommand)]
#[command(next_display_order = None)]
enum Commands {
    /// Validate skill directories (spec conformance)
    Validate {
        /// Paths to skill directories or SKILL.md files [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        /// Validation target profile
        #[arg(long, value_enum, default_value_t = Target::Standard)]
        target: Target,
        /// Run directory structure checks
        #[arg(long)]
        structure: bool,
        /// Check the eval cases under evals/ (the `claude plugin eval` layout)
        #[arg(long)]
        evals: bool,
        /// Discover skills recursively
        #[arg(long)]
        recursive: bool,
        /// Apply automatic fixes for fixable issues (with --evals, also in eval cases)
        #[arg(long)]
        apply_fixes: bool,
        /// Watch for changes and re-validate (requires 'watch' feature)
        #[arg(long)]
        watch: bool,
    },
    /// Run validate + semantic quality checks (superset of validate)
    #[command(alias = "lint")]
    Check {
        /// Paths to skill directories or SKILL.md files [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        /// Validation target profile
        #[arg(long, value_enum, default_value_t = Target::Standard)]
        target: Target,
        /// Skip spec conformance checks (semantic quality only)
        #[arg(long)]
        no_validate: bool,
        /// Run directory structure checks
        #[arg(long)]
        structure: bool,
        /// Discover skills recursively
        #[arg(long)]
        recursive: bool,
        /// Apply automatic fixes for fixable issues, also in eval cases
        #[arg(long)]
        apply_fixes: bool,
    },
    /// Read skill properties as JSON
    #[command(alias = "read-properties")]
    Properties {
        /// Path to skill directory or SKILL.md file [default: .]
        #[arg(name = "skill-dir", default_value = ".")]
        skill_dir: PathBuf,
    },
    /// Generate prompt from skill directories
    #[command(alias = "to-prompt")]
    Prompt {
        /// Paths to skill directories [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = PromptOutputFormat::Xml)]
        format: PromptOutputFormat,
        /// Show estimated token budget
        #[arg(long)]
        budget: bool,
        /// Write output to file instead of stdout (exit 0 = unchanged, 1 = changed)
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Create a new skill from a natural language description
    #[command(alias = "create")]
    New {
        /// What the skill should do
        purpose: String,
        /// Override the derived skill name
        #[arg(long)]
        name: Option<String>,
        /// Output directory
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Moved: `--no-llm` is now a global option (`aigent --no-llm new ...`)
        #[arg(long = "no-llm", hide = true)]
        moved_no_llm: bool,
        /// Interactive mode with step-by-step confirmation
        #[arg(long, short = 'i')]
        interactive: bool,
        /// Skip scaffolding of examples/ and scripts/ directories
        #[arg(long)]
        minimal: bool,
    },
    /// Score a skill against best-practices checklist
    Score {
        /// Path to skill directory or SKILL.md file [default: .]
        #[arg(name = "skill-dir", default_value = ".")]
        skill_dir: PathBuf,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// Generate a markdown skill catalog
    Doc {
        /// Paths to skill directories [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Write output to file instead of stdout
        #[arg(long)]
        output: Option<PathBuf>,
        /// Discover skills recursively
        #[arg(long)]
        recursive: bool,
    },
    /// Measure the lexical match between a skill and a sample query, or ask Claude (--engine claude)
    Probe {
        /// Paths to skill directories or SKILL.md files [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Sample user query to measure the lexical match against
        #[arg(long, short)]
        query: String,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        #[command(flatten)]
        engine: engine::EngineArgs,
    },
    /// Assemble skills into a Claude Code plugin
    Build {
        /// Paths to skill directories [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Output directory for the assembled plugin
        #[arg(long, default_value = "./dist")]
        output: PathBuf,
        /// Override plugin name
        #[arg(long)]
        name: Option<String>,
        /// Run validation on assembled skills
        #[arg(long)]
        validate: bool,
    },
    /// Run fixture-based test suite from tests.yml
    Test {
        /// Paths to skill directories [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        /// Discover skills recursively
        #[arg(long)]
        recursive: bool,
        #[command(flatten)]
        mode: test::Mode,
        #[command(flatten)]
        engine: engine::EngineArgs,
        /// With --generate, draft trigger and near-miss queries with an LLM
        #[arg(long, requires = "generate")]
        llm: bool,
        /// Let --export overwrite an existing file
        #[arg(long, requires = "export")]
        force: bool,
    },
    /// Check a skill for upgrade opportunities
    Upgrade {
        /// Path to skill directory or SKILL.md file [default: .]
        #[arg(name = "skill-dir", default_value = ".")]
        skill_dir: PathBuf,
        /// Apply automatic upgrades (fix-kind suggestions only)
        #[arg(long)]
        apply: bool,
        /// Preview suggestions without modifying files (default behavior)
        #[arg(long, conflicts_with = "apply")]
        dry_run: bool,
        /// Run validate + lint before upgrade (with --apply, also fix errors first)
        #[arg(long)]
        full: bool,
        /// Also ask the configured LLM provider for suggestions (rules U004 to U007); sends it the text of SKILL.md
        #[arg(long)]
        llm: bool,
        /// Check and apply only these rules (comma-separated codes) [default: all]
        #[arg(
            long,
            value_enum,
            value_delimiter = ',',
            value_name = "CODES",
            ignore_case = true
        )]
        rules: Vec<upgrade::Rule>,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// Format SKILL.md files (canonical key order, clean whitespace)
    #[command(alias = "fmt")]
    Format {
        /// Paths to skill directories or SKILL.md files [default: .]
        #[arg(default_value = ".")]
        skill_dirs: Vec<PathBuf>,
        /// Check formatting without modifying files (exit 1 if unformatted)
        #[arg(long)]
        check: bool,
        /// Discover skills recursively
        #[arg(long)]
        recursive: bool,
    },
    /// Validate a Claude Code plugin directory
    ValidatePlugin {
        /// Path to plugin root directory [default: .]
        #[arg(name = "plugin-dir", default_value = ".")]
        plugin_dir: PathBuf,
        /// Output format
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// Initialize a skill directory with a template SKILL.md
    Init {
        /// Target directory
        dir: Option<PathBuf>,
        /// Template variant for skill structure
        #[arg(long, value_enum, default_value_t = SkillTemplate::Minimal)]
        template: SkillTemplate,
        /// Skip scaffolding of examples/ and scripts/ directories
        #[arg(long)]
        minimal: bool,
    },
}

pub fn run(cli: Cli) {
    if cli.about {
        print_about();
        return;
    }

    match cli.command {
        Some(Commands::Validate {
            skill_dirs,
            format,
            target,
            structure,
            evals,
            recursive,
            apply_fixes,
            watch,
        }) => validate::run(
            skill_dirs,
            format,
            target,
            structure,
            evals,
            recursive,
            apply_fixes,
            watch,
        ),
        Some(Commands::Check {
            skill_dirs,
            format,
            target,
            no_validate,
            structure,
            recursive,
            apply_fixes,
        }) => check::run(
            skill_dirs,
            format,
            target,
            no_validate,
            structure,
            recursive,
            apply_fixes,
        ),
        Some(Commands::Properties { skill_dir }) => properties::run(skill_dir),
        Some(Commands::Prompt {
            skill_dirs,
            format,
            budget,
            output,
        }) => prompt::run(skill_dirs, format, budget, output),
        Some(Commands::Score { skill_dir, format }) => score::run(skill_dir, format),
        Some(Commands::New {
            purpose,
            name,
            dir,
            moved_no_llm,
            interactive,
            minimal,
        }) => {
            if moved_no_llm {
                eprintln!(
                    "aigent new: --no-llm is a global option now and goes before the subcommand: \
                     `aigent --no-llm new ...`"
                );
                std::process::exit(2);
            }
            new::run(purpose, name, dir, cli.no_llm, interactive, minimal)
        }
        Some(Commands::Doc {
            skill_dirs,
            output,
            recursive,
        }) => doc::run(skill_dirs, output, recursive),
        Some(Commands::Probe {
            skill_dirs,
            query,
            format,
            engine,
        }) => probe::run(skill_dirs, query, format, &engine),
        Some(Commands::Build {
            skill_dirs,
            output,
            name,
            validate,
        }) => build::run(skill_dirs, output, name, validate),
        Some(Commands::Test {
            skill_dirs,
            format,
            recursive,
            mode,
            engine,
            llm,
            force,
        }) => {
            if llm && cli.no_llm {
                eprintln!("aigent test: --llm and --no-llm contradict each other; use one");
                std::process::exit(1);
            }
            test::run(skill_dirs, format, recursive, mode, &engine, llm, force)
        }
        Some(Commands::Upgrade {
            skill_dir,
            apply,
            dry_run,
            full,
            llm,
            rules,
            format,
        }) => {
            if llm && cli.no_llm {
                eprintln!("aigent upgrade: --llm and --no-llm contradict each other; use one");
                std::process::exit(1);
            }
            upgrade::run(skill_dir, apply, dry_run, full, llm, &rules, format)
        }
        Some(Commands::Format {
            skill_dirs,
            check,
            recursive,
        }) => format::run(skill_dirs, check, recursive),
        Some(Commands::ValidatePlugin { plugin_dir, format }) => {
            validate_plugin::run(plugin_dir, format)
        }
        Some(Commands::Init {
            dir,
            template,
            minimal,
        }) => init::run(dir, template, minimal),
        None => {
            eprintln!("Usage: aigent <command> [args]");
            eprintln!("Run `aigent --help` for details.");
            std::process::exit(1);
        }
    }
}

fn print_about() {
    println!(
        "aigent: Rust AI Agent Skills Tool\n\
         ├─ version:    {}\n\
         ├─ author:     {}\n\
         ├─ developer:  mailto:waclaw.kusnierczyk@gmail.com\n\
         ├─ source:     {}\n\
         └─ licence:    {} https://www.apache.org/licenses/LICENSE-2.0",
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_AUTHORS"),
        env!("CARGO_PKG_REPOSITORY"),
        env!("CARGO_PKG_LICENSE"),
    );
}

/// The provider for a command's `--llm`; exits when none is configured.
fn require_llm_provider(command: &str) -> Box<dyn aigent::llm::LlmProvider> {
    aigent::llm::detect_provider().unwrap_or_else(|| {
        eprintln!(
            "aigent {command}: --llm needs an LLM provider; set ANTHROPIC_API_KEY, \
             OPENAI_API_KEY, GOOGLE_API_KEY or OLLAMA_HOST (nothing was written)"
        );
        std::process::exit(1);
    })
}

/// A path for a line of text output. A folder or file name may hold any character, also the
/// control characters that move the cursor or clear the screen: they are shown as escapes.
pub(crate) fn shown(path: impl AsRef<std::path::Path>) -> String {
    aigent::probe::one_line(&path.as_ref().display().to_string())
}

/// A message for one line of text output. Messages quote the files they are about and the replies
/// of models, so control characters are shown as escapes.
pub(crate) fn line(message: impl std::fmt::Display) -> String {
    aigent::probe::one_line(&message.to_string())
}

/// Text of several lines, such as a diff, for text output: only line breaks and tabs stay.
pub(crate) fn lines(text: impl std::fmt::Display) -> String {
    aigent::diagnostics::escape_lines(&text.to_string())
}

/// An error for text output. A list of validation problems has a line for each, and each is
/// escaped by itself; every other error is one line.
pub(crate) fn error(e: &aigent::AigentError) -> String {
    match e {
        aigent::AigentError::Validation { .. } => e.to_string(),
        _ => line(e),
    }
}

/// If path points to a SKILL.md file, resolve to its parent directory.
///
/// The parent of a bare `SKILL.md` is the empty path, which names no folder: it
/// is the current folder, `.`.
pub(crate) fn resolve_skill_dir(path: &std::path::Path) -> PathBuf {
    if path.is_file() {
        match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        }
    } else {
        path.to_path_buf()
    }
}

/// Resolve a list of input paths into skill directories, collecting discovery warnings.
///
/// When `recursive` is true, discovers skills under each path recursively.
/// File paths (e.g., `path/to/SKILL.md`) are resolved to their parent
/// directory before recursive discovery.
/// When false, treats each path as a direct skill directory (resolving
/// SKILL.md file paths to their parent).
///
/// A folder that is named twice, or found under two of the paths, is listed once,
/// as it was first given. Folders are compared by their resolved paths.
fn resolve_dirs(
    paths: &[PathBuf],
    recursive: bool,
) -> (Vec<PathBuf>, Vec<aigent::DiscoveryWarning>) {
    let mut dirs = Vec::new();
    let mut warnings = Vec::new();
    for path in paths {
        if recursive {
            // If the user passes a SKILL.md file path, resolve to its parent
            // before running recursive discovery.
            let resolved = resolve_skill_dir(path);
            let (found, warns) = aigent::discover_skills_verbose(&resolved);
            dirs.extend(found);
            warnings.extend(warns);
        } else {
            dirs.push(resolve_skill_dir(path));
        }
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(identity(dir)));
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert((identity(&w.path), w.message.clone())));
    (dirs, warnings)
}

/// What tells two spellings of one folder apart from two folders: the resolved
/// path, or the absolute one for a path that does not exist.
fn identity(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// The cross-skill conflict checks (C001 to C003) for the skills of one run; nothing
/// for a single skill. Skills that cannot be read are reported on stderr.
fn conflict_diagnostics(dirs: &[PathBuf]) -> Vec<aigent::Diagnostic> {
    if dirs.len() < 2 {
        return Vec::new();
    }
    let dirs: Vec<&std::path::Path> = dirs.iter().map(|p| p.as_path()).collect();
    let (entries, warnings) = aigent::collect_skills_verbose(&dirs);
    for w in &warnings {
        eprintln!("warning: {}: {}", shown(&w.path), line(&w.message));
    }
    aigent::detect_conflicts(&entries)
}

/// Prints the result of `validate` or `check` when there is no skill to look at:
/// the reason on stderr and, for `--format json`, an empty list on stdout, so that
/// a program reading the output always gets JSON.
fn no_skills(command: &str, recursive: bool, format: Format) {
    if recursive {
        eprintln!("No SKILL.md files found under the specified path(s).");
    } else {
        eprintln!("Usage: aigent {command} <skill-dir> [<skill-dir>...]");
    }
    if matches!(format, Format::Json) {
        println!("[]");
    }
}

/// Fix the eval cases of a skill (`--apply-fixes`), and report each change on stderr:
/// some of them add files.
fn fix_eval_cases(dir: &std::path::Path) {
    let fixes = aigent::fix_cases(dir);
    if !fixes.applied.is_empty() {
        let count = fixes.applied.len();
        eprintln!("Applied {count} fix(es) to eval cases in {}:", shown(dir));
        for fix in &fixes.applied {
            eprintln!("  {fix}", fix = line(fix));
        }
    }
    if let Some(reason) = &fixes.skipped {
        eprintln!("note: {reason}", reason = line(reason));
    }
    for failure in &fixes.failed {
        eprintln!(
            "warning: could not apply a fix: {failure}",
            failure = line(failure)
        );
    }
}
