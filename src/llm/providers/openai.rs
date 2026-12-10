use std::env;

use serde::{Deserialize, Serialize};

use crate::errors::{AigentError, Result};
use crate::llm::http::{Client, Limits};
use crate::llm::LlmProvider;
use crate::probe::one_line;

/// Default model for OpenAI (the general-purpose, everyday-work tier).
///
/// Override at run time with `OPENAI_MODEL`. Docs and README point here
/// rather than repeating the ID.
pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";

/// Default API base URL.
const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

/// OpenAI Chat Completions API provider.
///
/// Also supports OpenAI-compatible endpoints (vLLM, LM Studio, etc.)
/// via `OPENAI_API_BASE` or `OPENAI_BASE_URL` environment variables.
pub struct OpenAiProvider {
    api_key: String,
    base_url: String,
    model: String,
    http: Client,
}

impl OpenAiProvider {
    /// Create a new OpenAI provider from environment variables.
    ///
    /// Reads `OPENAI_API_KEY` (required), `OPENAI_MODEL` (optional, defaults
    /// to [`DEFAULT_MODEL`]), and `OPENAI_API_BASE` or `OPENAI_BASE_URL` (optional,
    /// defaults to `https://api.openai.com/v1`). A variable that is set but empty counts
    /// as not set, so an empty `OPENAI_API_BASE` does not hide `OPENAI_BASE_URL`.
    pub fn from_env() -> Option<Self> {
        let api_key = env::var("OPENAI_API_KEY").ok()?;
        if api_key.is_empty() {
            return None;
        }
        let base_url = pick_base_url(
            env::var("OPENAI_API_BASE").ok(),
            env::var("OPENAI_BASE_URL").ok(),
        );
        let model = super::model_or_default(env::var("OPENAI_MODEL").ok(), DEFAULT_MODEL);
        Some(Self {
            api_key,
            base_url,
            model,
            http: Client::new(Limits::HOSTED),
        })
    }
}

/// The base URL: the first of `OPENAI_API_BASE` and `OPENAI_BASE_URL` that holds a value, else
/// the default. An empty or blank value is no value.
fn pick_base_url(api_base: Option<String>, base_url: Option<String>) -> String {
    [api_base, base_url]
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
}

/// Where the requests go, for the label: `None` for the default host, else the host (with its
/// port) of the base URL, marked when the API key travels to it without encryption.
fn destination(base_url: &str) -> Option<String> {
    let base = base_url.trim_end_matches('/');
    if base == DEFAULT_BASE_URL {
        return None;
    }
    let Some(uri) = base
        .parse::<ureq::http::Uri>()
        .ok()
        .filter(|u| u.host().is_some())
    else {
        return Some("a server whose address could not be read".to_string());
    };
    let host = uri.host().unwrap_or_default();
    let mut place = match uri.port_u16() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    if uri.scheme_str() == Some("http") && !is_loopback(host) {
        place.push_str(" over plain http (the API key and the text are not encrypted)");
    }
    Some(one_line(&place))
}

/// Whether a host name or address means this machine.
fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[derive(Serialize)]
struct Message {
    role: String,
    content: String,
}

#[derive(Serialize)]
struct RequestBody {
    model: String,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Choice {
    message: ChoiceMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

/// The answer. `content` is null when the model refuses; `refusal` then says why.
#[derive(Deserialize)]
struct ChoiceMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    refusal: Option<String>,
}

#[derive(Deserialize)]
struct ResponseBody {
    #[serde(default)]
    choices: Vec<Choice>,
}

impl LlmProvider for OpenAiProvider {
    fn label(&self) -> String {
        match destination(&self.base_url) {
            None => format!("OpenAI, model {}", self.model),
            Some(place) => format!("OpenAI-compatible server at {place}, model {}", self.model),
        }
    }

    fn generate(&self, system: &str, user: &str) -> Result<String> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));

        let body = RequestBody {
            model: self.model.clone(),
            messages: vec![
                Message {
                    role: "system".to_string(),
                    content: system.to_string(),
                },
                Message {
                    role: "user".to_string(),
                    content: user.to_string(),
                },
            ],
        };

        let authorization = format!("Bearer {}", self.api_key);
        let resp: ResponseBody =
            self.http
                .post_json("OpenAI", &url, &[("Authorization", &authorization)], &body)?;

        let choice = resp
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| AigentError::Build {
                message: "OpenAI API returned empty choices".to_string(),
            })?;
        let reason = choice.finish_reason.unwrap_or_default();
        if reason == "length" {
            return Err(AigentError::Build {
                message: "OpenAI reply was cut off at the output limit (finish_reason length); \
                          the partial text is not used"
                    .to_string(),
            });
        }
        if let Some(refusal) = choice.message.refusal.filter(|r| !r.is_empty()) {
            let cut: String = refusal.chars().take(300).collect();
            return Err(AigentError::Build {
                message: format!("OpenAI model refused the request: {}", one_line(&cut)),
            });
        }
        choice
            .message
            .content
            .filter(|c| !c.is_empty())
            .ok_or_else(|| AigentError::Build {
                message: if reason.is_empty() || reason == "stop" {
                    "OpenAI API returned no text".to_string()
                } else {
                    format!(
                        "OpenAI API returned no text (finish_reason {})",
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

    fn provider(url: &str) -> OpenAiProvider {
        OpenAiProvider {
            api_key: "test-key".to_string(),
            base_url: url.to_string(),
            model: "stub-model".to_string(),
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

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn an_empty_api_base_does_not_hide_base_url() {
        assert_eq!(
            pick_base_url(some(""), some("http://127.0.0.1:8000/v1")),
            "http://127.0.0.1:8000/v1"
        );
        assert_eq!(
            pick_base_url(some("  "), some("http://127.0.0.1:8000/v1")),
            "http://127.0.0.1:8000/v1"
        );
    }

    #[test]
    fn api_base_wins_and_the_default_is_last() {
        assert_eq!(
            pick_base_url(some("http://a/v1"), some("http://b/v1")),
            "http://a/v1"
        );
        assert_eq!(pick_base_url(None, some("http://b/v1")), "http://b/v1");
        assert_eq!(pick_base_url(None, None), DEFAULT_BASE_URL);
        assert_eq!(pick_base_url(some(""), some("")), DEFAULT_BASE_URL);
    }

    #[test]
    fn the_label_names_a_host_that_is_not_the_default() {
        assert_eq!(
            provider(DEFAULT_BASE_URL).label(),
            "OpenAI, model stub-model"
        );
        assert_eq!(
            provider("https://api.openai.com/v1/").label(),
            "OpenAI, model stub-model"
        );
        assert_eq!(
            provider("https://llm.example.com/v1").label(),
            "OpenAI-compatible server at llm.example.com, model stub-model"
        );
        assert_eq!(
            provider("http://127.0.0.1:8000/v1").label(),
            "OpenAI-compatible server at 127.0.0.1:8000, model stub-model"
        );
        assert_eq!(
            provider("http://localhost:1234/v1").label(),
            "OpenAI-compatible server at localhost:1234, model stub-model"
        );
    }

    #[test]
    fn the_label_leaves_out_credentials_in_the_url() {
        let label = provider("https://user:secret@llm.example.com/v1").label();
        assert!(label.contains("llm.example.com"), "{label}");
        assert!(!label.contains("secret"), "{label}");
    }

    #[test]
    fn the_label_warns_about_plain_http_to_another_machine() {
        let label = provider("http://llm.example.com:8000/v1").label();
        assert!(
            label.contains("llm.example.com:8000 over plain http"),
            "{label}"
        );
        assert!(label.contains("not encrypted"), "{label}");
        let label = provider("http://[::1]:8000/v1").label();
        assert!(!label.contains("plain http"), "{label}");
    }

    #[test]
    fn a_base_url_that_cannot_be_read_still_gives_a_label() {
        let label = provider("not a url").label();
        assert!(label.contains("could not be read"), "{label}");
    }

    #[test]
    fn a_complete_reply_is_returned() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}]}"#,
        )]);
        let url = format!("{}/v1/", stub.url);
        assert_eq!(provider(&url).generate("s", "u").unwrap(), "answer");
        let request = stub.request(0);
        assert!(
            request.starts_with("post /v1/chat/completions "),
            "{request}"
        );
        assert!(
            request.contains("authorization: bearer test-key"),
            "{request}"
        );
    }

    #[test]
    fn a_reply_cut_off_at_the_token_limit_is_an_error() {
        let err = error(
            r#"{"choices":[{"message":{"content":"This skill reads thi"},"finish_reason":"length"}]}"#,
        );
        assert!(err.contains("cut off at the output limit"), "{err}");
        assert!(!err.contains("reads thi"), "{err}");
    }

    #[test]
    fn a_refusal_is_named() {
        let err = error(
            r#"{"choices":[{"message":{"content":null,"refusal":"I cannot help\u001b[2J"},"finish_reason":"stop"}]}"#,
        );
        assert!(err.contains("refused the request: I cannot help"), "{err}");
        assert!(!err.contains('\u{1b}'), "{err}");
    }

    #[test]
    fn a_filtered_reply_names_its_reason() {
        let err =
            error(r#"{"choices":[{"message":{"content":null},"finish_reason":"content_filter"}]}"#);
        assert!(err.contains("finish_reason content_filter"), "{err}");
    }

    #[test]
    fn the_reason_of_an_error_reaches_the_caller() {
        let stub = serve(vec![Reply::json(
            404,
            r#"{"error":{"message":"The model `stub-model` does not exist","type":"invalid_request_error"}}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "OpenAI API request failed: HTTP 404: The model `stub-model` does not exist"
            ),
            "{err}"
        );
    }
}
