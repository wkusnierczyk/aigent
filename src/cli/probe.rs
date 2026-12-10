use std::path::PathBuf;

use aigent::probe::{format_rate, ProbeQuery, ProbeReport};

pub(crate) fn run(
    skill_dirs: Vec<PathBuf>,
    query: String,
    format: super::Format,
    engine: &super::engine::EngineArgs,
) {
    let dirs: Vec<PathBuf> = skill_dirs
        .iter()
        .map(|p| super::resolve_skill_dir(p))
        .collect();
    if let Some(options) = engine.claude_options() {
        return run_claude(dirs, query, format, options);
    }
    let mut results = Vec::new();
    let mut had_errors = false;
    for dir in &dirs {
        match aigent::test_skill(dir, &query) {
            Ok(result) => results.push(result),
            Err(e) => {
                eprintln!(
                    "aigent probe: {}: {e}",
                    super::shown(dir),
                    e = super::error(&e)
                );
                had_errors = true;
            }
        }
    }
    // Sort by score descending (best match first)
    results.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    match format {
        super::Format::Text => {
            for (i, result) in results.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                print!("{}", aigent::tester::format_test_result(result));
            }
        }
        super::Format::Json => {
            let json: Vec<_> = results
                .iter()
                .map(|result| {
                    serde_json::json!({
                        "name": result.name,
                        "query": result.query,
                        "description": result.description,
                        "lexical_match": format!("{:?}", result.query_match),
                        "score": result.score,
                        "estimated_tokens": result.estimated_tokens,
                        "validation_errors": result.diagnostics.iter()
                            .filter(|d| d.is_error()).count(),
                        "validation_warnings": result.diagnostics.iter()
                            .filter(|d| d.is_warning()).count(),
                        "structure_issues": result.structure_diagnostics.len(),
                    })
                })
                .collect();
            if json.len() == 1 {
                println!("{}", serde_json::to_string_pretty(&json[0]).unwrap());
            } else {
                println!("{}", serde_json::to_string_pretty(&json).unwrap());
            }
        }
    }
    if had_errors && results.is_empty() {
        std::process::exit(1);
    }
}

fn run_claude(
    dirs: Vec<PathBuf>,
    query: String,
    format: super::Format,
    options: aigent::probe::ClaudeOptions,
) {
    let query = ProbeQuery {
        query,
        should_trigger: None,
    };
    // Each result is printed as soon as it is there. For several skills the objects are in an
    // array, which is closed whatever happens.
    let json = matches!(format, super::Format::Json);
    let array = json && dirs.len() > 1;
    let skills = dirs.into_iter().map(|dir| (dir, vec![query.clone()]));
    let mut separator = if array { "[\n" } else { "" };
    let code = super::engine::run(
        "aigent probe",
        options,
        skills.collect(),
        None,
        |report, _| {
            if json {
                let object = serde_json::to_string_pretty(&to_json(&report)).unwrap();
                println!("{separator}{object}");
                separator = ",";
            } else {
                print!("{separator}{}", format_rate(&report));
                separator = "\n";
            }
        },
    );
    if array {
        println!("{}", if separator == "," { "]" } else { "[]" });
    }
    if code != 0 {
        std::process::exit(code);
    }
}

/// One flat object, with the names the lexical engine uses where it has the same values.
fn to_json(report: &ProbeReport) -> serde_json::Value {
    let result = report.results.iter().chain(&report.undecided).next();
    let mut json = serde_json::to_value(result).unwrap();
    json["name"] = report.skill_name.clone().into();
    json["description"] = report.description.clone().into();
    json["model"] = report.model.clone().into();
    json["claude_version"] = report.claude_version.clone().into();
    // What is about the run and not about the query: whether it was stopped, and what it used.
    let run = serde_json::to_value(report).unwrap();
    for key in ["incomplete", "stopped", "trials", "usage", "cost"] {
        if let Some(value) = run.get(key) {
            json[key] = value.clone();
        }
    }
    json
}
