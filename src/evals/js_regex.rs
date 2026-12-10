//! Finding regular expressions that JavaScript cannot compile.
//!
//! Graders use JavaScript's dialect, which accepts patterns the `regex` crate
//! rejects (look-around, back-references) and the other way round, so compiling
//! with that crate says nothing. Only faults that every JavaScript engine rejects
//! are reported here; anything else passes.

/// Says why JavaScript rejects the pattern, or `None` when nothing is certain.
pub(super) fn find_fault(pattern: &str, flags: &str) -> Option<&'static str> {
    // One pass: `flags` can be as long as a file may be.
    let mut seen = std::collections::HashSet::new();
    if !flags.chars().all(|f| seen.insert(f)) {
        return Some("a flag is given twice");
    }
    let unicode_sets = flags.contains('v');
    if unicode_sets && flags.contains('u') {
        return Some("the flags u and v cannot be combined");
    }
    // The v flag changes how `[...]` is read.
    if unicode_sets {
        return None;
    }

    let chars: Vec<char> = pattern.chars().collect();
    let mut depth = 0usize;
    // True where there is nothing yet for `*`, `+` or `?` to repeat.
    let mut at_start = true;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        let was_start = at_start;
        at_start = false;
        match c {
            '\\' => {
                i += 1;
                if i == chars.len() {
                    return Some("it ends with a single backslash");
                }
            }
            '[' => {
                i += 1;
                while chars.get(i).is_some_and(|c| *c != ']') {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
                if i >= chars.len() {
                    return Some("a `[` is not closed");
                }
            }
            '(' => {
                depth += 1;
                at_start = true;
                if chars.get(i + 1) == Some(&'?') {
                    match group_prefix_end(&chars, i + 2) {
                        Ok(end) => i = end,
                        Err(fault) => return Some(fault),
                    }
                }
            }
            ')' => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return Some("a `)` has no matching `(`"),
            },
            '|' => at_start = true,
            '*' | '+' | '?' if was_start => return Some("there is nothing to repeat"),
            _ => {}
        }
        i += 1;
    }
    (depth > 0).then_some("a `(` is not closed")
}

/// Returns the index of the last character of a group's `(?...` prefix, given the
/// index after the question mark.
fn group_prefix_end(chars: &[char], start: usize) -> Result<usize, &'static str> {
    match chars.get(start) {
        Some(':' | '=' | '!') => Ok(start),
        Some('<') => match chars.get(start + 1) {
            Some('=' | '!') => Ok(start + 1),
            _ => chars[start..]
                .iter()
                .position(|c| *c == '>')
                .map(|len| start + len)
                .ok_or("a group name is not closed"),
        },
        _ => {
            let letters = chars[start..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic() || **c == '-')
                .count();
            match chars.get(start + letters) {
                // `(?i:...)` is recent JavaScript, so older engines decide.
                Some(':') if letters > 0 => Ok(start + letters),
                Some(')') if letters > 0 => {
                    Err("inline flags such as `(?i)` are not JavaScript; use `flags`")
                }
                _ => Err("`(?` is not followed by a group type JavaScript knows"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::find_fault;

    #[test]
    fn accepts_what_javascript_accepts() {
        for pattern in [
            "",
            "30",
            r"a\(b",
            r"\(?i\)",
            r"(\(?i)",
            "[(?i)]",
            "[]a]?",
            "[^]",
            r"[\]]",
            "(?=a)(?!b)(?<=c)(?<!d)",
            r"(?<year>\d+)-\k<year>",
            "(?:a|b)*?",
            "{",
            "a{2,}?",
            "(a)\\1",
            "]",
            "|a",
        ] {
            assert_eq!(find_fault(pattern, ""), None, "{pattern:?}");
        }
        assert_eq!(find_fault("x", "gim"), None);
        assert_eq!(find_fault("[[a]&&[b]]", "v"), None);
    }

    #[test]
    fn rejects_what_javascript_rejects() {
        for pattern in [
            "(",
            "a)",
            "[a",
            r"[a\]",
            "a\\",
            "(?i)total",
            "(?P<name>a)",
            "(?#note)",
            "(?>a)",
            "(?<name",
            "*.md",
            "(+a)",
            "a|?",
        ] {
            assert!(find_fault(pattern, "").is_some(), "{pattern:?}");
        }
        assert!(find_fault("x", "ii").is_some());
        assert!(find_fault("x", "uv").is_some());
    }
}
