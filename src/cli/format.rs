use std::path::PathBuf;

pub(crate) fn run(skill_dirs: Vec<PathBuf>, check: bool, recursive: bool) {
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
            eprintln!("Usage: aigent format <skill-dir> [<skill-dir>...]");
        }
        std::process::exit(1);
    }

    let mut any_changed = false;
    let mut any_error = false;
    for dir in &dirs {
        match aigent::format_skill(dir) {
            Ok(result) => {
                if result.changed {
                    any_changed = true;
                    if check {
                        eprintln!("Would reformat: {}", super::shown(dir));
                        let diff = aigent::diff_skill(&result, &dir.display().to_string());
                        eprint!("{diff}", diff = super::lines(&diff));
                    } else {
                        let path = aigent::find_skill_md(dir).unwrap();
                        if !aigent::is_regular_file(&path) {
                            eprintln!(
                                "aigent format: target is no longer a regular file: {}",
                                super::shown(&path)
                            );
                            std::process::exit(1);
                        }
                        std::fs::write(&path, &result.content).unwrap_or_else(|e| {
                            eprintln!(
                                "aigent format: failed to write {}: {e}",
                                super::shown(&path),
                                e = super::line(&e)
                            );
                            std::process::exit(1);
                        });
                        eprintln!("Formatted {}", super::shown(dir));
                    }
                }
            }
            Err(e) => {
                eprintln!(
                    "aigent format: {}: {e}",
                    super::shown(dir),
                    e = super::error(&e)
                );
                any_error = true;
            }
        }
    }

    // Print "ok" for single-dir text mode with no changes and no errors.
    if !any_error && !any_changed && dirs.len() == 1 {
        eprintln!("ok");
    }

    if any_error || (check && any_changed) {
        std::process::exit(1);
    }
}
