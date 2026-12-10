use std::env;

use serde::{Deserialize, Serialize};

use crate::errors::{AigentError, Result};
use crate::llm::http::{Client, Limits};
use crate::llm::LlmProvider;
use crate::probe::one_line;

/// Default model for Google Gemini (the fast, everyday Flash-successor tier).
///
/// Override at run time with `GOOGLE_MODEL`. Docs and README point here
/// rather than repeating the ID.
pub const DEFAULT_MODEL: &str = "gemini-4-hydrogen";

/// The API host.
const BASE_URL: &str = "https://generativelanguage.googleapis.com";

/// Google Generative Language API provider.
pub struct GoogleProvider {
    api_key: String,
    model: String,
    base_url: String,
    http: Client,
}

impl GoogleProvider {
    /// Create a new Google provider from environment variables.
    ///
    /// Reads `GOOGLE_API_KEY` (required) and `GOOGLE_MODEL` (optional,
    /// defaults to [`DEFAULT_MODEL`]).
    pub fn from_env() -> Option<Self> {
        let api_key = env::var("GOOGLE_API_KEY").ok()?;
        if api_key.is_empty() {
            return None;
        }
        let model = super::model_or_default(env::var("GOOGLE_MODEL").ok(), DEFAULT_MODEL);
        Some(Self {
            api_key,
            model,
            base_url: BASE_URL.to_string(),
            http: Client::new(Limits::HOSTED),
        })
    }
}

#[derive(Serialize)]
struct Part {
    text: String,
}

#[derive(Serialize)]
struct Content {
    parts: Vec<Part>,
}

#[derive(Serialize)]
struct SystemInstruction {
    parts: Vec<Part>,
}

#[derive(Serialize)]
struct RequestBody {
    system_instruction: SystemInstruction,
    contents: Vec<Content>,
}

#[derive(Deserialize)]
struct ResponsePart {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize, Default)]
struct ResponseContent {
    #[serde(default)]
    parts: Vec<ResponsePart>,
}

/// One candidate answer. A blocked candidate has a `finishReason` and no content.
#[derive(Deserialize)]
struct Candidate {
    #[serde(default)]
    content: ResponseContent,
    #[serde(rename = "finishReason", default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ResponseBody {
    #[serde(default)]
    candidates: Vec<Candidate>,
}

impl LlmProvider for GoogleProvider {
    fn label(&self) -> String {
        format!("Google, model {}", self.model)
    }

    fn generate(&self, system: &str, user: &str) -> Result<String> {
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url, self.model
        );

        let body = RequestBody {
            system_instruction: SystemInstruction {
                parts: vec![Part {
                    text: system.to_string(),
                }],
            },
            contents: vec![Content {
                parts: vec![Part {
                    text: user.to_string(),
                }],
            }],
        };

        let resp: ResponseBody =
            self.http
                .post_json("Google", &url, &[("x-goog-api-key", &self.api_key)], &body)?;

        let candidate = resp
            .candidates
            .into_iter()
            .next()
            .ok_or_else(|| AigentError::Build {
                message: "Google API returned empty candidates".to_string(),
            })?;
        let reason = candidate.finish_reason.unwrap_or_default();
        if reason == "MAX_TOKENS" {
            return Err(AigentError::Build {
                message: "Google reply was cut off at the output limit (finishReason MAX_TOKENS); \
                          the partial text is not used"
                    .to_string(),
            });
        }
        candidate
            .content
            .parts
            .into_iter()
            .find_map(|p| p.text)
            .ok_or_else(|| AigentError::Build {
                message: if reason.is_empty() || reason == "STOP" {
                    "Google API returned empty candidates".to_string()
                } else {
                    format!(
                        "Google API returned no text (finishReason {})",
                        one_line(&reason)
                    )
                },
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::stub::{serve, Reply, QUICK};

    fn provider(url: &str) -> GoogleProvider {
        GoogleProvider {
            api_key: "test-key".to_string(),
            model: "stub-model".to_string(),
            base_url: url.to_string(),
            http: Client::new(QUICK),
        }
    }

    fn error(reply: &str) -> String {
        let stub = serve(vec![Reply::json(200, reply)]);
        provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_complete_reply_is_returned() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"candidates":[{"content":{"parts":[{"text":"answer"}]},"finishReason":"STOP"}]}"#,
        )]);
        assert_eq!(provider(&stub.url).generate("s", "u").unwrap(), "answer");
        let request = stub.request(0);
        assert!(
            request.starts_with("post /v1beta/models/stub-model:generatecontent "),
            "{request}"
        );
        assert!(request.contains("x-goog-api-key: test-key"), "{request}");
    }

    #[test]
    fn a_reply_cut_off_at_the_token_limit_is_an_error() {
        let err = error(
            r#"{"candidates":[{"content":{"parts":[{"text":"This skill reads thi"}]},"finishReason":"MAX_TOKENS"}]}"#,
        );
        assert!(err.contains("cut off at the output limit"), "{err}");
        assert!(!err.contains("reads thi"), "{err}");
    }

    #[test]
    fn a_blocked_reply_names_its_reason() {
        let err = error(r#"{"candidates":[{"finishReason":"SAFETY"}]}"#);
        assert!(err.contains("finishReason SAFETY"), "{err}");
    }

    #[test]
    fn no_candidates_is_an_error() {
        let err = error(r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#);
        assert!(err.contains("empty candidates"), "{err}");
    }

    #[test]
    fn the_reason_of_an_error_reaches_the_caller() {
        let stub = serve(vec![Reply::json(
            404,
            r#"{"error":{"code":404,"message":"models/stub-model is not found","status":"NOT_FOUND"}}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Google API request failed: HTTP 404: models/stub-model is not found"),
            "{err}"
        );
    }
}
