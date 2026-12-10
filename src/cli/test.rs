use std::path::{Path, PathBuf};

/// What `aigent test` does instead of running `tests.yml` (at most one).
#[derive(clap::Args)]
#[group(multiple = false)]
pub(crate) struct Mode {
    /// Generate a starter tests.yml for skills that lack one
    #[arg(long)]
    generate: bool,
    /// Run a skill-creator trigger eval set (JSON) instead of tests.yml
    #[arg(long, value_name = "FILE")]
    eval_set: Option<PathBuf>,
    /// Merge a skill-creator trigger eval set (JSON) into tests.yml
    #[arg(long, value_name = "FILE")]
    import: Option<PathBuf>,
    /// Write tests.yml out as a skill-creator trigger eval set (JSON)
    #[arg(long, value_name = "FILE")]
    export: Option<PathBuf>,
}

pub(crate) fn run(
    skill_dirs: Vec<PathBuf>,
    format: super::Format,
    recursive: bool,
    mode: Mode,
    engine: &super::engine::EngineArgs,
    llm: bool,
    force: bool,
) {
    let claude = engine.claude_options();
    if claude.is_some() && (mode.generate || mode.import.is_some() || mode.export.is_some()) {
        super::engine::usage_error(
            "--engine claude runs queries; it cannot be used with --generate, --import or --export",
        );
    }
    let Mode {
        generate,
        eval_set,
        import,
        export,
    } = mode;

    let (dirs, disc_warnings) = super::resolve_dirs(&skill_dirs, recursive);
    for w in &disc_warnings {
        eprintln!("warning: {}: {}", w.path.display(), w.message);
    }
    if dirs.is_empty() {
        if recursive {
            eprintln!("No SKILL.md files found under the specified path(s).");
        } else {
            eprintln!("Usage: aigent test <skill-dir> [<skill-dir>...]");
        }
        std::process::exit(1);
    }

    // An eval set holds the expectations for one skill.
    if dirs.len() > 1 && (eval_set.is_some() || import.is_some() || export.is_some()) {
        eprintln!(
            "aigent test: --eval-set, --import and --export take exactly one skill, got {}",
            dirs.len()
        );
        std::process::exit(1);
    }
    if let Some(file) = import {
        return run_import(&dirs[0], &file);
    }
    if let Some(file) = export {
        return run_export(&dirs[0], &file, force);
    }

    if generate {
        let provider = llm.then(llm_provider);
        let mut any_error = false;
        for dir in &dirs {
            if let Some(provider) = &provider {
                if !generate_with_llm(dir, provider.as_ref()) {
                    any_error = true;
                }
                continue;
            }
            match aigent::generate_fixture(dir) {
                Ok(yaml) => {
                    let fixture_path = dir.join("tests.yml");
                    if fixture_path.exists() {
                        eprintln!("Skipping {} — tests.yml already exists", dir.display());
                    } else {
                        std::fs::write(&fixture_path, &yaml).unwrap_or_else(|e| {
                            eprintln!(
                                "aigent test: failed to write {}: {e}",
                                fixture_path.display()
                            );
                            std::process::exit(1);
                        });
                        eprintln!("Generated {}", fixture_path.display());
                    }
                }
                Err(e) => {
                    eprintln!("aigent test: {}: {e}", dir.display());
                    any_error = true;
                }
            }
        }
        if any_error {
            std::process::exit(1);
        }
        return;
    }

    if let Some(options) = claude {
        return run_claude(dirs, eval_set, format, options);
    }

    let mut total_passed = 0;
    let mut total_failed = 0;
    let mut any_error = false;

    for dir in &dirs {
        let outcome = match &eval_set {
            Some(file) => aigent::run_eval_set(dir, file),
            None => aigent::run_test_suite(dir),
        };
        match outcome {
            Ok(result) => {
                match format {
                    super::Format::Text => {
                        if dirs.len() > 1 {
                            eprintln!("{}:", dir.display());
                        }
                        eprint!("{}", aigent::format_test_suite(&result));
                    }
                    super::Format::Json => {
                        let json = serde_json::to_string_pretty(&result).unwrap();
                        println!("{json}");
                    }
                }
                total_passed += result.passed;
                total_failed += result.failed;
            }
            Err(e) => {
                eprintln!("aigent test: {}: {e}", dir.display());
                any_error = true;
            }
        }
    }

    if dirs.len() > 1 {
        eprintln!(
            "\nTotal: {total_passed} passed, {total_failed} failed, {} total",
            total_passed + total_failed
        );
    }

    if total_failed > 0 || any_error {
        std::process::exit(1);
    }
}

fn run_claude(
    dirs: Vec<PathBuf>,
    eval_set: Option<PathBuf>,
    format: super::Format,
    options: aigent::probe::ClaudeOptions,
) {
    let mut ok = true;
    let mut skills = Vec::new();
    for dir in dirs {
        let queries = match &eval_set {
            Some(file) => aigent::probe::eval_set_queries(file),
            None => aigent::probe::trigger_queries(&dir),
        };
        match queries {
            Ok(queries) => skills.push((dir, queries)),
            Err(e) => {
                eprintln!("aigent test: {}: {e}", dir.display());
                ok = false;
            }
        }
    }

    let several = skills.len() > 1;
    let eval_set = eval_set.as_deref();
    let code = super::engine::run("aigent test", options, skills, eval_set, |report, dir| {
        ok &= report.summary.failed == 0;
        match format {
            super::Format::Text => {
                if several {
                    eprintln!("{}:", dir.display());
                }
                eprint!("{}", aigent::probe::format_report(&report));
            }
            super::Format::Json => {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            }
        }
    });
    if code != 0 || !ok {
        std::process::exit(code.max(1));
    }
}

fn run_import(dir: &Path, file: &Path) {
    let result = aigent::import_eval_set(dir, file).unwrap_or_else(|e| {
        eprintln!("aigent test: {}: {e}", dir.display());
        std::process::exit(1);
    });
    for conflict in &result.conflicts {
        eprintln!(
            "warning: conflict on \"{}\": kept should_match: {}, skipped should_trigger: {}",
            conflict.input, conflict.kept_should_match, !conflict.kept_should_match
        );
    }
    if result.rewritten {
        eprintln!(
            "warning: {} was rewritten: all values are kept, comments and formatting are not",
            result.path.display()
        );
    }
    let action = match (result.created, result.added) {
        (true, _) => "Created",
        (false, 0) => "Nothing to add to",
        (false, _) => "Updated",
    };
    eprintln!(
        "{action} {}: {} added, {} already present, {} in conflict",
        result.path.display(),
        result.added,
        result.already_present,
        result.conflicts.len()
    );
}

fn run_export(dir: &Path, file: &Path, force: bool) {
    let result = match aigent::export_eval_set(dir, file, force) {
        Ok(result) => result,
        Err(e @ aigent::AigentError::AlreadyExists { .. }) => {
            eprintln!("aigent test: {e} (use --force to overwrite)");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("aigent test: {}: {e}", dir.display());
            std::process::exit(1);
        }
    };
    for dropped in &result.dropped {
        let fields: Vec<&str> = [
            dropped.min_score.map(|_| "min_score"),
            dropped.strength.as_ref().map(|_| "strength"),
        ]
        .into_iter()
        .flatten()
        .collect();
        eprintln!(
            "warning: dropped {} of \"{}\": eval sets have no equivalent",
            fields.join(" and "),
            dropped.input
        );
    }
    eprintln!("Exported {} queries to {}", result.exported, file.display());
}

/// The provider for `--generate --llm`; exits when none is configured.
fn llm_provider() -> Box<dyn aigent::builder::llm::LlmProvider> {
    let Some(provider) = aigent::builder::llm::detect_provider() else {
        eprintln!(
            "aigent test: --llm needs an LLM provider; set ANTHROPIC_API_KEY, OPENAI_API_KEY, \
             GOOGLE_API_KEY or OLLAMA_HOST (nothing was written)"
        );
        std::process::exit(1);
    };
    eprintln!("Using {} to draft queries", provider.label());
    provider
}

/// Draft `tests.yml` for one skill with a model; false on failure.
fn generate_with_llm(dir: &Path, provider: &dyn aigent::builder::llm::LlmProvider) -> bool {
    let fixture_path = dir.join("tests.yml");
    if fixture_path.exists() {
        eprintln!("Skipping {} — tests.yml already exists", dir.display());
        return true;
    }
    let yaml = match aigent::generate_fixture_llm(dir, provider) {
        Ok(yaml) => yaml,
        Err(e) => {
            eprintln!("aigent test: {}: {e} (nothing was written)", dir.display());
            return false;
        }
    };
    // The call takes a while: keep a tests.yml that appeared meanwhile.
    let written = std::fs::File::create_new(&fixture_path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, yaml.as_bytes()));
    if let Err(e) = written {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            eprintln!("Skipping {} — tests.yml already exists", dir.display());
            return true;
        }
        eprintln!(
            "aigent test: failed to write {}: {e}",
            fixture_path.display()
        );
        return false;
    }
    eprintln!(
        "Generated {} (drafted by a model: review the queries)",
        fixture_path.display()
    );
    true
}
