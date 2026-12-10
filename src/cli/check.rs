use std::path::PathBuf;

use aigent::diagnostics::{Diagnostic, ValidationTarget};

pub(crate) fn run(
    skill_dirs: Vec<PathBuf>,
    format: super::Format,
    target: super::Target,
    no_validate: bool,
    structure: bool,
    recursive: bool,
    apply_fixes: bool,
) {
    let (dirs, disc_warnings) = super::resolve_dirs(&skill_dirs, recursive);
    for w in &disc_warnings {
        eprintln!(
            "warning: {}: {}",
            super::shown(&w.path),
            super::line(&w.message)
        );
    }
    if dirs.is_empty() {
        super::no_skills("check", recursive, format);
        std::process::exit(1);
    }

    let mut all_diags: Vec<(PathBuf, Vec<Diagnostic>)> = Vec::new();
    let target_val: ValidationTarget = target.into();

    for dir in &dirs {
        let mut diags = Vec::new();

        // Run spec conformance checks unless --no-validate.
        if !no_validate {
            diags.extend(aigent::validate_with_target(dir, target_val));

            // Apply fixes if requested.
            if apply_fixes {
                match aigent::apply_fixes(dir, &diags) {
                    Ok(count) if count > 0 => {
                        eprintln!("Applied {count} fix(es) to {}", super::shown(dir));
                        diags = aigent::validate_with_target(dir, target_val);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!(
                            "warning: could not apply fixes to {}: {e}",
                            super::shown(dir),
                            e = super::error(&e)
                        );
                    }
                }
            }
        }

        // Always run semantic lint checks (the core of `check`).
        match aigent::read_properties(dir) {
            Ok(props) => {
                let body = aigent::read_body(dir).unwrap_or_default();
                diags.extend(aigent::lint(&props, &body));
            }
            Err(e) => {
                // Report parse failures as diagnostics rather than silently skipping.
                diags.push(Diagnostic::new(
                    aigent::Severity::Error,
                    "E000",
                    format!("cannot read properties: {e}"),
                ));
            }
        }

        // Fix the eval cases, which are checked below with or without --no-validate.
        if apply_fixes {
            super::fix_eval_cases(dir);
        }

        // Append structure checks if requested.
        if structure {
            diags.extend(aigent::validate_structure(dir));
        }

        // Check the eval cases, if the skill has any.
        diags.extend(aigent::check_cases(dir));

        all_diags.push((dir.clone(), diags));
    }

    // The conflict checks that `validate` runs for several skills.
    let conflict_diags = if no_validate {
        Vec::new()
    } else {
        super::conflict_diagnostics(&dirs)
    };

    let has_errors = all_diags
        .iter()
        .any(|(_, d)| d.iter().any(|d| d.is_error()));

    match format {
        super::Format::Text => {
            let multi = all_diags.len() > 1;
            for (dir, diags) in &all_diags {
                if multi && !diags.is_empty() {
                    eprintln!("{}:", super::shown(dir));
                }
                let indent = if multi { "  " } else { "" };
                for d in diags {
                    eprintln!("{}", d.to_text(indent));
                }
            }
            if !conflict_diags.is_empty() {
                eprintln!("\nCross-skill conflicts:");
                for d in &conflict_diags {
                    eprintln!("{}", d.to_text("  "));
                }
            }
            if multi {
                let total = all_diags.len();
                let errors = all_diags
                    .iter()
                    .filter(|(_, d)| d.iter().any(|d| d.is_error()))
                    .count();
                let warnings = all_diags
                    .iter()
                    .filter(|(_, d)| {
                        d.iter().any(|d| d.is_warning()) && !d.iter().any(|d| d.is_error())
                    })
                    .count();
                let ok = total - errors - warnings;
                eprintln!("\n{total} skills: {ok} ok, {errors} errors, {warnings} warnings only");
            } else {
                let total_diags: usize =
                    all_diags.iter().map(|(_, d)| d.len()).sum::<usize>() + conflict_diags.len();
                if total_diags == 0 {
                    eprintln!("ok");
                }
            }
        }
        super::Format::Json => {
            let mut entries: Vec<serde_json::Value> = all_diags
                .iter()
                .map(|(dir, diags)| {
                    serde_json::json!({
                        "path": dir.display().to_string(),
                        "diagnostics": diags,
                    })
                })
                .collect();
            // As in `validate`.
            if !conflict_diags.is_empty() {
                entries.push(serde_json::json!({
                    "path": "<cross-skill>",
                    "diagnostics": conflict_diags,
                }));
            }
            let json = serde_json::to_string_pretty(&entries).unwrap();
            println!("{json}");
        }
    }

    if has_errors {
        std::process::exit(1);
    }
}
