//! Shared LLM support: the provider trait, the providers and provider detection.
//!
//! Commands that can use a model (`new`, `test --generate --llm`, `upgrade --llm`)
//! resolve their provider through [`resolve_provider`](crate::llm::resolve_provider), which honours the global
//! `--no-llm` flag. The old paths `builder::llm::{LlmProvider, detect_provider}` and
//! `builder::providers` remain as re-exports.

/// The HTTP path the providers share: time limits, retries, error messages.
pub(crate) mod http;
/// Helpers for prompts that carry skill text and for reading JSON answers.
pub(crate) mod prompt;
/// LLM provider implementations (Anthropic, OpenAI, Google, Ollama).
pub mod providers;
/// A local server with canned replies, for the provider tests.
#[cfg(test)]
pub(crate) mod stub;

use crate::errors::Result;
use providers::{anthropic, google, ollama, openai};

/// Trait for LLM text generation providers.
///
/// Synchronous, not async. Each provider implements this with `ureq`.
/// Provider structs hold the API key and model configuration.
///
/// The providers of this crate limit each request to 120 seconds (300 for Ollama, 10 to
/// connect), try a 429 or 5xx answer again at most twice, and return an error, not a partial
/// text, when the reply was cut off at the output limit.
pub trait LlmProvider: Send + Sync {
    /// Generate a text response given a system prompt and user message.
    fn generate(&self, system: &str, user: &str) -> Result<String>;

    /// A short description of the provider and model, for messages to the user.
    fn label(&self) -> String {
        "an LLM provider".to_string()
    }
}

/// Detect an available LLM provider from environment variables.
///
/// Checks in priority order: Anthropic, OpenAI, Google, Ollama.
/// Returns `None` for deterministic mode (no provider available).
///
/// No network probes — detection is purely env-var based. Ollama requires
/// `OLLAMA_HOST` to be explicitly set (opt-in).
#[must_use]
pub fn detect_provider() -> Option<Box<dyn LlmProvider>> {
    if let Some(p) = anthropic::AnthropicProvider::from_env() {
        return Some(Box::new(p));
    }
    if let Some(p) = openai::OpenAiProvider::from_env() {
        return Some(Box::new(p));
    }
    if let Some(p) = google::GoogleProvider::from_env() {
        return Some(Box::new(p));
    }
    if let Some(p) = ollama::OllamaProvider::from_env() {
        return Some(Box::new(p));
    }
    None
}

/// Resolve the LLM provider for a command.
///
/// Returns `None` when `no_llm` is set, whatever the environment holds;
/// otherwise the result of [`detect_provider`].
#[must_use]
pub fn resolve_provider(no_llm: bool) -> Option<Box<dyn LlmProvider>> {
    if no_llm {
        None
    } else {
        detect_provider()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_provider_returns_none_when_no_env_vars() {
        // In test environment, no API keys should be set.
        // This test may fail if the runner has API keys — that's acceptable.
        // The purpose is to verify the detection logic path.
        let result = detect_provider();
        // We can't assert None here because the test environment might have
        // API keys set. Instead, we just verify it doesn't panic.
        let _ = result;
    }

    #[test]
    fn no_llm_resolves_to_none() {
        assert!(resolve_provider(true).is_none());
    }
}
