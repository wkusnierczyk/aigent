use std::path::PathBuf;

pub(crate) fn run(skill_dir: PathBuf) {
    let dir = super::resolve_skill_dir(&skill_dir);
    match aigent::read_properties(&dir) {
        Ok(props) => {
            println!("{}", serde_json::to_string_pretty(&props).unwrap());
        }
        Err(e) => {
            // The error names the file only when the file was found.
            eprintln!(
                "aigent properties: {}: {e}",
                super::shown(&skill_dir),
                e = super::error(&e)
            );
            std::process::exit(1);
        }
    }
}
