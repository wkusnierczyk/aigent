use std::path::PathBuf;

use aigent::diagnostics::{Diagnostic, ValidationTarget};

/// What one validation pass checks and how it reports: the options of `validate`.
pub(crate) struct Pass {
    pub(crate) format: super::Format,
    pub(crate) target: ValidationTarget,
    pub(crate) structure: bool,
    pub(crate) evals: bool,
    pub(crate) recursive: bool,
    pub(crate) apply_fixes: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    skill_dirs: Vec<PathBuf>,
    format: super::Format,
    target: super::Target,
    structure: bool,
    evals: bool,
    recursive: bool,
    apply_fixes: bool,
    watch: bool,
) {
    let pass = Pass {
        format,
        target: target.into(),
        structure,
        evals,
        recursive,
        apply_fixes,
    };

    // Watch mode: re-run validation on filesystem changes.
    #[cfg(feature = "watch")]
    if watch {
        super::watch::run_watch_mode(&skill_dirs, &pass);
    }
    #[cfg(not(feature = "watch"))]
    if watch {
        eprintln!(
            "Watch mode requires the 'watch' feature. Rebuild with: cargo build --features watch"
        );
        std::process::exit(1);
    }

    if pass.run(&skill_dirs) {
        std::process::exit(1);
    }
}

impl Pass {
    /// Validates the skills at the given paths once and prints the result: what `validate`
    /// does, and what `--watch` repeats after each change. Returns whether the pass failed
    /// (a skill has an error, or there is no skill to look at), which is exit status 1.
    #[must_use]
    pub(crate) fn run(&self, skill_dirs: &[PathBuf]) -> bool {
        let &Pass {
            format,
            target: target_val,
            structure,
            evals,
            recursive,
            apply_fixes,
        } = self;

        // Resolve directories: expand --recursive, resolve file paths.
        let (dirs, disc_warnings) = super::resolve_dirs(skill_dirs, recursive);
        for w in &disc_warnings {
            eprintln!(
                "warning: {}: {}",
                super::shown(&w.path),
                super::line(&w.message)
            );
        }
        if dirs.is_empty() {
            super::no_skills("validate", recursive, format);
            return true;
        }

        let mut all_diags: Vec<(PathBuf, Vec<Diagnostic>)> = Vec::new();

        for dir in &dirs {
            let mut diags = aigent::validate_with_target(dir, target_val);

            // Apply fixes if requested.
            if apply_fixes {
                match aigent::apply_fixes(dir, &diags) {
                    Ok(count) if count > 0 => {
                        eprintln!("Applied {count} fix(es) to {}", super::shown(dir));
                        // Re-validate after fixes.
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

            // Fix eval cases before the checks that look at their files.
            if evals && apply_fixes {
                super::fix_eval_cases(dir);
            }

            // Append structure checks if requested.
            if structure {
                diags.extend(aigent::validate_structure(dir));
            }

            // Append eval case checks if requested.
            if evals {
                diags.extend(aigent::validate_cases(dir));
            }

            all_diags.push((dir.clone(), diags));
        }

        // Run cross-skill conflict detection for multi-dir validation.
        let conflict_diags = super::conflict_diagnostics(&dirs);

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
                // Print cross-skill conflict warnings.
                if !conflict_diags.is_empty() {
                    eprintln!("\nCross-skill conflicts:");
                    for d in &conflict_diags {
                        eprintln!("{}", d.to_text("  "));
                    }
                }
                // Print summary for multi-dir, or "ok" for clean single-dir.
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
                    eprintln!(
                        "\n{total} skills: {ok} ok, {errors} errors, {warnings} warnings only"
                    );
                } else {
                    let total_diags: usize = all_diags.iter().map(|(_, d)| d.len()).sum::<usize>()
                        + conflict_diags.len();
                    if total_diags == 0 {
                        eprintln!("ok");
                    }
                }
            }
            super::Format::Json => {
                // Always emit consistent array-of-objects format.
                let mut entries: Vec<serde_json::Value> = all_diags
                    .iter()
                    .map(|(dir, diags)| {
                        serde_json::json!({
                            "path": dir.display().to_string(),
                            "diagnostics": diags,
                        })
                    })
                    .collect();
                // Append cross-skill conflict diagnostics.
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

        has_errors
    }
}
