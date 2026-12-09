//! LLM provider implementations.
//!
//! Each module provides a struct implementing `LlmProvider` with a
//! `from_env()` constructor that reads API keys from environment variables.

/// Anthropic Claude API provider.
pub mod anthropic;
/// Google Gemini API provider.
pub mod google;
/// Ollama local model provider.
pub mod ollama;
/// OpenAI API provider.
pub mod openai;

/// Pick the model: the env-var value when set and non-empty, else `default`.
pub(crate) fn model_or_default(value: Option<String>, default: &str) -> String {
    value
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_wins() {
        assert_eq!(model_or_default(Some("m".into()), "d"), "m");
    }

    #[test]
    fn unset_or_empty_uses_default() {
        assert_eq!(model_or_default(None, "d"), "d");
        assert_eq!(model_or_default(Some(String::new()), "d"), "d");
    }

    #[test]
    fn defaults_are_non_empty() {
        for m in [
            anthropic::DEFAULT_MODEL,
            openai::DEFAULT_MODEL,
            google::DEFAULT_MODEL,
            ollama::DEFAULT_MODEL,
        ] {
            assert!(!m.is_empty());
        }
    }
}
