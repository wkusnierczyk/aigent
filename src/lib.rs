//! # aigent
//!
//! A Rust library for managing AI agent skill definitions (SKILL.md files).
//!
//! Implements the [Anthropic agent skill specification](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/best-practices)
//! with validation, prompt generation, and skill building capabilities.
//!
//! ## Quick Start
//!
//! ```rust,no_run
//! use std::path::Path;
//!
//! // Validate a skill directory
//! let diags = aigent::validate(Path::new("my-skill"));
//! let has_errors = diags.iter().any(|d| d.is_error());
//!
//! // Read skill properties
//! let props = aigent::read_properties(Path::new("my-skill")).unwrap();
//! println!("{}", props.name);
//! ```

#![warn(missing_docs)]

/// Skill-to-plugin assembly: packages skills into Claude Code plugins.
pub mod assembler;
/// Skill builder: deterministic and LLM-enhanced skill generation.
pub mod builder;
/// Cross-skill conflict detection for skill collections.
pub mod conflict;
/// Structured diagnostics for validation, linting, and error reporting.
pub mod diagnostics;
/// Error types for skill operations.
pub mod errors;
/// Eval case folder validation: the test cases `claude plugin eval` runs.
pub mod evals;
/// Auto-fix application for fixable diagnostics.
pub mod fixer;
/// SKILL.md formatting: canonical key ordering and markdown cleanup.
pub mod formatter;
/// Byte-preserving edits of `SKILL.md` frontmatter.
pub mod frontmatter;
/// Symlink-safe filesystem helpers.
pub(crate) mod fs_util;
/// Semantic lint checks for skill quality improvement.
pub mod linter;
/// Shared LLM support: provider trait, providers and detection.
pub mod llm;
/// LLM review of a skill for `aigent upgrade --llm`.
pub mod llm_upgrade;
/// Data model for SKILL.md frontmatter properties.
pub mod models;
/// SKILL.md frontmatter parser.
pub mod parser;
/// Plugin ecosystem validation: manifest, hooks, agents, commands.
pub mod plugin;
/// Model-backed trigger probe: asks Claude each query. Costs money or plan usage.
pub mod probe;
/// Multi-format prompt generation for LLM injection.
pub mod prompt;
/// Quality scoring for skill best-practices compliance.
pub mod scorer;
/// Directory structure validation for skill packages.
pub mod structure;
/// Fixture-based skill testing: run test suites defined in `tests.yml`.
pub mod test_runner;
/// Skill tester and previewer for evaluation-driven development.
pub mod tester;
/// LLM-drafted trigger and near-miss queries for `aigent test --generate --llm`.
pub mod trigger_gen;
/// Trigger eval sets: run, import and export skill-creator's query lists.
pub mod trigger_set;
/// Skill directory and metadata validator.
pub mod validator;
/// Limits on untrusted YAML, checked before it is parsed.
pub(crate) mod yaml_guard;

// Re-export key types at crate root for convenience.
pub use assembler::{assemble_plugin, AssembleOptions, AssembleResult, AssembleWarning};
pub use conflict::{detect_conflicts, detect_conflicts_with_threshold};
#[doc(inline)]
pub use diagnostics::{Diagnostic, Severity, ValidationTarget};
#[doc(inline)]
pub use errors::{AigentError, Result};
pub use evals::{
    check_cases, discover_cases, fix_cases, parse_case, validate_case, validate_cases,
    validate_plugin_cases, CaseFixes, EvalCase,
};
pub use fixer::{apply_fixes, fix_content};
pub use formatter::{diff_skill, format_content, format_skill, FormatResult};
pub use fs_util::{is_regular_file, replace_file_text};
pub use linter::lint;
pub use llm_upgrade::{review_skill, LlmReview, LlmRule, LlmSuggestion};
#[doc(inline)]
pub use models::SkillProperties;
pub use parser::{
    find_skill_md, parse_frontmatter, parse_optional_frontmatter, parse_skill, read_body,
    read_properties, CLAUDE_CODE_KEYS, KNOWN_KEYS,
};
pub use plugin::{
    validate_agent, validate_command, validate_cross_component, validate_hook_events,
    validate_hooks, validate_manifest, PluginFile, PluginLayout, PluginManifest,
};
pub use prompt::{
    collect_skills, collect_skills_verbose, estimate_tokens, format_budget, format_entries,
    to_prompt, to_prompt_format, PromptFormat, SkillEntry,
};
pub use scorer::{score, score_content, ScoreResult};
pub use structure::validate_structure;
pub use test_runner::{
    format_text as format_test_suite, generate_fixture, run_test_suite, MatchStrength,
    TestSuiteResult,
};
pub use tester::{test_skill, TestResult};
pub use trigger_gen::generate_fixture_llm;
pub use trigger_set::{
    export_eval_set, import_eval_set, run_eval_set, DroppedConstraint, ExportResult,
    ImportConflict, ImportResult,
};
// `discover_skills` is deprecated and stays exported until it is removed.
#[allow(deprecated)]
pub use validator::{
    discover_skills, discover_skills_verbose, known_keys_for, validate, validate_content,
    validate_metadata, validate_metadata_with_target, validate_with_target, DiscoveryWarning,
};

#[doc(inline)]
pub use builder::{
    assess_clarity, build_skill, derive_name, init_skill, interactive_build, BuildResult,
    ClarityAssessment, LlmProvider, SkillSpec, SkillTemplate,
};
