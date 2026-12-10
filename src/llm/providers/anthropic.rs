use std::env;

use serde::{Deserialize, Serialize};

use crate::errors::{AigentError, Result};
use crate::llm::http::{Client, Limits};
use crate::llm::LlmProvider;

/// Default model for Anthropic (the Sonnet tier).
///
/// Override at run time with `ANTHROPIC_MODEL`. Docs and README point here
/// rather than repeating the ID.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// Output cap for one request. Current models think before answering by
/// default and the thinking tokens count toward this limit, so it leaves room
/// for both.
const MAX_TOKENS: u32 = 4096;

/// The API host.
const BASE_URL: &str = "https://api.anthropic.com";

/// Anthropic Messages API provider.
pub struct AnthropicProvider {
    api_key: String,
    model: String,
    base_url: String,
    http: Client,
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
        Some(Self {
            api_key,
            model,
            base_url: BASE_URL.to_string(),
            http: Client::new(Limits::HOSTED),
        })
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
    #[serde(default)]
    content: Vec<ContentBlock>,
    #[serde(default)]
    stop_reason: Option<String>,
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

        let url = format!("{}/v1/messages", self.base_url);
        let resp: ResponseBody = self.http.post_json(
            "Anthropic",
            &url,
            &[
                ("x-api-key", &self.api_key),
                ("anthropic-version", "2023-06-01"),
            ],
            &body,
        )?;

        let stopped = match resp.stop_reason.as_deref() {
            Some("max_tokens") => Some(format!(
                "Anthropic reply was cut off at the output limit (max_tokens {MAX_TOKENS}); \
                 the partial text is not used"
            )),
            Some("refusal") => Some("Anthropic model refused the request".to_string()),
            _ => None,
        };
        if let Some(message) = stopped {
            return Err(AigentError::Build { message });
        }

        first_text(resp.content).ok_or_else(|| AigentError::Build {
            message: "Anthropic API returned empty content".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::stub::{serve, Reply, QUICK};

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

    fn provider(url: &str) -> AnthropicProvider {
        AnthropicProvider {
            api_key: "test-key".to_string(),
            model: "stub-model".to_string(),
            base_url: url.to_string(),
            http: Client::new(QUICK),
        }
    }

    #[test]
    fn a_complete_reply_is_returned() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"content":[{"type":"text","text":"answer"}],"stop_reason":"end_turn"}"#,
        )]);
        assert_eq!(provider(&stub.url).generate("s", "u").unwrap(), "answer");
        let request = stub.request(0);
        assert!(request.starts_with("post /v1/messages "), "{request}");
        assert!(request.contains("x-api-key: test-key"), "{request}");
    }

    #[test]
    fn a_reply_cut_off_at_max_tokens_is_an_error() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"content":[{"type":"text","text":"This skill reads thi"}],"stop_reason":"max_tokens"}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(err.contains("cut off at the output limit"), "{err}");
        assert!(err.contains("max_tokens 4096"), "{err}");
        assert!(!err.contains("reads thi"), "{err}");
    }

    #[test]
    fn a_refusal_is_named() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"content":[],"stop_reason":"refusal"}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(err.contains("refused"), "{err}");
    }

    #[test]
    fn the_reason_of_an_error_reaches_the_caller() {
        let stub = serve(vec![Reply::json(
            400,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Anthropic API request failed: HTTP 400: Your credit balance is too low"),
            "{err}"
        );
    }
}
