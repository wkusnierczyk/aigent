use std::path::PathBuf;

use aigent::diagnostics::{Diagnostic, ValidationTarget, E009};

pub(crate) fn run(plugin_dir: PathBuf, format: super::Format) {
    let layout = aigent::PluginLayout::read(&plugin_dir);
    let mut all_diags: Vec<(String, Vec<Diagnostic>)> = Vec::new();

    // Validate manifest, with the hooks written in it
    if let Some(manifest) = &layout.manifest {
        let mut diags = aigent::validate_manifest(&manifest.path);
        for events in &layout.inline_hooks {
            diags.extend(aigent::validate_hook_events(events));
        }
        all_diags.push((manifest.label.clone(), diags));
    }

    // Faults of the layout itself, such as files where Claude Code ignores them
    for (label, diag) in layout.faults {
        all_diags.push((label, vec![diag]));
    }

    for file in &layout.hooks {
        all_diags.push((file.label.clone(), aigent::validate_hooks(&file.path)));
    }
    for file in &layout.agents {
        all_diags.push((file.label.clone(), aigent::validate_agent(&file.path)));
    }
    for file in &layout.commands {
        all_diags.push((file.label.clone(), aigent::validate_command(&file.path)));
    }

    // Validate skills as what they are, skills of Claude Code
    for skill in &layout.skills {
        let mut diags = aigent::validate_with_target(&skill.path, ValidationTarget::ClaudeCode);
        if skill.path == layout.root {
            // The folder of the plugin need not have the name of its only skill, and the
            // cases next to it are the plugin's own.
            diags.retain(|d| d.code != E009);
        } else {
            diags.extend(aigent::check_cases(&skill.path));
        }
        all_diags.push((skill.label.clone(), diags));
    }

    // Validate the plugin's own eval suite (each skill's cases are reported above)
    let eval_diags = aigent::validate_plugin_cases(&layout.root);
    if !eval_diags.is_empty() {
        all_diags.push(("<evals>".to_string(), eval_diags));
    }

    // Cross-component consistency checks (X-series)
    let cross_diags = aigent::validate_cross_component(&layout.root);
    if !cross_diags.is_empty() {
        all_diags.push(("<cross-component>".to_string(), cross_diags));
    }

    let has_errors = all_diags
        .iter()
        .any(|(_, d)| d.iter().any(|d| d.is_error()));

    match format {
        super::Format::Text => {
            let total_diags: usize = all_diags.iter().map(|(_, d)| d.len()).sum();
            for (label, diags) in &all_diags {
                if !diags.is_empty() {
                    eprintln!("{label}:", label = super::line(label));
                    for d in diags {
                        eprintln!("{}", d.to_text("  "));
                    }
                }
            }
            if total_diags == 0 {
                eprintln!("Plugin validation passed.");
            }
        }
        super::Format::Json => {
            let entries: Vec<serde_json::Value> = all_diags
                .iter()
                .map(|(label, diags)| {
                    serde_json::json!({
                        "path": label,
                        "diagnostics": diags,
                    })
                })
                .collect();
            let json = serde_json::to_string_pretty(&entries).unwrap();
            println!("{json}");
        }
    }

    if has_errors {
        std::process::exit(1);
    }
}
