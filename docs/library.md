# Library usage

> Back to [README](../README.md)

```rust
use std::path::Path;

// Validate a skill directory
let errors = aigent::validate(Path::new("my-skill"));

// Check the skill's eval cases (the `claude plugin eval` layout)
let eval_diags = aigent::validate_cases(Path::new("my-skill"));

// Fix the eval case faults that have one right answer
let fixes = aigent::fix_cases(Path::new("my-skill"));

// Read skill properties
let props = aigent::read_properties(Path::new("my-skill")).unwrap();

// Generate prompt XML
let xml = aigent::to_prompt(&[Path::new("skill-a"), Path::new("skill-b")]);

// Format a SKILL.md
let result = aigent::format_skill(Path::new("my-skill")).unwrap();

// Run a skill-creator trigger eval set, or merge it into tests.yml
let suite = aigent::run_eval_set(Path::new("my-skill"), Path::new("trigger-evals.json")).unwrap();
let import = aigent::import_eval_set(Path::new("my-skill"), Path::new("trigger-evals.json")).unwrap();

// Ask an LLM for a better description, then write it. The text is sent to the provider.
if let Some(provider) = aigent::llm::detect_provider() {
    let dir = Path::new("my-skill");
    let (path, text) = aigent::llm_upgrade::read_skill_text(dir).unwrap();
    let rules = [aigent::LlmRule::Description];
    let review = aigent::review_skill(&text, dir, &rules, provider.as_ref()).unwrap();
    for suggestion in &review.suggestions {
        if let aigent::LlmSuggestion::Description { proposed, .. } = suggestion {
            let updated = aigent::frontmatter::replace_description(&text, proposed).unwrap();
            aigent::llm_upgrade::write_if_unchanged(&path, &text, &updated).unwrap();
        }
    }
}

// Ask Claude each query of tests.yml. This costs money or plan usage: at least one model
// call per query and run, through the `claude` CLI. Results vary between runs.
let queries = aigent::probe::trigger_queries(Path::new("my-skill")).unwrap();
let mut options = aigent::probe::ClaudeOptions::default();
options.runs = 5;
// options.project = Some("my-app".into()); // next to the skills of a project
let probe = aigent::probe::ClaudeProbe::new(options).unwrap();
println!("{} trials", probe.trials(queries.len()));
let report = probe.run(Path::new("my-skill"), &queries, None).unwrap();
print!("{}", aigent::probe::format_report(&report));

// Assemble skills into a plugin
let opts = aigent::AssembleOptions {
    output_dir: std::path::PathBuf::from("./dist"),
    name: None,
    validate: true,
};
let result = aigent::assemble_plugin(
    &[Path::new("skill-a"), Path::new("skill-b")], &opts,
).unwrap();

// Build a skill
let spec = aigent::SkillSpec {
    purpose: "Process PDF files".to_string(),
    no_llm: true,
    ..Default::default()
};
let result = aigent::build_skill(&spec).unwrap();

// Validate a plugin directory (manifest, hooks, agents, commands, skills)
let layout = aigent::PluginLayout::read(Path::new("my-plugin"));
let manifest_diags = layout.manifest.map(|file| aigent::validate_manifest(&file.path));
let hooks_diags: Vec<_> = layout.hooks.iter().map(|file| aigent::validate_hooks(&file.path)).collect();
let cross_diags = aigent::validate_cross_component(Path::new("my-plugin"));
```
