use std::path::{Path, PathBuf};

/// Put the formatted text in place of the text it was made from.
fn write_formatted(dir: &Path, result: &aigent::FormatResult) -> aigent::Result<()> {
    let path = aigent::find_skill_md(dir).ok_or_else(|| {
        aigent::AigentError::Io(std::io::Error::other(
            "SKILL.md is no longer a regular file",
        ))
    })?;
    aigent::replace_file_text(&path, &result.original, &result.content)
}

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
                        // One file that cannot be written does not stop the others.
                        match write_formatted(dir, &result) {
                            Ok(()) => eprintln!("Formatted {}", super::shown(dir)),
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
