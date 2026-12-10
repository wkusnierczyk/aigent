//! Cross-skill conflict detection for skill collections.
//!
//! Analyzes collections of skills for potential conflicts: name collisions,
//! description similarity, and token budget overruns. Uses diagnostic codes
//! C001–C003.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::diagnostics::{Diagnostic, Severity, C001, C002, C003};
use crate::prompt::{estimate_tokens, SkillEntry};

/// Default similarity threshold for description overlap detection.
///
/// Two skills with a Jaccard similarity at or above this threshold are flagged
/// as potentially conflicting. This is a heuristic value; library callers can
/// choose another with [`detect_conflicts_with_threshold`].
const DEFAULT_SIMILARITY_THRESHOLD: f64 = 0.7;

/// Token budget warning threshold.
///
/// Total estimated token usage above this threshold triggers a C003 warning.
const TOKEN_BUDGET_THRESHOLD: usize = 4000;

/// The most description overlaps (C002) reported one by one.
///
/// A collection in which many skills share a description has a finding for
/// every pair of them; the rest are counted in one closing C002 diagnostic.
pub const MAX_OVERLAP_FINDINGS: usize = 50;

/// Detect conflicts across a collection of skills.
///
/// Runs three checks:
/// - C001: Name collisions (same name in different locations), one finding for
///   each name, with the locations
/// - C002: Description similarity above threshold, at most
///   [`MAX_OVERLAP_FINDINGS`] pairs and a count of the rest
/// - C003: Total token budget exceeded
///
/// Entries with the same `location` are one skill: a folder given twice does not
/// collide with itself.
///
/// # Arguments
///
/// * `entries` - Skill entries to check
///
/// # Returns
///
/// A list of warning diagnostics. Empty means no conflicts detected.
#[must_use]
pub fn detect_conflicts(entries: &[SkillEntry]) -> Vec<Diagnostic> {
    detect_conflicts_with_threshold(entries, DEFAULT_SIMILARITY_THRESHOLD)
}

/// Detect conflicts with a custom similarity threshold.
///
/// Same as [`detect_conflicts`] but allows overriding the Jaccard similarity
/// threshold for C002 checks.
#[must_use]
pub fn detect_conflicts_with_threshold(
    entries: &[SkillEntry],
    similarity_threshold: f64,
) -> Vec<Diagnostic> {
    // A skill listed twice is still one skill.
    let mut seen: HashSet<&str> = HashSet::new();
    let entries: Vec<&SkillEntry> = entries
        .iter()
        .filter(|e| seen.insert(e.location.as_str()))
        .collect();

    let mut diags = Vec::new();
    diags.extend(check_name_collisions(&entries));
    diags.extend(check_description_similarity(&entries, similarity_threshold));
    diags.extend(check_token_budget(&entries));
    diags
}

/// C001: Check for name collisions across skill directories.
///
/// One diagnostic for each name that several skills have, in the order of the
/// names, with the locations in the order given.
fn check_name_collisions(entries: &[&SkillEntry]) -> Vec<Diagnostic> {
    let mut locations: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in entries {
        locations
            .entry(entry.name.as_str())
            .or_default()
            .push(entry.location.as_str());
    }

    locations
        .into_iter()
        .filter(|(_, places)| places.len() > 1)
        .map(|(name, places)| {
            Diagnostic::new(
                Severity::Warning,
                C001,
                format!(
                    "name collision: '{name}' appears in {} locations: {}",
                    places.len(),
                    places.join(", ")
                ),
            )
            .with_field("name")
            .with_suggestion("Rename one of the conflicting skills")
        })
        .collect()
}

/// C002: Check for description similarity between skills.
///
/// Uses Jaccard similarity (word overlap ratio) to detect skills that
/// might trigger on the same queries.
///
/// Comparing every pair costs time that grows with the square of the number of
/// skills, so only pairs that can reach the threshold are compared:
/// - Each description is turned once into a sorted list of word numbers, rare
///   words first.
/// - Two descriptions at or above the threshold share a word among the first few
///   of each list (its *prefix*: all but the share of the list that the threshold
///   requires to be common). An index from those words to the skills finds the
///   candidates; a pair that shares no such word is never looked at.
/// - A candidate whose sizes alone keep it under the threshold is dropped: the
///   similarity of two sets is at most the smaller size over the larger.
///
/// The findings are those of comparing every pair, in the same order. At most
/// [`MAX_OVERLAP_FINDINGS`] pairs are reported, followed by a count of the rest.
fn check_description_similarity(entries: &[&SkillEntry], threshold: f64) -> Vec<Diagnostic> {
    // Nothing is at or above a threshold that is not a number.
    if threshold.is_nan() {
        return Vec::new();
    }
    let token_sets = ranked_token_sets(entries);
    let n = entries.len();

    // Without a positive threshold every pair is a finding, and there is no prefix.
    let every_pair = threshold <= 0.0;
    let mut index: HashMap<u32, Vec<usize>> = HashMap::new();
    if !every_pair {
        for (i, set) in token_sets.iter().enumerate() {
            for word in &set[..prefix_len(set.len(), threshold)] {
                index.entry(*word).or_default().push(i);
            }
        }
    }

    let mut diags = Vec::new();
    let mut not_shown = 0usize;
    // `seen[j] == i + 1` once `j` is a candidate for `i`.
    let mut seen = vec![0usize; n];
    let mut candidates: Vec<usize> = Vec::new();
    for i in 0..n {
        let a = &token_sets[i];
        candidates.clear();
        if every_pair {
            candidates.extend((i + 1)..n);
        } else {
            for word in &a[..prefix_len(a.len(), threshold)] {
                for &j in index.get(word).map_or(&[][..], Vec::as_slice) {
                    if j > i && seen[j] != i + 1 {
                        seen[j] = i + 1;
                        candidates.push(j);
                    }
                }
            }
            candidates.sort_unstable();
        }
        for &j in &candidates {
            let b = &token_sets[j];
            let (small, large) = if a.len() <= b.len() {
                (a.len(), b.len())
            } else {
                (b.len(), a.len())
            };
            if large > 0 && (small as f64 / large as f64) < threshold {
                continue;
            }
            let sim = jaccard_sorted(a, b);
            if sim < threshold {
                continue;
            }
            if diags.len() >= MAX_OVERLAP_FINDINGS {
                not_shown += 1;
                continue;
            }
            diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    C002,
                    format!(
                        "description overlap ({:.0}%): '{}' and '{}'",
                        sim * 100.0,
                        entries[i].name,
                        entries[j].name,
                    ),
                )
                .with_field("description")
                .with_suggestion("Differentiate descriptions to avoid activation conflicts"),
            );
        }
    }

    if not_shown > 0 {
        diags.push(
            Diagnostic::new(
                Severity::Warning,
                C002,
                format!(
                    "description overlap: {not_shown} more pair(s) not shown \
                     (the first {MAX_OVERLAP_FINDINGS} are listed)"
                ),
            )
            .with_field("description")
            .with_suggestion("Differentiate descriptions to avoid activation conflicts"),
        );
    }

    diags
}

/// The words of each description as a sorted list of distinct numbers. A word's
/// number is its rank by the number of descriptions that have it, rare words
/// first, so that the start of a list holds the words that few others share.
fn ranked_token_sets(entries: &[&SkillEntry]) -> Vec<Vec<u32>> {
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut frequency: Vec<u32> = Vec::new();
    let sets: Vec<Vec<u32>> = entries
        .iter()
        .map(|e| {
            tokenize(&e.description)
                .into_iter()
                .map(|word| {
                    let next = frequency.len() as u32;
                    let id = *ids.entry(word).or_insert(next);
                    if id == next {
                        frequency.push(0);
                    }
                    frequency[id as usize] += 1;
                    id
                })
                .collect()
        })
        .collect();

    let mut by_frequency: Vec<u32> = (0..frequency.len() as u32).collect();
    by_frequency.sort_unstable_by_key(|id| (frequency[*id as usize], *id));
    let mut rank = vec![0u32; frequency.len()];
    for (position, id) in by_frequency.into_iter().enumerate() {
        rank[id as usize] = position as u32;
    }

    sets.into_iter()
        .map(|set| {
            let mut ranks: Vec<u32> = set.into_iter().map(|id| rank[id as usize]).collect();
            ranks.sort_unstable();
            ranks
        })
        .collect()
}

/// How many of the first words of a list of `len` must be indexed, so that every
/// list with a similarity of `threshold` or more shares one of them.
///
/// Such a pair has at least `ceil(threshold × len)` words in common, and the
/// first of the common words (in the one order that all lists have) cannot come
/// after that many others in either list. The small allowance keeps a product
/// that is a whole number from being rounded up to the next one; a longer prefix
/// is always safe.
fn prefix_len(len: usize, threshold: f64) -> usize {
    let required = (threshold * len as f64 - 1e-9).ceil().max(1.0) as usize;
    (len + 1).saturating_sub(required).min(len)
}

/// Jaccard similarity of two sorted lists of distinct numbers. 0.0 if both are empty.
fn jaccard_sorted(a: &[u32], b: &[u32]) -> f64 {
    let (mut i, mut j, mut common) = (0, 0, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = a.len() + b.len() - common;
    if union == 0 {
        0.0
    } else {
        common as f64 / union as f64
    }
}

/// C003: Check total token budget across all skills.
fn check_token_budget(entries: &[&SkillEntry]) -> Vec<Diagnostic> {
    let total: usize = entries.iter().map(|e| estimate_entry_tokens(e)).sum();

    if total > TOKEN_BUDGET_THRESHOLD {
        vec![
            Diagnostic::new(
                Severity::Warning,
                C003,
                format!(
                    "total estimated tokens ({total}) exceed budget threshold ({TOKEN_BUDGET_THRESHOLD})"
                ),
            )
            .with_field("collection")
            .with_suggestion("Remove or consolidate skills to reduce token usage"),
        ]
    } else {
        vec![]
    }
}

/// Estimate tokens for a single skill entry.
///
/// Estimates from name + description only, since those are the fields
/// injected into the system prompt. The full SKILL.md body is not
/// part of `SkillEntry`.
fn estimate_entry_tokens(entry: &SkillEntry) -> usize {
    estimate_tokens(&entry.name) + estimate_tokens(&entry.description)
}

/// Tokenize a string into a set of lowercased words.
///
/// Splits on whitespace, trims non-alphanumeric characters, lowercases,
/// and collects into a `HashSet`.
fn tokenize(s: &str) -> HashSet<String> {
    s.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Compute Jaccard similarity between two pre-tokenized sets (the plain form that
/// the tests compare [`jaccard_sorted`] with).
///
/// Returns 0.0 if both sets are empty.
#[cfg(test)]
fn jaccard_from_sets(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    let intersection = a.intersection(b).count();
    let union = a.union(b).count();
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compute Jaccard similarity between two strings (test-only convenience).
    ///
    /// Wrapper around [`tokenize`] and [`jaccard_from_sets`].
    fn jaccard_similarity(a: &str, b: &str) -> f64 {
        let set_a = tokenize(a);
        let set_b = tokenize(b);
        jaccard_from_sets(&set_a, &set_b)
    }

    /// Create a SkillEntry for testing.
    fn make_entry(name: &str, description: &str) -> SkillEntry {
        SkillEntry {
            name: name.to_string(),
            description: description.to_string(),
            location: format!("skills/{name}"),
        }
    }

    // ── C001: Name collisions ────────────────────────────────────────

    #[test]
    fn c001_duplicate_names() {
        let mut entries = vec![
            make_entry("my-skill", "First skill"),
            make_entry("my-skill", "Second skill"),
        ];
        entries[1].location = "other/my-skill".to_string();
        let diags = detect_conflicts(&entries);
        assert!(
            diags.iter().any(|d| d.code == C001),
            "expected C001 for duplicate names, got: {diags:?}",
        );
    }

    #[test]
    fn c001_names_the_locations_once_for_each_name() {
        let mut entries = vec![
            make_entry("my-skill", "First skill"),
            make_entry("my-skill", "Second skill about other things entirely"),
            make_entry("my-skill", "Third one, unlike the rest of them here"),
        ];
        entries[0].location = "a/my-skill/SKILL.md".to_string();
        entries[1].location = "b/my-skill/SKILL.md".to_string();
        entries[2].location = "c/my-skill/SKILL.md".to_string();
        let diags = detect_conflicts(&entries);
        let c001: Vec<_> = diags.iter().filter(|d| d.code == C001).collect();
        assert_eq!(c001.len(), 1, "one finding for the name: {c001:?}");
        assert_eq!(
            c001[0].message,
            "name collision: 'my-skill' appears in 3 locations: a/my-skill/SKILL.md, \
             b/my-skill/SKILL.md, c/my-skill/SKILL.md"
        );
    }

    #[test]
    fn same_location_twice_is_one_skill() {
        let entry = make_entry("my-skill", "Formats and lints source code files");
        let diags = detect_conflicts(&[entry.clone(), entry]);
        assert!(
            diags.is_empty(),
            "a skill does not conflict with itself: {diags:?}"
        );
    }

    #[test]
    fn c002_is_capped_with_a_count_of_the_rest() {
        // 20 skills with one description: 190 pairs.
        let entries: Vec<_> = (0..20)
            .map(|i| make_entry(&format!("skill-{i}"), "Formats and lints source code"))
            .collect();
        let diags = detect_conflicts(&entries);
        let c002: Vec<_> = diags.iter().filter(|d| d.code == C002).collect();
        assert_eq!(c002.len(), MAX_OVERLAP_FINDINGS + 1);
        let rest = 190 - MAX_OVERLAP_FINDINGS;
        assert_eq!(
            c002[MAX_OVERLAP_FINDINGS].message,
            format!(
                "description overlap: {rest} more pair(s) not shown (the first \
                 {MAX_OVERLAP_FINDINGS} are listed)"
            )
        );
        assert!(c002[0].message.contains("'skill-0' and 'skill-1'"));
    }

    /// The pairs that comparing every pair in full finds, as the messages say them.
    fn plain_overlaps(entries: &[SkillEntry], threshold: f64) -> Vec<String> {
        let mut found = Vec::new();
        for i in 0..entries.len() {
            for j in (i + 1)..entries.len() {
                let sim = jaccard_similarity(&entries[i].description, &entries[j].description);
                if sim >= threshold {
                    found.push(format!(
                        "description overlap ({:.0}%): '{}' and '{}'",
                        sim * 100.0,
                        entries[i].name,
                        entries[j].name
                    ));
                }
            }
        }
        found
    }

    #[test]
    fn c002_finds_what_comparing_every_pair_finds() {
        // Descriptions of many sizes that share words, some of them empty. The
        // numbers come from a fixed sequence, so the test is the same on every run.
        let words: Vec<String> = (0..12).map(|i| format!("w{i}")).collect();
        let mut state = 12345u64;
        let mut next = |below: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % below
        };
        let entries: Vec<SkillEntry> = (0..40)
            .map(|i| {
                let size = next(9) as usize;
                let start = next(4) as usize;
                let description = words[start..start + size].join(" ");
                make_entry(&format!("s{i}"), &description)
            })
            .collect();
        let refs: Vec<&SkillEntry> = entries.iter().collect();
        for threshold in [-1.0, 0.0, 0.1, 0.3, 0.5, 0.6, 0.7, 0.75, 0.9, 1.0, 1.5] {
            let expected = plain_overlaps(&entries, threshold);
            let found: Vec<String> = check_description_similarity(&refs, threshold)
                .into_iter()
                .map(|d| d.message)
                .collect();
            let shown = expected.len().min(MAX_OVERLAP_FINDINGS);
            assert_eq!(found[..shown], expected[..shown], "threshold {threshold}");
            let rest = expected.len() - shown;
            assert_eq!(
                found.len(),
                shown + usize::from(rest > 0),
                "threshold {threshold}"
            );
            if rest > 0 {
                assert!(found[shown].contains(&format!("{rest} more pair(s)")));
            }
        }
        assert!(check_description_similarity(&refs, f64::NAN).is_empty());
    }

    #[test]
    fn prefix_is_never_too_short() {
        // 0.7 × 10 is a little more than 7 in floating point: 7 words are required.
        assert_eq!(prefix_len(10, 0.7), 4);
        assert_eq!(prefix_len(8, 0.7), 3);
        assert_eq!(prefix_len(0, 0.7), 0);
        assert_eq!(prefix_len(5, 1.0), 1);
        assert_eq!(prefix_len(5, 2.0), 0);
        assert_eq!(prefix_len(5, 0.01), 5);
    }

    #[test]
    fn c001_unique_names_no_collision() {
        let entries = vec![
            make_entry("skill-a", "First skill"),
            make_entry("skill-b", "Second skill"),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            !diags.iter().any(|d| d.code == C001),
            "expected no C001 for unique names, got: {diags:?}",
        );
    }

    // ── C002: Description similarity ─────────────────────────────────

    #[test]
    fn c002_similar_descriptions() {
        let entries = vec![
            make_entry(
                "skill-a",
                "Processes PDF files and generates detailed reports",
            ),
            make_entry(
                "skill-b",
                "Processes PDF files and generates detailed summaries",
            ),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            diags.iter().any(|d| d.code == C002),
            "expected C002 for similar descriptions, got: {diags:?}",
        );
    }

    #[test]
    fn c002_distinct_descriptions_no_overlap() {
        let entries = vec![
            make_entry("skill-a", "Processes PDF files"),
            make_entry("skill-b", "Manages database connections"),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            !diags.iter().any(|d| d.code == C002),
            "expected no C002 for distinct descriptions, got: {diags:?}",
        );
    }

    #[test]
    fn c002_custom_threshold() {
        let entries = vec![
            make_entry("skill-a", "Processes files"),
            make_entry("skill-b", "Processes documents"),
        ];
        // With threshold 0.3, this should trigger (1 common word out of 3 unique = 0.33)
        let diags = detect_conflicts_with_threshold(&entries, 0.3);
        assert!(
            diags.iter().any(|d| d.code == C002),
            "expected C002 with low threshold, got: {diags:?}",
        );
    }

    // ── C003: Token budget ───────────────────────────────────────────

    #[test]
    fn c003_exceeds_budget() {
        // Each description ≈ 10000 chars → ~2500 tokens each → ~5000 total > 4000 threshold.
        let large_description = "word ".repeat(10000);
        let entries = vec![
            make_entry("skill-a", &large_description),
            make_entry("skill-b", &large_description),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            diags.iter().any(|d| d.code == C003),
            "expected C003 for large token budget, got: {diags:?}",
        );
    }

    #[test]
    fn c003_within_budget_no_warning() {
        let entries = vec![
            make_entry("skill-a", "A small skill"),
            make_entry("skill-b", "Another skill"),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            !diags.iter().any(|d| d.code == C003),
            "expected no C003 for small skills, got: {diags:?}",
        );
    }

    // ── Jaccard similarity ───────────────────────────────────────────

    #[test]
    fn jaccard_identical_strings() {
        let sim = jaccard_similarity("hello world", "hello world");
        assert!((sim - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn jaccard_completely_different() {
        let sim = jaccard_similarity("hello world", "foo bar");
        assert!(sim < f64::EPSILON);
    }

    #[test]
    fn jaccard_partial_overlap() {
        let sim = jaccard_similarity("hello world", "hello there");
        // intersection={hello}, union={hello, world, there} → 1/3 ≈ 0.33
        assert!((sim - 1.0 / 3.0).abs() < 0.01);
    }

    #[test]
    fn jaccard_case_insensitive() {
        let sim = jaccard_similarity("PDF Files", "pdf files");
        assert!(
            (sim - 1.0).abs() < f64::EPSILON,
            "expected 1.0 for case-only difference, got: {sim}",
        );
    }

    #[test]
    fn jaccard_empty_strings() {
        let sim = jaccard_similarity("", "");
        assert!(sim < f64::EPSILON);
    }

    // ── Diagnostic metadata ──────────────────────────────────────────

    #[test]
    fn all_conflict_diagnostics_are_warnings() {
        let entries = vec![
            make_entry("my-skill", "Processes PDF files"),
            make_entry("my-skill", "Processes PDF files"),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            diags.iter().all(|d| d.is_warning()),
            "all conflict diagnostics should be warnings: {diags:?}",
        );
    }

    #[test]
    fn diagnostics_have_fields_and_suggestions() {
        let entries = vec![
            make_entry("my-skill", "Same description"),
            make_entry("my-skill", "Same description"),
        ];
        let diags = detect_conflicts(&entries);
        assert!(
            diags.iter().all(|d| d.field.is_some()),
            "all diagnostics should have fields: {diags:?}",
        );
        assert!(
            diags.iter().all(|d| d.suggestion.is_some()),
            "all diagnostics should have suggestions: {diags:?}",
        );
    }

    // ── Empty collection ─────────────────────────────────────────────

    #[test]
    fn empty_collection_no_conflicts() {
        let diags = detect_conflicts(&[]);
        assert!(diags.is_empty());
    }

    #[test]
    fn single_entry_no_conflicts() {
        let entries = vec![make_entry("my-skill", "A skill")];
        let diags = detect_conflicts(&entries);
        assert!(diags.is_empty());
    }

    // ── Tokenize ────────────────────────────────────────────────────────

    #[test]
    fn tokenize_produces_expected_word_set() {
        let tokens = tokenize("Hello World hello");
        let expected: HashSet<String> = ["hello", "world"].iter().map(|s| s.to_string()).collect();
        assert_eq!(tokens, expected);
    }

    #[test]
    fn tokenize_empty_string_returns_empty_set() {
        let tokens = tokenize("");
        assert!(tokens.is_empty());
    }

    // ── jaccard_from_sets ───────────────────────────────────────────────

    #[test]
    fn jaccard_from_sets_matches_jaccard_similarity() {
        let pairs = vec![
            ("hello world", "hello world"),
            ("hello world", "foo bar"),
            ("hello world", "hello there"),
            ("PDF Files", "pdf files"),
            ("", ""),
        ];
        for (a, b) in pairs {
            let from_str = jaccard_similarity(a, b);
            let set_a = tokenize(a);
            let set_b = tokenize(b);
            let from_sets = jaccard_from_sets(&set_a, &set_b);
            assert!(
                (from_str - from_sets).abs() < f64::EPSILON,
                "mismatch for ({a:?}, {b:?}): jaccard_similarity={from_str}, jaccard_from_sets={from_sets}",
            );
        }
    }

    #[test]
    fn jaccard_from_sets_two_empty_sets_returns_zero() {
        let empty: HashSet<String> = HashSet::new();
        assert!(jaccard_from_sets(&empty, &empty) < f64::EPSILON);
    }
}
