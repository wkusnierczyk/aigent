//! The one HTTP path of all providers: time limits, a bounded retry, and errors that keep the
//! provider's own reason.

use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::errors::{AigentError, Result};
use crate::probe::one_line;

/// Retries after the first attempt, for the statuses in [`is_retryable`].
const MAX_RETRIES: u32 = 2;

/// The most of a provider's error message that is shown, in characters.
const MAX_REASON_CHARS: usize = 300;

/// The most of an error body that is read, in bytes.
const MAX_ERROR_BODY: u64 = 64 * 1024;

/// The time limits of one provider.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// For one request, from connecting to the end of the reply.
    pub(crate) call: Duration,
    /// For opening the connection.
    pub(crate) connect: Duration,
    /// The wait before the first retry when the server names none; doubled for the second.
    pub(crate) retry_wait: Duration,
    /// The longest wait a `Retry-After` header can ask for. A longer one ends the call.
    pub(crate) retry_cap: Duration,
}

impl Limits {
    /// The limits of a hosted provider.
    pub(crate) const HOSTED: Self = Self {
        call: Duration::from_secs(120),
        connect: Duration::from_secs(10),
        retry_wait: Duration::from_secs(1),
        retry_cap: Duration::from_secs(10),
    };

    /// The limits of Ollama: a local model may have to be loaded before it answers.
    pub(crate) const OLLAMA: Self = Self {
        call: Duration::from_secs(300),
        ..Self::HOSTED
    };
}

/// An HTTP client that one provider keeps for all its calls.
pub(crate) struct Client {
    agent: ureq::Agent,
    limits: Limits,
}

impl Client {
    /// A client with these limits. A status that is not a success is read, not turned into a
    /// bare error, so that the reason in its body can be shown.
    pub(crate) fn new(limits: Limits) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(limits.call))
            .timeout_connect(Some(limits.connect))
            .http_status_as_error(false)
            .build()
            .into();
        Self { agent, limits }
    }

    /// POST `body` as JSON and read the JSON answer.
    ///
    /// A 429 or 5xx answer is tried again, at most [`MAX_RETRIES`] times. A request that got no
    /// answer (a time limit, a broken connection) is never sent again: the provider may have
    /// run it, and charged for it.
    pub(crate) fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        provider: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: &B,
    ) -> Result<T> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut request = self.agent.post(url);
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let mut response = request
                .send_json(body)
                .map_err(|e| self.transport_error(provider, &e))?;

            let status = response.status().as_u16();
            if (200..300).contains(&status) {
                let text = response
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| self.transport_error(provider, &e))?;
                return serde_json::from_str(&text).map_err(|e| {
                    failed(format!(
                        "{provider} API response parse failed: {}",
                        one_line(&e.to_string())
                    ))
                });
            }

            let asked = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            let text = response
                .body_mut()
                .with_config()
                .limit(MAX_ERROR_BODY)
                .read_to_string()
                .unwrap_or_default();

            let wait = asked.unwrap_or(self.limits.retry_wait * attempt);
            if is_retryable(status) && attempt <= MAX_RETRIES && wait <= self.limits.retry_cap {
                thread::sleep(wait);
                continue;
            }
            return Err(failed(status_message(
                provider, status, &text, attempt, asked,
            )));
        }
    }

    /// The error for a request that got no (complete) answer.
    fn transport_error(&self, provider: &str, error: &ureq::Error) -> AigentError {
        let message = match error {
            ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
                format!("could not connect within {}", seconds(self.limits.connect))
            }
            ureq::Error::Timeout(_) => format!(
                "no complete answer within {} (not sent again: the provider may have run the \
                 request)",
                seconds(self.limits.call)
            ),
            other => one_line(&other.to_string()),
        };
        failed(format!("{provider} API request failed: {message}"))
    }
}

/// Whether a status is worth another attempt: too many requests, or a fault of the server.
fn is_retryable(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

fn failed(message: String) -> AigentError {
    AigentError::Build { message }
}

/// A duration for a message: whole seconds, or milliseconds below one second.
fn seconds(d: Duration) -> String {
    if d.as_millis() < 1000 {
        format!("{} ms", d.as_millis())
    } else {
        format!("{} s", d.as_secs())
    }
}

/// The message for an answer whose status is not a success.
fn status_message(
    provider: &str,
    status: u16,
    body: &str,
    attempts: u32,
    asked: Option<Duration>,
) -> String {
    let mut message = format!("{provider} API request failed: HTTP {status}");
    if let Some(reason) = reason(body) {
        message.push_str(": ");
        message.push_str(&reason);
    }
    let mut notes = Vec::new();
    if attempts > 1 {
        notes.push(format!("after {attempts} attempts"));
    }
    if let Some(asked) = asked.filter(|_| is_retryable(status)) {
        notes.push(format!("the provider asks to wait {}", seconds(asked)));
    }
    if !notes.is_empty() {
        message.push_str(&format!(" ({})", notes.join("; ")));
    }
    message
}

/// The provider's own reason in an error body: `error.message` (Anthropic, OpenAI, Google) or a
/// string `error` (Ollama). Cut to [`MAX_REASON_CHARS`], with control characters escaped: the
/// text comes from the network and is printed to a terminal.
fn reason(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let error = value.get("error")?;
    let text = error
        .as_str()
        .or_else(|| error.get("message").and_then(|m| m.as_str()))?
        .trim();
    if text.is_empty() {
        return None;
    }
    let mut cut: String = text.chars().take(MAX_REASON_CHARS).collect();
    if text.chars().count() > MAX_REASON_CHARS {
        cut.push('…');
    }
    Some(one_line(&cut))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::{json, Value};

    use super::*;
    use crate::llm::stub::{serve, Reply, QUICK};

    fn post(url: &str) -> Result<Value> {
        Client::new(QUICK).post_json("Stub", url, &[("x-test", "1")], &json!({"q": 1}))
    }

    fn message(result: Result<Value>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn the_documented_limits() {
        assert_eq!(Limits::HOSTED.call, Duration::from_secs(120));
        assert_eq!(Limits::HOSTED.connect, Duration::from_secs(10));
        assert_eq!(Limits::OLLAMA.call, Duration::from_secs(300));
        assert_eq!(Limits::OLLAMA.connect, Duration::from_secs(10));
    }

    #[test]
    fn a_success_is_read() {
        let stub = serve(vec![Reply::json(200, r#"{"ok":true}"#)]);
        assert_eq!(post(&stub.url).unwrap(), json!({"ok": true}));
        assert_eq!(stub.hits(), 1);
        assert!(stub.request(0).contains("x-test: 1"));
    }

    #[test]
    fn a_server_that_never_answers_ends_at_the_limit_and_is_not_asked_again() {
        let stub = serve(vec![Reply::Hang, Reply::json(200, "{}")]);
        let start = Instant::now();
        let text = message(post(&stub.url));
        assert!(start.elapsed() < Duration::from_secs(3), "{text}");
        assert!(text.contains("no complete answer within 400 ms"), "{text}");
        assert!(text.contains("not sent again"), "{text}");
        assert_eq!(stub.hits(), 1);
    }

    #[test]
    fn a_reply_that_stops_in_the_body_ends_at_the_limit() {
        let stub = serve(vec![Reply::StallInBody, Reply::json(200, "{}")]);
        let start = Instant::now();
        let text = message(post(&stub.url));
        assert!(start.elapsed() < Duration::from_secs(3), "{text}");
        assert!(text.contains("no complete answer"), "{text}");
        assert_eq!(stub.hits(), 1);
    }

    #[test]
    fn the_reason_of_an_error_is_kept() {
        let body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}}"#;
        let stub = serve(vec![Reply::json(400, body)]);
        let text = message(post(&stub.url));
        assert!(
            text.contains("HTTP 400: Your credit balance is too low"),
            "{text}"
        );
        assert_eq!(stub.hits(), 1, "a 400 is not retried");
    }

    #[test]
    fn the_reason_is_escaped_and_cut() {
        let long = format!("\u{1b}[2Jbad{}", "x".repeat(1000));
        let body = json!({"error": {"message": long}}).to_string();
        let stub = serve(vec![Reply::json(404, &body)]);
        let text = message(post(&stub.url));
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(text.contains("\\u{1b}[2Jbad"), "{text}");
        assert!(text.chars().count() < 500, "{text}");
        assert!(text.ends_with('…'), "{text}");
    }

    #[test]
    fn an_error_without_a_readable_reason_gives_the_status() {
        let stub = serve(vec![Reply::json(403, "<html>no</html>")]);
        let text = message(post(&stub.url));
        assert!(text.ends_with("HTTP 403"), "{text}");
    }

    #[test]
    fn a_string_error_is_read_too() {
        assert_eq!(
            reason(r#"{"error":"model 'x' not found"}"#).as_deref(),
            Some("model 'x' not found")
        );
        assert_eq!(reason(r#"{"error":{"code":1}}"#), None);
        assert_eq!(reason("{}"), None);
    }

    #[test]
    fn too_many_requests_and_server_faults_are_tried_again() {
        for status in [429, 500, 529] {
            let stub = serve(vec![
                Reply::json(status, r#"{"error":{"message":"busy"}}"#),
                Reply::json(200, r#"{"ok":true}"#),
            ]);
            assert_eq!(post(&stub.url).unwrap(), json!({"ok": true}), "{status}");
            assert_eq!(stub.hits(), 2, "{status}");
        }
    }

    #[test]
    fn at_most_two_retries() {
        let busy = || Reply::json(529, r#"{"error":{"message":"Overloaded"}}"#);
        let stub = serve(vec![busy(), busy(), busy(), Reply::json(200, "{}")]);
        let text = message(post(&stub.url));
        assert!(text.contains("HTTP 529: Overloaded"), "{text}");
        assert!(text.contains("after 3 attempts"), "{text}");
        assert_eq!(stub.hits(), 3);
    }

    #[test]
    fn a_short_retry_after_is_waited_for() {
        let stub = serve(vec![
            Reply::json(429, "{}").header("Retry-After", "1"),
            Reply::json(200, r#"{"ok":true}"#),
        ]);
        let start = Instant::now();
        assert_eq!(post(&stub.url).unwrap(), json!({"ok": true}));
        assert!(start.elapsed() >= Duration::from_secs(1));
        assert_eq!(stub.hits(), 2);
    }

    #[test]
    fn a_retry_after_beyond_the_cap_ends_the_call() {
        let stub = serve(vec![
            Reply::json(429, r#"{"error":{"message":"slow down"}}"#).header("Retry-After", "3600"),
            Reply::json(200, "{}"),
        ]);
        let start = Instant::now();
        let text = message(post(&stub.url));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(text.contains("HTTP 429: slow down"), "{text}");
        assert!(text.contains("the provider asks to wait 3600 s"), "{text}");
        assert_eq!(stub.hits(), 1);
    }

    #[test]
    fn an_answer_that_is_not_the_expected_json_is_a_parse_error() {
        let stub = serve(vec![Reply::json(200, "not json")]);
        let text = message(post(&stub.url));
        assert!(text.contains("Stub API response parse failed"), "{text}");
    }

    #[test]
    fn a_closed_port_fails_at_once() {
        let text = message(post("http://127.0.0.1:1"));
        assert!(text.contains("Stub API request failed"), "{text}");
    }
}
