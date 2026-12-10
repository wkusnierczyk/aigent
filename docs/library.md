# Library usage

> Back to [README](../README.md)

```rust
use std::path::Path;

// Validate a skill directory
let errors = aigent::validate(Path::new("my-skill"));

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
let manifest_diags = aigent::validate_manifest(Path::new("my-plugin/plugin.json"));
let hooks_diags = aigent::validate_hooks(Path::new("my-plugin/hooks.json"));
let cross_diags = aigent::validate_cross_component(Path::new("my-plugin"));
```
