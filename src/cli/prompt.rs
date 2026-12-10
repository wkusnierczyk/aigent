use std::path::PathBuf;

/// The exit code when the output file cannot be written: 1 says that the file was updated.
const WRITE_FAILED: i32 = 3;

pub(crate) fn run(
    skill_dirs: Vec<PathBuf>,
    format: super::PromptOutputFormat,
    budget: bool,
    output: Option<PathBuf>,
) {
    // A path to a SKILL.md file names its folder, as in the other commands.
    let skill_dirs: Vec<PathBuf> = skill_dirs
        .iter()
        .map(|p| super::resolve_skill_dir(p))
        .collect();
    let dirs: Vec<&std::path::Path> = skill_dirs.iter().map(|p| p.as_path()).collect();
    let prompt_format: aigent::prompt::PromptFormat = format.into();
    let (entries, warnings) = aigent::prompt::collect_skills_verbose(&dirs);
    for w in &warnings {
        eprintln!(
            "warning: {}: {}",
            super::shown(&w.path),
            super::line(&w.message)
        );
    }
    // A typo in a path must not replace a good file with an empty one.
    if entries.is_empty() {
        eprintln!("aigent prompt: no valid skills found (nothing was written)");
        std::process::exit(1);
    }
    let content = aigent::prompt::format_entries(&entries, prompt_format);

    if let Some(output_path) = output {
        // Diff-aware file output: compare with existing, only write on change.
        let changed = if output_path.exists() {
            let existing = std::fs::read_to_string(&output_path).unwrap_or_default();
            existing != content
        } else {
            true
        };

        if changed {
            if let Some(parent) = output_path.parent() {
                std::fs::create_dir_all(parent).unwrap_or_else(|e| {
                    eprintln!(
                        "aigent to-prompt: failed to create directory {}: {e}",
                        super::shown(parent),
                        e = super::line(&e)
                    );
                    std::process::exit(WRITE_FAILED);
                });
            }
            std::fs::write(&output_path, &content).unwrap_or_else(|e| {
                eprintln!(
                    "aigent to-prompt: failed to write {}: {e}",
                    super::shown(&output_path),
                    e = super::line(&e)
                );
                std::process::exit(WRITE_FAILED);
            });
            eprintln!("Updated {}", super::shown(&output_path));
            if budget {
                eprint!("{}", aigent::prompt::format_budget(&entries));
            }
            std::process::exit(1);
        } else {
            eprintln!("Unchanged {}", super::shown(&output_path));
        }
    } else {
        println!("{content}");
        if budget {
            eprint!("{}", aigent::prompt::format_budget(&entries));
        }
    }
}
