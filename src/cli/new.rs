use std::path::PathBuf;

pub(crate) fn run(
    purpose: String,
    name: Option<String>,
    dir: Option<PathBuf>,
    no_llm: bool,
    interactive: bool,
    minimal: bool,
) {
    let spec = aigent::SkillSpec {
        purpose,
        name,
        output_dir: dir,
        no_llm,
        minimal,
        ..Default::default()
    };
    // Interactive mode is deterministic; otherwise say where the purpose is sent.
    if !interactive {
        if let Some(provider) = aigent::llm::resolve_provider(no_llm) {
            eprintln!(
                "Using {} to write the skill: the purpose is sent to it",
                provider.label()
            );
        }
    }
    let result = if interactive {
        let mut stdin = std::io::stdin().lock();
        aigent::interactive_build(&spec, &mut stdin)
    } else {
        aigent::build_skill(&spec)
    };
    match result {
        Ok(result) => {
            for w in &result.warnings {
                eprintln!("warning: {w}", w = super::line(w));
            }
            println!(
                "Created skill '{}' at {}",
                super::line(&result.properties.name),
                super::shown(&result.output_dir)
            );
        }
        Err(e) => {
            // The builder lists the problems of what it made, a line for each, each already
            // escaped: the line breaks stay.
            eprintln!("aigent new: {e}", e = super::lines(&e));
            std::process::exit(1);
        }
    }
}
