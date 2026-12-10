use std::path::PathBuf;

pub(crate) fn run(skill_dirs: Vec<PathBuf>, output: PathBuf, name: Option<String>, validate: bool) {
    // A path to a SKILL.md file names its folder, as in the other commands.
    let skill_dirs: Vec<PathBuf> = skill_dirs
        .iter()
        .map(|p| super::resolve_skill_dir(p))
        .collect();
    let dirs: Vec<&std::path::Path> = skill_dirs.iter().map(|p| p.as_path()).collect();
    let opts = aigent::AssembleOptions {
        output_dir: output,
        name,
        validate,
    };
    match aigent::assemble_plugin(&dirs, &opts) {
        Ok(result) => {
            for w in &result.warnings {
                eprintln!(
                    "warning: {}: {}",
                    super::shown(&w.dir),
                    super::line(&w.message)
                );
            }
            println!(
                "Assembled {} skill(s) into {}",
                result.skills_count,
                super::shown(&result.plugin_dir)
            );
        }
        Err(e) => {
            // The assembler lists the problems of several skills, a line for each: the line
            // breaks stay, every other control character is escaped.
            eprintln!("aigent build: {e}", e = super::lines(&e));
            std::process::exit(1);
        }
    }
}
