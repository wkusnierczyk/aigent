//! Plugin ecosystem validation: hooks, agents, commands, manifest,
//! and cross-component consistency.

pub mod agent;
pub mod command;
pub mod cross;
pub mod hooks;
pub mod layout;
pub mod manifest;

pub use agent::validate_agent;
pub use command::validate_command;
pub use cross::validate_cross_component;
pub use hooks::{validate_hook_events, validate_hooks};
pub use layout::{PluginFile, PluginLayout};
pub use manifest::{validate_manifest, PluginManifest};

/// Whether `model` has the form of a full Claude model ID, such as
/// `claude-opus-5-5` or `claude-sonnet-4-5-20250929`. The form is checked, not
/// whether such a model exists: new ones appear without a release of this crate.
fn is_model_id(model: &str) -> bool {
    model.strip_prefix("claude-").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '@'))
    })
}
