use std::path::{Path, PathBuf};

pub(crate) fn run(skill_dirs: Vec<PathBuf>, output: Option<PathBuf>, recursive: bool) {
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
            eprintln!("Usage: aigent doc <skill-dir> [<skill-dir>...]");
        }
        std::process::exit(1);
    }

    // Each skill is read by itself, so that its entry can name the folder as it was given.
    let mut skills = Vec::new();
    for dir in &dirs {
        let (entries, warnings) = aigent::collect_skills_verbose(&[dir.as_path()]);
        for w in &warnings {
            eprintln!(
                "warning: {}: {}",
                super::shown(&w.path),
                super::line(&w.message)
            );
        }
        skills.extend(entries.into_iter().map(|entry| (dir.as_path(), entry)));
    }
    // A typo in a path must not replace a good catalog with an empty one.
    if skills.is_empty() {
        eprintln!("aigent doc: no valid skills found (nothing was written)");
        std::process::exit(1);
    }
    let content = format_doc_catalog(&skills);

    if let Some(output_path) = output {
        // Diff-aware output: only write on change.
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
                        "aigent doc: failed to create directory {}: {e}",
                        super::shown(parent),
                        e = super::line(&e)
                    );
                    std::process::exit(1);
                });
            }
            std::fs::write(&output_path, &content).unwrap_or_else(|e| {
                eprintln!(
                    "aigent doc: failed to write {}: {e}",
                    super::shown(&output_path),
                    e = super::line(&e)
                );
                std::process::exit(1);
            });
            eprintln!("Updated {}", super::shown(&output_path));
        } else {
            eprintln!("Unchanged {}", super::shown(&output_path));
        }
    } else {
        println!("{content}");
    }
}

/// Format a skill catalog as markdown documentation.
///
/// Generates a markdown document listing all skills sorted alphabetically,
/// with name, description, and location. Missing fields are omitted.
///
/// Every value is written as one line with control characters escaped, so the text of a skill
/// cannot add headings or entries of its own. The location is the path as it was given (relative
/// stays relative), with `/` between its parts: a catalog that is committed is then the same on
/// every machine.
fn format_doc_catalog(skills: &[(&Path, aigent::SkillEntry)]) -> String {
    use aigent::diagnostics::joined_line;

    let mut out = String::from("# Skill Catalog\n");

    let mut sorted: Vec<_> = skills.iter().collect();
    sorted.sort_by(|a, b| a.1.name.cmp(&b.1.name));

    for (dir, entry) in sorted {
        out.push_str(&format!("\n## {}\n", joined_line(&entry.name)));
        out.push_str(&format!("> {}\n", joined_line(&entry.description)));

        // Read full properties for optional fields.
        if let Ok(props) = aigent::read_properties(dir) {
            if let Some(compat) = &props.compatibility {
                out.push_str(&format!("\n**Compatibility**: {}\n", joined_line(compat)));
            }
            if let Some(license) = &props.license {
                out.push_str(&format!("**License**: {}\n", joined_line(license)));
            }
        }

        out.push_str(&format!(
            "**Location**: `{}`\n",
            joined_line(&location(dir, &entry.location))
        ));
        out.push_str("\n---\n");
    }

    out
}

/// The path of the skill's file for the catalog: the folder as given, then the name of the file
/// that was read (`SKILL.md` or `skill.md`).
fn location(dir: &Path, read_from: &str) -> String {
    let file = Path::new(read_from)
        .file_name()
        .unwrap_or_else(|| "SKILL.md".as_ref());
    let path = dir.join(file);
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::RootDir => parts.push(String::new()),
            std::path::Component::Prefix(prefix) => {
                parts.push(prefix.as_os_str().to_string_lossy().into_owned());
            }
            other => parts.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    // A prefix (`C:`) is followed by the root, which would otherwise add a second empty part.
    if parts.len() > 1 && parts[1].is_empty() && !parts[0].is_empty() {
        parts.remove(1);
    }
    if parts.len() == 1 && parts[0].is_empty() {
        return "/".to_string();
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_is_the_path_as_given_with_slashes() {
        let read = "/abs/elsewhere/skill.md";
        assert_eq!(location(Path::new("skills/a"), read), "skills/a/skill.md");
        assert_eq!(
            location(Path::new("./skills/a/"), read),
            "skills/a/skill.md"
        );
        assert_eq!(location(Path::new("."), read), "skill.md");
        assert_eq!(location(Path::new("../a"), read), "../a/skill.md");
        #[cfg(unix)]
        assert_eq!(location(Path::new("/abs/a"), read), "/abs/a/skill.md");
        #[cfg(windows)]
        assert_eq!(location(Path::new(r"C:\abs\a"), read), "C:/abs/a/skill.md");
        #[cfg(windows)]
        assert_eq!(location(Path::new(r"skills\a"), read), "skills/a/skill.md");
    }
}
