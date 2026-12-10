use crate::builder::ClarityAssessment;
use crate::errors::{AigentError, Result};

pub use crate::llm::{detect_provider, LlmProvider};

/// Derive a skill name using an LLM provider.
///
/// System prompt asks for a kebab-case gerund-form name. If the LLM
/// response is invalid (not kebab-case, too long, empty), returns `Err`
/// so the caller can fall back to the deterministic version.
pub fn llm_derive_name(provider: &dyn LlmProvider, purpose: &str) -> Result<String> {
    let system = "You are a naming assistant. Given a purpose description, derive \
        a kebab-case skill name using gerund form (e.g., 'processing-pdfs', \
        'analyzing-data'). Reply with ONLY the name, no explanation. The name must be \
        lowercase, use only letters, numbers, and hyphens, and be at most 64 characters.";

    let raw = provider.generate(system, purpose)?;
    let name = raw.trim().to_lowercase();

    // Validate: non-empty, only valid chars, ≤ 64 chars.
    if name.is_empty() || name.len() > 64 {
        return Err(AigentError::Build {
            message: "LLM returned invalid name (empty or too long)".to_string(),
        });
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(AigentError::Build {
            message: format!("LLM returned invalid name characters: {name}"),
        });
    }
    if name.starts_with('-') || name.ends_with('-') || name.contains("--") {
        return Err(AigentError::Build {
            message: format!("LLM returned name with invalid hyphen placement: {name}"),
        });
    }

    Ok(name)
}

/// Generate a skill description using an LLM provider.
pub fn llm_generate_description(
    provider: &dyn LlmProvider,
    purpose: &str,
    name: &str,
) -> Result<String> {
    let system = "You are a technical writer. Write a concise skill description \
        in third person. Describe what the skill does and when to use it. Maximum 1024 \
        characters. No quotes or formatting.";
    let user_msg = format!("Skill name: {name}\nPurpose: {purpose}");

    let raw = provider.generate(system, &user_msg)?;
    let desc = raw.trim().to_string();

    if desc.is_empty() {
        return Err(AigentError::Build {
            message: "LLM returned empty description".to_string(),
        });
    }

    // Truncate to 1024 characters (spec limit) if needed.
    if desc.chars().count() > 1024 {
        Ok(desc.chars().take(1024).collect())
    } else {
        Ok(desc)
    }
}

/// Generate a skill body using an LLM provider.
pub fn llm_generate_body(
    provider: &dyn LlmProvider,
    purpose: &str,
    name: &str,
    description: &str,
) -> Result<String> {
    let system = "You are a skill author following the Anthropic agent skill \
        specification. Generate a markdown body for a SKILL.md file. Be concise — only \
        add context the model doesn't already have. Use sections with ## headings. \
        Keep under 100 lines. Do not include frontmatter delimiters (---).";
    let user_msg = format!("Skill name: {name}\nDescription: {description}\nPurpose: {purpose}");

    let raw = provider.generate(system, &user_msg)?;
    let body = strip_body_fence(&raw).to_string();

    if body.is_empty() {
        return Err(AigentError::Build {
            message: "LLM returned empty body".to_string(),
        });
    }

    Ok(body)
}

/// The number of backticks a line starts with (after indentation), and the rest of it.
fn fence_run(line: &str) -> (usize, &str) {
    let line = line.trim();
    let rest = line.trim_start_matches('`');
    (line.len() - rest.len(), rest)
}

/// Remove a Markdown fence that a model put around the whole body.
///
/// The text is kept as it is unless the fence is clearly a wrapper:
///
/// - A fence labelled `markdown` or `md` is one when the code blocks inside it are
///   complete.
/// - A fence without a label is one only when no line inside it is a fence of the
///   same or a greater length, as Markdown requires of a block that holds other
///   blocks. Otherwise the text may be a body that starts and ends with code blocks
///   of its own.
///
/// A fence with any other label is a code block of the body.
fn strip_body_fence(text: &str) -> &str {
    let trimmed = text.trim();
    let Some((first, rest)) = trimmed.split_once('\n') else {
        return trimmed;
    };
    let (open_len, info) = fence_run(first);
    if open_len < 3 {
        return trimmed;
    }
    let labelled = match info.trim().to_ascii_lowercase().as_str() {
        "" => false,
        "markdown" | "md" => true,
        _ => return trimmed,
    };
    // The last line must be a closing fence: backticks only, at least as many.
    let (inner, last) = match rest.rsplit_once('\n') {
        Some((inner, last)) => (inner, last),
        None => ("", rest),
    };
    let (close_len, after) = fence_run(last);
    if close_len < open_len || !after.is_empty() {
        return trimmed;
    }
    if labelled {
        // Inside a wrapper, every block that opens also closes. A fence with a
        // language can only open a block, so one met inside a block is part of it.
        let mut open = false;
        for line in inner.lines() {
            let (run, info) = fence_run(line);
            if run < 3 {
                continue;
            }
            if !open {
                open = true;
            } else if info.is_empty() {
                open = false;
            }
        }
        if open {
            return trimmed;
        }
    } else if inner.lines().any(|line| fence_run(line).0 >= open_len) {
        // Two blocks of the body, or a wrapper: it cannot be told, so nothing is cut.
        return trimmed;
    }
    inner.trim()
}

/// Evaluate purpose clarity using an LLM provider.
pub fn llm_assess_clarity(provider: &dyn LlmProvider, purpose: &str) -> Result<ClarityAssessment> {
    let system = "Evaluate if this purpose description is clear enough to \
        generate an AI agent skill. Reply in JSON: {\"clear\": true/false, \
        \"questions\": [\"question1\", ...]}. If clear, questions should be empty.";

    let raw = provider.generate(system, purpose)?;

    // Parse JSON response.
    #[derive(serde::Deserialize)]
    struct ClarityResponse {
        clear: bool,
        questions: Vec<String>,
    }

    let parsed: ClarityResponse =
        serde_json::from_str(raw.trim()).map_err(|e| AigentError::Build {
            message: format!("LLM clarity response parse failed: {e}"),
        })?;

    Ok(ClarityAssessment {
        clear: parsed.clear,
        questions: parsed.questions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A simple mock provider that returns a pre-configured response.
    struct MockProvider {
        response: String,
    }

    impl MockProvider {
        fn new(response: &str) -> Self {
            Self {
                response: response.to_string(),
            }
        }
    }

    impl LlmProvider for MockProvider {
        fn generate(&self, _system: &str, _user: &str) -> Result<String> {
            Ok(self.response.clone())
        }
    }

    /// A mock provider that always returns an error.
    struct FailingProvider;

    impl LlmProvider for FailingProvider {
        fn generate(&self, _system: &str, _user: &str) -> Result<String> {
            Err(AigentError::Build {
                message: "mock LLM failure".to_string(),
            })
        }
    }

    #[test]
    fn mock_provider_returns_expected_text() {
        let provider = MockProvider::new("hello world");
        let result = provider.generate("system", "user").unwrap();
        assert_eq!(result, "hello world");
    }

    #[test]
    fn llm_name_derivation_falls_back_on_invalid_response() {
        // Provider returns uppercase (invalid).
        let provider = MockProvider::new("NOT-VALID-Name!");
        let result = llm_derive_name(&provider, "Process PDFs");
        assert!(
            result.is_err(),
            "should fail on invalid name so caller can fall back"
        );
    }

    #[test]
    fn llm_description_generation_falls_back_on_error() {
        let provider = FailingProvider;
        let result = llm_generate_description(&provider, "Process PDFs", "processing-pdfs");
        assert!(result.is_err(), "should return error for fallback");
    }

    #[test]
    fn llm_body_generation_falls_back_on_error() {
        let provider = FailingProvider;
        let result = llm_generate_body(&provider, "Process PDFs", "processing-pdfs", "Desc.");
        assert!(result.is_err(), "should return error for fallback");
    }

    #[test]
    fn body_fence_around_the_whole_answer_is_removed() {
        for raw in [
            "```markdown\n# T\n\ntext\n```",
            "```\n# T\n\ntext\n```\n",
            "  ```md\n# T\n\ntext\n```",
        ] {
            let provider = MockProvider::new(raw);
            let body = llm_generate_body(&provider, "p", "n", "d").unwrap();
            assert_eq!(body, "# T\n\ntext", "{raw:?}");
        }
    }

    #[test]
    fn body_fence_keeps_the_code_blocks_inside() {
        let provider = MockProvider::new("```markdown\n# T\n\n```bash\nrun\n```\n```");
        let body = llm_generate_body(&provider, "p", "n", "d").unwrap();
        assert_eq!(body, "# T\n\n```bash\nrun\n```");
    }

    #[test]
    fn body_with_its_own_code_blocks_is_kept() {
        for raw in [
            "# T\n\n```bash\nrun\n```",
            "```bash\nrun\n```\n\ntext\n\n```bash\nrun\n```",
            "```\nrun\n```\ntext\n```sh\nrun\n```\nmore\n```\nx\n```",
        ] {
            let provider = MockProvider::new(raw);
            let body = llm_generate_body(&provider, "p", "n", "d").unwrap();
            assert_eq!(body, raw, "{raw:?}");
        }
    }

    #[test]
    fn body_that_starts_and_ends_with_unlabelled_code_blocks_is_kept() {
        for raw in [
            "```\nfirst\n```\n\nSome text.\n\n```\nlast\n```",
            "```\nfirst\n```\ntext\n```bash\nrun\n```\ntext\n```\nlast\n```",
            "````\nfirst\n````\ntext\n`````\nlast\n`````",
        ] {
            let provider = MockProvider::new(raw);
            let body = llm_generate_body(&provider, "p", "n", "d").unwrap();
            assert_eq!(body, raw, "{raw:?}");
        }
    }

    #[test]
    fn unlabelled_wrapper_with_a_longer_fence_is_removed() {
        for raw in [
            "````\n# T\n\n```bash\nrun\n```\n````",
            "````\n# T\n\n```\nrun\n```\n\ntext\n\n```\nrun\n```\n`````",
        ] {
            let provider = MockProvider::new(raw);
            let body = llm_generate_body(&provider, "p", "n", "d").unwrap();
            assert!(body.starts_with("# T\n\n```"), "{raw:?}: {body:?}");
            assert!(body.ends_with("run\n```"), "{raw:?}: {body:?}");
        }
    }

    #[test]
    fn a_fence_that_is_not_closed_is_kept() {
        for raw in [
            "```markdown\n# T\n\ntext",
            "````\n# T\n```",
            "```\n# T\n``` trailing",
        ] {
            let provider = MockProvider::new(raw);
            let body = llm_generate_body(&provider, "p", "n", "d").unwrap();
            assert_eq!(body, raw, "{raw:?}");
        }
    }

    #[test]
    fn body_that_is_only_a_fence_is_an_error() {
        let provider = MockProvider::new("```markdown\n```");
        assert!(llm_generate_body(&provider, "p", "n", "d").is_err());
    }

    #[test]
    fn llm_clarity_assessment_falls_back_on_parse_error() {
        // Provider returns non-JSON.
        let provider = MockProvider::new("this is not json");
        let result = llm_assess_clarity(&provider, "Process PDFs");
        assert!(
            result.is_err(),
            "should fail to parse non-JSON, allowing fallback"
        );
    }
}
