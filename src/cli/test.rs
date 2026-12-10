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
        eprintln!(
            "warning: {}: {}",
            super::shown(&w.path),
            super::line(&w.message)
        );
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
            if has_fixture(dir) {
                continue;
            }
            match aigent::generate_fixture(dir) {
                Ok(yaml) => match write_new_fixture(dir, &yaml) {
                    Ok(Some(path)) => eprintln!("Generated {}", super::shown(&path)),
                    Ok(None) => {}
                    Err(()) => any_error = true,
                },
                Err(e) => {
                    eprintln!(
                        "aigent test: {}: {e}",
                        super::shown(dir),
                        e = super::error(&e)
                    );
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
    // For several skills the JSON output is one array, also if some of them fail.
    let mut documents = Vec::new();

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
                            eprintln!("{}:", super::shown(dir));
                        }
                        eprint!("{}", aigent::format_test_suite(&result));
                    }
                    super::Format::Json if dirs.len() > 1 => {
                        documents.push(serde_json::to_value(&result).unwrap());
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
                eprintln!(
                    "aigent test: {}: {e}",
                    super::shown(dir),
                    e = super::error(&e)
                );
                any_error = true;
            }
        }
    }

    if dirs.len() > 1 && matches!(format, super::Format::Json) {
        println!("{}", serde_json::to_string_pretty(&documents).unwrap());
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
    // For several skills the JSON output is one array. Each report is printed as soon as it is
    // there, and the array is closed whatever happens.
    let array = dirs.len() > 1 && matches!(format, super::Format::Json);
    let mut separator = if array { "[\n" } else { "" };
    for dir in dirs {
        let queries = match &eval_set {
            Some(file) => aigent::probe::eval_set_queries(file),
            None => aigent::probe::trigger_queries(&dir),
        };
        match queries {
            Ok(queries) => skills.push((dir, queries)),
            Err(e) => {
                eprintln!(
                    "aigent test: {}: {e}",
                    super::shown(&dir),
                    e = super::error(&e)
                );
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
                    eprintln!("{}:", super::shown(dir));
                }
                eprint!("{}", aigent::probe::format_report(&report));
            }
            super::Format::Json => {
                let object = serde_json::to_string_pretty(&report).unwrap();
                println!("{separator}{object}");
                if array {
                    separator = ",";
                }
            }
        }
    });
    if array {
        println!("{}", if separator == "," { "]" } else { "[]" });
    }
    if code != 0 || !ok {
        std::process::exit(code.max(1));
    }
}

fn run_import(dir: &Path, file: &Path) {
    let result = aigent::import_eval_set(dir, file).unwrap_or_else(|e| {
        eprintln!(
            "aigent test: {}: {e}",
            super::shown(dir),
            e = super::error(&e)
        );
        std::process::exit(1);
    });
    for conflict in &result.conflicts {
        eprintln!(
            "warning: conflict on \"{}\": kept should_match: {}, skipped should_trigger: {}",
            aigent::probe::one_line(&conflict.input),
            conflict.kept_should_match,
            !conflict.kept_should_match
        );
    }
    if result.rewritten {
        eprintln!(
            "warning: {} was rewritten: all values are kept, comments and formatting are not",
            super::shown(&result.path)
        );
    }
    let action = match (result.created, result.added) {
        (true, _) => "Created",
        (false, 0) => "Nothing to add to",
        (false, _) => "Updated",
    };
    eprintln!(
        "{action} {}: {} added, {} already present, {} in conflict",
        super::shown(&result.path),
        result.added,
        result.already_present,
        result.conflicts.len()
    );
}

fn run_export(dir: &Path, file: &Path, force: bool) {
    let result = match aigent::export_eval_set(dir, file, force) {
        Ok(result) => result,
        Err(e @ aigent::AigentError::AlreadyExists { .. }) => {
            eprintln!(
                "aigent test: {e} (use --force to overwrite)",
                e = super::error(&e)
            );
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!(
                "aigent test: {}: {e}",
                super::shown(dir),
                e = super::error(&e)
            );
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
            aigent::probe::one_line(&dropped.input)
        );
    }
    eprintln!(
        "Exported {} queries to {}",
        result.exported,
        super::shown(file)
    );
}

/// The provider for `--generate --llm`; exits when none is configured.
fn llm_provider() -> Box<dyn aigent::llm::LlmProvider> {
    let provider = super::require_llm_provider("test");
    eprintln!("Using {} to draft queries", provider.label());
    provider
}

/// True, with a note to the user, if the skill has a `tests.yml` of any kind, also
/// a symlink that leads nowhere.
fn has_fixture(dir: &Path) -> bool {
    let exists = dir.join("tests.yml").symlink_metadata().is_ok();
    if exists {
        eprintln!("Skipping {} — tests.yml already exists", super::shown(dir));
    }
    exists
}

/// Creates the skill's `tests.yml` and returns its path, or `None` if there is one
/// by now. Nothing that exists is written to, and no symlink is followed.
fn write_new_fixture(dir: &Path, yaml: &str) -> Result<Option<PathBuf>, ()> {
    let path = dir.join("tests.yml");
    let written = std::fs::File::create_new(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, yaml.as_bytes()));
    match written {
        Ok(()) => Ok(Some(path)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            eprintln!("Skipping {} — tests.yml already exists", super::shown(dir));
            Ok(None)
        }
        Err(e) => {
            eprintln!(
                "aigent test: failed to write {}: {e}",
                super::shown(&path),
                e = super::line(&e)
            );
            Err(())
        }
    }
}

/// Draft `tests.yml` for one skill with a model; false on failure.
fn generate_with_llm(dir: &Path, provider: &dyn aigent::llm::LlmProvider) -> bool {
    if has_fixture(dir) {
        return true;
    }
    let yaml = match aigent::generate_fixture_llm(dir, provider) {
        Ok(yaml) => yaml,
        Err(e) => {
            eprintln!(
                "aigent test: {}: {e} (nothing was written)",
                super::shown(dir),
                e = super::error(&e)
            );
            return false;
        }
    };
    // The call takes a while: keep a tests.yml that appeared meanwhile.
    match write_new_fixture(dir, &yaml) {
        Ok(Some(path)) => eprintln!(
            "Generated {} (drafted by a model: review the queries)",
            super::shown(&path)
        ),
        Ok(None) => {}
        Err(()) => return false,
    }
    true
}
