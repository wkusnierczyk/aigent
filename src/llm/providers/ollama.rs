use std::env;

use serde::{Deserialize, Serialize};

use crate::errors::{AigentError, Result};
use crate::llm::http::{Client, Limits};
use crate::llm::LlmProvider;

/// Default model for Ollama (a small model that runs on one local GPU).
///
/// Override at run time with `OLLAMA_MODEL`. Docs and README point here
/// rather than repeating the ID.
pub const DEFAULT_MODEL: &str = "gemma4";

/// The port Ollama listens on when `OLLAMA_HOST` names none.
const DEFAULT_PORT: &str = "11434";

/// Ollama local LLM provider.
///
/// Requires `OLLAMA_HOST` to be set (opt-in, no auto-probe).
pub struct OllamaProvider {
    base_url: String,
    model: String,
    http: Client,
}

impl OllamaProvider {
    /// Create a new Ollama provider from environment variables.
    ///
    /// Reads `OLLAMA_HOST` (required — opt-in to avoid latency from
    /// probing localhost) and `OLLAMA_MODEL` (optional, defaults to
    /// [`DEFAULT_MODEL`]).
    ///
    /// `OLLAMA_HOST` is read as Ollama reads it: a URL, or `host:port`, `host` or `:port`
    /// without a scheme (then `http`, and port 11434 when none is given). The address
    /// `0.0.0.0`, which a server listens on, is called at `127.0.0.1`.
    pub fn from_env() -> Option<Self> {
        let host = env::var("OLLAMA_HOST").ok()?;
        if host.trim().is_empty() {
            return None;
        }
        let model = super::model_or_default(env::var("OLLAMA_MODEL").ok(), DEFAULT_MODEL);
        Some(Self {
            base_url: base_url(&host),
            model,
            http: Client::new(Limits::OLLAMA),
        })
    }
}

/// The base URL for a value of `OLLAMA_HOST` (see [`OllamaProvider::from_env`]).
fn base_url(value: &str) -> String {
    let value = value.trim().trim_end_matches('/');
    let (scheme, rest) = match value.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, value),
    };
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    // An IPv6 address is in brackets and holds colons itself.
    let after_address = authority.rfind(']').map_or(0, |i| i + 1);
    let (host, port) = match authority[after_address..].rfind(':') {
        Some(i) => {
            let colon = after_address + i;
            (&authority[..colon], &authority[colon + 1..])
        }
        None => (authority, ""),
    };
    let host = match host {
        "" | "0.0.0.0" => "127.0.0.1",
        "[::]" => "[::1]",
        other => other,
    };
    let port = match (port, scheme) {
        ("", None) => DEFAULT_PORT,
        (port, _) => port,
    };
    let scheme = scheme.unwrap_or("http");
    if port.is_empty() {
        format!("{scheme}://{host}{path}")
    } else {
        format!("{scheme}://{host}:{port}{path}")
    }
}

#[derive(Serialize)]
struct RequestBody {
    model: String,
    system: String,
    prompt: String,
    stream: bool,
}

#[derive(Deserialize)]
struct ResponseBody {
    #[serde(default)]
    response: String,
    #[serde(default)]
    done_reason: Option<String>,
}

impl LlmProvider for OllamaProvider {
    fn label(&self) -> String {
        format!("Ollama, model {}", self.model)
    }

    fn generate(&self, system: &str, user: &str) -> Result<String> {
        let url = format!("{}/api/generate", self.base_url.trim_end_matches('/'));

        let body = RequestBody {
            model: self.model.clone(),
            system: system.to_string(),
            prompt: user.to_string(),
            stream: false,
        };

        let resp: ResponseBody = self.http.post_json("Ollama", &url, &[], &body)?;

        if resp.done_reason.as_deref() == Some("length") {
            return Err(AigentError::Build {
                message: "Ollama reply was cut off at the output limit (done_reason length); \
                          the partial text is not used"
                    .to_string(),
            });
        }
        if resp.response.is_empty() {
            return Err(AigentError::Build {
                message: "Ollama API returned empty response".to_string(),
            });
        }

        Ok(resp.response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::stub::{serve, Reply, QUICK};

    fn provider(url: &str) -> OllamaProvider {
        OllamaProvider {
            base_url: base_url(url),
            model: "stub-model".to_string(),
            http: Client::new(QUICK),
        }
    }

    #[test]
    fn a_url_is_kept() {
        assert_eq!(base_url("http://127.0.0.1:11434"), "http://127.0.0.1:11434");
        assert_eq!(
            base_url("http://127.0.0.1:11434/"),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            base_url("https://ollama.example.com"),
            "https://ollama.example.com"
        );
        assert_eq!(
            base_url("https://ollama.example.com/proxy/"),
            "https://ollama.example.com/proxy"
        );
    }

    #[test]
    fn the_form_without_a_scheme_is_understood() {
        assert_eq!(base_url("127.0.0.1:8911"), "http://127.0.0.1:8911");
        assert_eq!(base_url("localhost"), "http://localhost:11434");
        assert_eq!(base_url(":8911"), "http://127.0.0.1:8911");
        assert_eq!(base_url("[::1]:8911"), "http://[::1]:8911");
        assert_eq!(base_url("[::1]"), "http://[::1]:11434");
        assert_eq!(base_url(" gpu-box:8911 "), "http://gpu-box:8911");
    }

    #[test]
    fn the_listening_address_is_called_on_this_machine() {
        assert_eq!(base_url("0.0.0.0"), "http://127.0.0.1:11434");
        assert_eq!(base_url("0.0.0.0:8911"), "http://127.0.0.1:8911");
        assert_eq!(base_url("http://0.0.0.0:8911"), "http://127.0.0.1:8911");
        assert_eq!(base_url("[::]:8911"), "http://[::1]:8911");
    }

    #[test]
    fn the_limit_for_a_call_is_longer_than_for_a_hosted_provider() {
        assert!(Limits::OLLAMA.call > Limits::HOSTED.call);
    }

    #[test]
    fn a_host_without_a_scheme_is_called() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"response":"answer","done":true,"done_reason":"stop"}"#,
        )]);
        let host = stub.url.trim_start_matches("http://");
        assert_eq!(provider(host).generate("s", "u").unwrap(), "answer");
        assert!(stub.request(0).starts_with("post /api/generate "));
    }

    #[test]
    fn a_reply_cut_off_at_the_token_limit_is_an_error() {
        let stub = serve(vec![Reply::json(
            200,
            r#"{"response":"This skill reads thi","done":true,"done_reason":"length"}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(err.contains("cut off at the output limit"), "{err}");
        assert!(!err.contains("reads thi"), "{err}");
    }

    #[test]
    fn the_reason_of_an_error_reaches_the_caller() {
        let stub = serve(vec![Reply::json(
            404,
            r#"{"error":"model 'stub-model' not found"}"#,
        )]);
        let err = provider(&stub.url)
            .generate("s", "u")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Ollama API request failed: HTTP 404: model 'stub-model' not found"),
            "{err}"
        );
    }
}
