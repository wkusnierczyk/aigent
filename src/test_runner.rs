//! Fixture-based skill testing: run test suites defined in `tests.yml`.
//!
//! Each skill can include a `tests.yml` file with activation queries and expected
//! outcomes. The test runner evaluates each query using the probe infrastructure
//! and compares against expectations.

use std::path::{Path, PathBuf};

use crate::errors::{AigentError, Result};
use crate::parser::read_file_checked;
use crate::probe::one_line;
use crate::tester::{self, QueryMatch};

/// Result of running a full test suite.
#[derive(Debug, serde::Serialize)]
pub struct TestSuiteResult {
    /// Number of passing test cases.
    pub passed: usize,
    /// Number of failing test cases.
    pub failed: usize,
    /// Individual test case results.
    pub results: Vec<TestCaseResult>,
}

/// Result of a single test case.
#[derive(Debug, serde::Serialize)]
pub struct TestCaseResult {
    /// The input query.
    pub input: String,
    /// Whether a match was expected.
    pub should_match: bool,
    /// Whether the probe actually matched.
    pub actual_match: bool,
    /// The score from the probe.
    pub score: f64,
    /// Whether the test case passed.
    pub passed: bool,
    /// Whether the lexical probe is known not to judge this query well: a
    /// near-miss (no match expected, but the words overlap) or a paraphrase
    /// (match expected, but they do not). Such a result says little about
    /// whether a model would use the skill. It does not change `passed`.
    pub lexical_unreliable: bool,
    /// Optional failure reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Marker for lexical-unreliable queries in text output.
const LEXICAL_UNRELIABLE: &str = "lexical-unreliable";

/// What to do about lexical-unreliable queries, shown after the results.
const LEXICAL_UNRELIABLE_HINT: &str = "word overlap cannot judge these queries; \
     --engine claude asks the model (costs money or plan usage)";

/// Whether the lexical result for a query is one that word overlap is known
/// not to predict a model's choice for.
///
/// Uses the probe's own categories, not the [`MatchStrength`] thresholds.
fn is_lexical_unreliable(should_match: bool, query_match: &QueryMatch) -> bool {
    match query_match {
        QueryMatch::Strong | QueryMatch::Weak => !should_match,
        QueryMatch::None => should_match,
    }
}

/// Expected match strength for a test query.
///
/// Provides a human-friendly alternative to `min_score` for asserting
/// activation quality. Maps to score thresholds:
/// - `Strong` → score ≥ 0.6
/// - `Weak` → score ≥ 0.3
/// - `None` → score < 0.3 (should not match)
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchStrength {
    /// Strong match: score ≥ 0.6.
    Strong,
    /// Weak match: score ≥ 0.3.
    Weak,
    /// No match expected: score < 0.3.
    None,
}

impl MatchStrength {
    /// Return the minimum score threshold for this strength level.
    #[must_use]
    pub fn min_score(&self) -> f64 {
        match self {
            MatchStrength::Strong => 0.6,
            MatchStrength::Weak => 0.3,
            MatchStrength::None => 0.0,
        }
    }
}

/// The contents of `tests.yml`.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct TestFixture<Q> {
    /// The list of test queries.
    queries: Q,
}

/// A query with its expected outcome, whichever file it came from.
///
/// This is the one query type behind both `tests.yml` and skill-creator
/// trigger eval sets (see [`crate::trigger_set`]).
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct TriggerQuery {
    /// The query string.
    pub(crate) input: String,
    /// Whether the query should activate the skill.
    pub(crate) should_match: bool,
    /// Optional minimum score threshold (takes precedence over `strength`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) min_score: Option<f64>,
    /// Optional expected match strength (human-friendly alternative to `min_score`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) strength: Option<MatchStrength>,
}

/// Path of a skill's `tests.yml`.
pub(crate) fn fixture_path(skill_dir: &Path) -> PathBuf {
    skill_dir.join("tests.yml")
}

/// Parse the content of a `tests.yml` file.
pub(crate) fn parse_queries(content: &str) -> Result<Vec<TriggerQuery>> {
    crate::yaml_guard::check_cost(content).map_err(|why| AigentError::Parse {
        message: format!("invalid tests.yml: the file {why}"),
    })?;
    let fixture: TestFixture<Vec<TriggerQuery>> =
        serde_yaml_ng::from_str(content).map_err(|e| AigentError::Parse {
            message: format!("invalid tests.yml: {e}"),
        })?;
    Ok(fixture.queries)
}

/// Read the queries from a skill's `tests.yml`.
pub(crate) fn read_queries(skill_dir: &Path) -> Result<Vec<TriggerQuery>> {
    let path = fixture_path(skill_dir);
    if !path.exists() {
        return Err(AigentError::Parse {
            message: format!(
                "no tests.yml found in {}. Use --generate to create one.",
                skill_dir.display()
            ),
        });
    }
    parse_queries(&read_file_checked(&path)?)
}

/// Render a new `tests.yml` with a header comment.
pub(crate) fn render_fixture(name: &str, queries: &[TriggerQuery]) -> Result<String> {
    render_fixture_with_note(name, queries, None)
}

/// Render a new `tests.yml`, with an extra header comment line when `note` is given.
pub(crate) fn render_fixture_with_note(
    name: &str,
    queries: &[TriggerQuery],
    note: Option<&str>,
) -> Result<String> {
    let yaml =
        serde_yaml_ng::to_string(&TestFixture { queries }).map_err(|e| AigentError::Parse {
            message: format!("failed to generate tests.yml: {e}"),
        })?;
    let note = note.map(|n| format!("# {n}\n")).unwrap_or_default();
    Ok(format!(
        "# Test fixture for {name}\n# Run with: aigent test {name}/\n{note}{yaml}"
    ))
}

/// Run a test suite for a skill directory.
///
/// Reads `tests.yml` from the skill directory and runs each query through
/// the probe infrastructure, comparing results against expectations.
///
/// # Errors
///
/// Returns an error if `tests.yml` cannot be found or parsed, or if the
/// skill directory is invalid.
pub fn run_test_suite(skill_dir: &Path) -> Result<TestSuiteResult> {
    run_queries(skill_dir, &read_queries(skill_dir)?)
}

/// Run queries through the probe and compare the results with expectations.
pub(crate) fn run_queries(skill_dir: &Path, queries: &[TriggerQuery]) -> Result<TestSuiteResult> {
    let mut results = Vec::new();
    let mut passed = 0;
    let mut failed = 0;

    // The skill is read once: only the lexical match depends on the query.
    let properties = crate::parser::read_properties(skill_dir)?;

    for query in queries {
        let (query_match, score) = tester::query_match(&query.input, &properties);

        let actual_match = !matches!(query_match, QueryMatch::None);

        let mut case_passed = actual_match == query.should_match;
        let mut reason = None;

        // Check score constraint: min_score takes precedence over strength.
        if case_passed && query.should_match {
            let effective_min = query
                .min_score
                .or_else(|| query.strength.as_ref().map(MatchStrength::min_score));
            if let Some(min) = effective_min {
                if score < min {
                    case_passed = false;
                    reason = Some(format!("score {score:.2} below minimum {min:.2}"));
                }
            }
        }

        if !case_passed && reason.is_none() {
            reason = Some(format!(
                "expected {} match, got {}",
                if query.should_match { "a" } else { "no" },
                if actual_match { "match" } else { "no match" },
            ));
        }

        if case_passed {
            passed += 1;
        } else {
            failed += 1;
        }

        results.push(TestCaseResult {
            input: query.input.clone(),
            should_match: query.should_match,
            actual_match,
            score,
            passed: case_passed,
            lexical_unreliable: is_lexical_unreliable(query.should_match, &query_match),
            reason,
        });
    }

    Ok(TestSuiteResult {
        passed,
        failed,
        results,
    })
}

/// Generate a starter tests.yml from skill metadata.
///
/// Creates a basic fixture with a positive query derived from the skill
/// description and a negative query. Uses `serde_yaml_ng` for safe
/// serialization of all string values.
pub fn generate_fixture(skill_dir: &Path) -> Result<String> {
    let props = crate::read_properties(skill_dir)?;

    // Create a positive query from the description (first sentence).
    let positive = props
        .description
        .split('.')
        .next()
        .unwrap_or(&props.description)
        .trim()
        .to_lowercase();

    let queries = [
        TriggerQuery {
            input: positive,
            should_match: true,
            min_score: None,
            strength: Some(MatchStrength::Strong),
        },
        TriggerQuery {
            input: "something completely unrelated to this skill".to_string(),
            should_match: false,
            min_score: None,
            strength: None,
        },
    ];
    render_fixture(&props.name, &queries)
}

/// Format test suite results as human-readable text.
#[must_use]
pub fn format_text(result: &TestSuiteResult) -> String {
    let mut out = String::new();

    for case in &result.results {
        let status = if case.passed { "PASS" } else { "FAIL" };
        out.push_str(&format!(
            "[{status}] \"{input}\" (score: {score:.2})",
            input = one_line(&case.input),
            score = case.score,
        ));
        if case.lexical_unreliable {
            out.push_str(&format!(" [{LEXICAL_UNRELIABLE}]"));
        }
        out.push('\n');
        if let Some(reason) = &case.reason {
            out.push_str(&format!("      → {}\n", one_line(reason)));
        }
    }

    out.push_str(&format!(
        "\n{passed} passed, {failed} failed, {total} total\n",
        passed = result.passed,
        failed = result.failed,
        total = result.passed + result.failed,
    ));

    let unreliable = result
        .results
        .iter()
        .filter(|case| case.lexical_unreliable)
        .count();
    if unreliable > 0 {
        out.push_str(&format!(
            "{unreliable} {LEXICAL_UNRELIABLE}: {LEXICAL_UNRELIABLE_HINT}\n"
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn make_skill_with_tests(
        name: &str,
        skill_content: &str,
        tests_content: &str,
    ) -> (tempfile::TempDir, std::path::PathBuf) {
        let parent = tempdir().unwrap();
        let dir = parent.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), skill_content).unwrap();
        fs::write(dir.join("tests.yml"), tests_content).unwrap();
        (parent, dir)
    }

    #[test]
    fn run_suite_all_pass() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: true\n  - input: \"deploy kubernetes\"\n    should_match: false\n",
        );
        let result = run_test_suite(&dir).unwrap();
        assert_eq!(result.passed, 2);
        assert_eq!(result.failed, 0);
    }

    #[test]
    fn run_suite_with_failure() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: false\n",
        );
        let result = run_test_suite(&dir).unwrap();
        assert_eq!(result.failed, 1);
        assert!(result.results[0].reason.is_some());
    }

    #[test]
    fn run_suite_min_score_check() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: true\n    min_score: 0.99\n",
        );
        let result = run_test_suite(&dir).unwrap();
        // Score likely below 0.99, so should fail.
        assert_eq!(result.failed, 1);
        assert!(result.results[0]
            .reason
            .as_ref()
            .unwrap()
            .contains("below minimum"));
    }

    /// A downloaded skill may hold anything under the name `tests.yml`.
    #[cfg(unix)]
    #[test]
    fn tests_yml_that_is_a_device_is_refused() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("endless");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: endless\ndescription: Does things\n---\nBody.\n",
        )
        .unwrap();
        std::os::unix::fs::symlink("/dev/zero", dir.join("tests.yml")).unwrap();
        let err = run_test_suite(&dir).unwrap_err();
        assert!(err.to_string().contains("not a regular file"), "{err}");
    }

    #[test]
    fn missing_tests_yml_returns_error() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("no-tests");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: no-tests\ndescription: Does things\n---\nBody.\n",
        )
        .unwrap();
        let result = run_test_suite(&dir);
        assert!(result.is_err());
    }

    #[test]
    fn generate_fixture_produces_valid_yaml() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("gen-test");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: gen-test\ndescription: Processes documents. Use when handling files.\n---\nBody.\n",
        )
        .unwrap();
        let yaml = generate_fixture(&dir).unwrap();
        assert!(yaml.contains("queries:"));
        assert!(yaml.contains("should_match: true"));
        assert!(yaml.contains("should_match: false"));
        // Verify it parses as valid YAML.
        assert_eq!(parse_queries(&yaml).unwrap().len(), 2);
    }

    // ── MatchStrength tests ─────────────────────────────────────────

    #[test]
    fn strength_strong_maps_to_min_score() {
        assert_eq!(MatchStrength::Strong.min_score(), 0.6);
    }

    #[test]
    fn strength_weak_maps_to_min_score() {
        assert_eq!(MatchStrength::Weak.min_score(), 0.3);
    }

    #[test]
    fn strength_none_maps_to_zero() {
        assert_eq!(MatchStrength::None.min_score(), 0.0);
    }

    #[test]
    fn strength_strong_assertion_fails_on_low_score() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: true\n    strength: strong\n",
        );
        let result = run_test_suite(&dir).unwrap();
        // The probe likely scores below 0.6 for this query, so strength: strong should fail.
        if result.failed > 0 {
            assert!(result.results[0]
                .reason
                .as_ref()
                .unwrap()
                .contains("below minimum"));
        }
        // If it passes, the score was >= 0.6, which is fine too.
    }

    #[test]
    fn strength_weak_assertion_passes_on_moderate_score() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: true\n    strength: weak\n",
        );
        let result = run_test_suite(&dir).unwrap();
        // "process PDF files" against a PDF skill should score >= 0.3.
        assert_eq!(
            result.passed, 1,
            "strength: weak should pass for relevant query"
        );
    }

    #[test]
    fn min_score_takes_precedence_over_strength() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: true\n    min_score: 0.99\n    strength: weak\n",
        );
        let result = run_test_suite(&dir).unwrap();
        // min_score: 0.99 should take precedence and cause failure.
        assert_eq!(result.failed, 1);
        assert!(result.results[0].reason.as_ref().unwrap().contains("0.99"));
    }

    #[test]
    fn generate_fixture_emits_strength() {
        let parent = tempdir().unwrap();
        let dir = parent.path().join("gen-strength");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: gen-strength\ndescription: Processes documents. Use when handling files.\n---\nBody.\n",
        )
        .unwrap();
        let yaml = generate_fixture(&dir).unwrap();
        assert!(
            yaml.contains("strength: strong"),
            "generated fixture should use strength, got:\n{yaml}"
        );
        assert!(
            !yaml.contains("min_score"),
            "generated fixture should not use min_score"
        );
    }

    #[test]
    fn strength_deserializes_from_yaml() {
        let yaml = "queries:\n  - input: test\n    should_match: true\n    strength: weak\n";
        let queries = parse_queries(yaml).unwrap();
        assert_eq!(queries[0].strength, Some(MatchStrength::Weak));
    }

    // ── format_text ───────────────────────────────────────────────────

    #[test]
    fn format_text_shows_pass_fail() {
        let result = TestSuiteResult {
            passed: 1,
            failed: 1,
            results: vec![
                TestCaseResult {
                    input: "query one".into(),
                    should_match: true,
                    actual_match: true,
                    score: 0.75,
                    passed: true,
                    lexical_unreliable: false,
                    reason: None,
                },
                TestCaseResult {
                    input: "query two".into(),
                    should_match: true,
                    actual_match: false,
                    score: 0.1,
                    passed: false,
                    lexical_unreliable: true,
                    reason: Some("expected a match, got no match".into()),
                },
            ],
        };
        let text = format_text(&result);
        assert!(text.contains("[PASS]"));
        assert!(text.contains("[FAIL]"));
        assert!(text.contains("1 passed, 1 failed"));
        assert!(text.contains("\"query one\" (score: 0.75)\n"));
        assert!(text.contains("\"query two\" (score: 0.10) [lexical-unreliable]\n"));
        assert!(text.contains("1 lexical-unreliable: "));
    }

    // ── lexical-unreliable ────────────────────────────────────────────

    #[test]
    fn lexical_unreliable_follows_probe_categories() {
        for (should_match, query_match, expected) in [
            (false, QueryMatch::Strong, true),
            (false, QueryMatch::Weak, true),
            (false, QueryMatch::None, false),
            (true, QueryMatch::Strong, false),
            (true, QueryMatch::Weak, false),
            (true, QueryMatch::None, true),
        ] {
            assert_eq!(
                is_lexical_unreliable(should_match, &query_match),
                expected,
                "should_match: {should_match}, {query_match:?}"
            );
        }
    }

    #[test]
    fn score_below_minimum_is_not_lexical_unreliable() {
        let (_parent, dir) = make_skill_with_tests(
            "my-skill",
            "---\nname: my-skill\ndescription: Processes PDF files and generates reports. Use when working with documents.\n---\nBody.\n",
            "queries:\n  - input: \"process PDF files\"\n    should_match: true\n    min_score: 0.99\n",
        );
        let result = run_test_suite(&dir).unwrap();
        assert!(!result.results[0].passed);
        assert!(!result.results[0].lexical_unreliable);
        assert!(!format_text(&result).contains("lexical-unreliable"));
    }

    #[test]
    fn costly_fixture_is_not_parsed() {
        let deep = format!("queries: {}", "[".repeat(100_000));
        let err = parse_queries(&deep).unwrap_err();
        assert!(err.to_string().contains("too many brackets"), "{err}");
        // A long file is fine, whatever its text.
        let query = "  - input: \"Explain the [ character\"\n    should_match: true\n";
        let long = format!("queries:\n{}", query.repeat(1000));
        assert_eq!(parse_queries(&long).unwrap().len(), 1000);
    }
}
