use std::env;

use serde::{Deserialize, Serialize};

use crate::builder::llm::LlmProvider;
use crate::errors::{AigentError, Result};

/// Default model for Anthropic (the Sonnet tier).
///
/// Override at run time with `ANTHROPIC_MODEL`. Docs and README point here
/// rather than repeating the ID.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// Output cap for one request. Current models think before answering by
/// default and the thinking tokens count toward this limit, so it leaves room
/// for both.
const MAX_TOKENS: u32 = 4096;

/// Anthropic Messages API provider.
pub struct AnthropicProvider {
    api_key: String,
    model: String,
}

impl AnthropicProvider {
    /// Create a new Anthropic provider from environment variables.
    ///
    /// Reads `ANTHROPIC_API_KEY` (required) and `ANTHROPIC_MODEL` (optional,
    /// defaults to [`DEFAULT_MODEL`]).
    pub fn from_env() -> Option<Self> {
        let api_key = env::var("ANTHROPIC_API_KEY").ok()?;
        if api_key.is_empty() {
            return None;
        }
        let model = super::model_or_default(env::var("ANTHROPIC_MODEL").ok(), DEFAULT_MODEL);
        Some(Self { api_key, model })
    }
}

#[derive(Serialize)]
struct Message {
    role: String,
    content: String,
}

#[derive(Serialize)]
struct RequestBody {
    model: String,
    max_tokens: u32,
    system: String,
    messages: Vec<Message>,
}

/// A response content block. Models that think by default return `thinking`
/// blocks (no `text`) before the answer, so blocks are read by type.
#[derive(Deserialize)]
struct ContentBlock {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

/// Return the text of the first `text` block, skipping thinking blocks.
fn first_text(content: Vec<ContentBlock>) -> Option<String> {
    content
        .into_iter()
        .find(|b| b.kind == "text")
        .and_then(|b| b.text)
}

#[derive(Deserialize)]
struct ResponseBody {
    content: Vec<ContentBlock>,
}

impl LlmProvider for AnthropicProvider {
    fn label(&self) -> String {
        format!("Anthropic, model {}", self.model)
    }

    fn generate(&self, system: &str, user: &str) -> Result<String> {
        let body = RequestBody {
            model: self.model.clone(),
            max_tokens: MAX_TOKENS,
            system: system.to_string(),
            messages: vec![Message {
                role: "user".to_string(),
                content: user.to_string(),
            }],
        };

        let mut response = ureq::post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .send_json(&body)
            .map_err(|e| AigentError::Build {
                message: format!("Anthropic API request failed: {e}"),
            })?;

        let resp: ResponseBody =
            response
                .body_mut()
                .read_json()
                .map_err(|e| AigentError::Build {
                    message: format!("Anthropic API response parse failed: {e}"),
                })?;

        first_text(resp.content).ok_or_else(|| AigentError::Build {
            message: "Anthropic API returned empty content".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_is_set() {
        assert!(DEFAULT_MODEL.starts_with("claude-sonnet-"));
    }

    #[test]
    fn first_text_skips_thinking_blocks() {
        let resp: ResponseBody = serde_json::from_str(
            r#"{"content":[{"type":"thinking","thinking":"","signature":"s"},{"type":"text","text":"answer"}]}"#,
        )
        .unwrap();
        assert_eq!(first_text(resp.content).as_deref(), Some("answer"));
    }

    #[test]
    fn first_text_none_without_text_block() {
        let resp: ResponseBody =
            serde_json::from_str(r#"{"content":[{"type":"thinking","thinking":""}]}"#).unwrap();
        assert_eq!(first_text(resp.content), None);
    }
}
