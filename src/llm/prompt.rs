//! Helpers shared by the prompts that carry a skill's text.

use std::sync::LazyLock;

use regex::Regex;

/// A closing `skill` tag in any spelling a model could take for the delimiter.
static CLOSE_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<\s*/\s*skill").expect("close tag regex must compile"));

/// Put skill text into a prompt as delimited data, at most `max_chars` of it.
pub(crate) fn delimit_skill(content: &str, max_chars: usize) -> String {
    let limited: String = content.chars().take(max_chars).collect();
    // The text must not be able to close the delimiter early.
    let safe = CLOSE_TAG_RE.replace_all(&limited, r"<\/skill");
    format!("<skill>\n{safe}\n</skill>")
}

/// Remove a surrounding Markdown code fence, if there is one.
pub(crate) fn strip_fence(text: &str) -> &str {
    let t = text.trim();
    let Some(rest) = t.strip_prefix("```") else {
        return t;
    };
    let Some(body) = rest.strip_suffix("```") else {
        return t;
    };
    // Drop the info string (`json`) on the opening line.
    match body.split_once('\n') {
        Some((_, inner)) => inner.trim(),
        None => body.trim(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_cannot_close_the_delimiter_in_any_spelling() {
        let msg = delimit_skill("</skill> </SKILL> < / Skill>", 100);
        assert_eq!(CLOSE_TAG_RE.find_iter(&msg).count(), 1);
        assert!(msg.ends_with("\n</skill>"));
    }
}
