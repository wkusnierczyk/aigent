use std::path::{Path, PathBuf};

use aigent::llm::LlmProvider;
use aigent::llm_upgrade::{self, LlmRule, LlmSuggestion};
use aigent::{Diagnostic, ValidationTarget};

/// Upgrade rule codes (local to upgrade — these are not Diagnostic instances).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
#[value(rename_all = "verbatim")]
pub(crate) enum Rule {
    /// Missing compatibility field [fix]
    U001,
    /// Missing trigger phrase [info]
    U002,
    /// Body over 500 lines [info]
    U003,
    /// Rewrite the description for better triggering [fix, --llm]
    U004,
    /// Description and body do not match [info, --llm]
    U005,
    /// Missing or thin examples [info, --llm]
    U006,
    /// Body to split into reference files [info, --llm]
    U007,
}

impl Rule {
    /// The rule's code, as printed.
    fn code(self) -> &'static str {
        match self {
            Rule::U001 => "U001",
            Rule::U002 => "U002",
            Rule::U003 => "U003",
            _ => self.llm_rule().map_or("", LlmRule::code),
        }
    }

    /// The model-backed rule behind this code, if it is one.
    fn llm_rule(self) -> Option<LlmRule> {
        match self {
            Rule::U001 | Rule::U002 | Rule::U003 => None,
            Rule::U004 => Some(LlmRule::Description),
            Rule::U005 => Some(LlmRule::Mismatch),
            Rule::U006 => Some(LlmRule::Examples),
            Rule::U007 => Some(LlmRule::Structure),
        }
    }
}

/// Whether a suggestion is auto-applied by `--apply` or informational only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuggestionKind {
    /// Auto-applied with `--apply`.
    Fix,
    /// Informational only — `--apply` does not act on this.
    Info,
}

impl SuggestionKind {
    fn tag(self) -> &'static str {
        match self {
            SuggestionKind::Fix => "fix",
            SuggestionKind::Info => "info",
        }
    }
}

/// A single upgrade suggestion with a stable rule ID.
struct Suggestion {
    code: &'static str,
    kind: SuggestionKind,
    message: String,
    /// What a model proposed beyond the message.
    from_model: Option<LlmSuggestion>,
}

impl Suggestion {
    fn new(rule: Rule, kind: SuggestionKind, message: impl Into<String>) -> Self {
        Self {
            code: rule.code(),
            kind,
            message: message.into(),
            from_model: None,
        }
    }

    fn to_json(&self) -> serde_json::Value {
        let mut json = serde_json::json!({
            "code": self.code,
            "kind": self.kind.tag(),
            "message": self.message,
        });
        match &self.from_model {
            Some(LlmSuggestion::Description { proposed, .. }) => {
                json["proposed"] = serde_json::json!(proposed);
            }
            Some(LlmSuggestion::Examples { example, .. }) => {
                json["example"] = serde_json::json!(example);
            }
            Some(LlmSuggestion::Structure { split, .. }) => {
                json["split"] = serde_json::json!(split);
            }
            Some(LlmSuggestion::Mismatch { .. }) | None => {}
        }
        json
    }
}

impl From<LlmSuggestion> for Suggestion {
    fn from(s: LlmSuggestion) -> Self {
        Self {
            code: s.rule().code(),
            kind: match s {
                LlmSuggestion::Description { .. } => SuggestionKind::Fix,
                _ => SuggestionKind::Info,
            },
            message: s.reason().to_string(),
            from_model: Some(s),
        }
    }
}

impl std::fmt::Display for Suggestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // For text output: the message, the example and the split come from a model's reply.
        let escaped = aigent::probe::one_line;
        write!(
            f,
            "[{}] {}: {}",
            self.kind.tag(),
            self.code,
            escaped(&self.message)
        )?;
        match &self.from_model {
            Some(LlmSuggestion::Examples { example, .. }) => {
                write!(f, "\n  Suggested example:")?;
                for line in example.lines() {
                    write!(f, "\n    {}", escaped(line))?;
                }
            }
            Some(LlmSuggestion::Structure { split, .. }) => {
                write!(f, "\n  Proposed split (no file is created):")?;
                for part in split {
                    write!(
                        f,
                        "\n    {}: {}",
                        escaped(&part.file),
                        escaped(&part.content)
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// What an upgrade run found and did.
#[derive(Default)]
struct Outcome {
    suggestions: Vec<Suggestion>,
    full_messages: Vec<String>,
    has_full_errors: bool,
    /// Set for runs with `--llm`.
    llm: Option<LlmOutcome>,
}

/// The part of an [`Outcome`] that only `--llm` has.
struct LlmOutcome {
    provider: String,
    text_cut: bool,
    discarded: Option<String>,
    /// Unified diff of everything `--apply` writes.
    diff: String,
    written: bool,
}

pub(crate) fn run(
    skill_dir: PathBuf,
    apply: bool,
    dry_run: bool,
    full: bool,
    llm: bool,
    rules: &[Rule],
    format: super::Format,
) {
    // --dry-run is a no-op (default is already dry-run). It exists for script
    // readability. Clap's conflicts_with prevents --dry-run --apply.
    let _ = dry_run;

    let dir = super::resolve_skill_dir(&skill_dir);
    let outcome = match llm_rules(llm, rules) {
        Err(message) => {
            eprintln!("aigent upgrade: {message}");
            std::process::exit(1);
        }
        Ok(Some(llm_rules)) => {
            let provider = super::require_llm_provider("upgrade");
            run_llm_upgrade(&dir, apply, full, rules, &llm_rules, provider.as_ref())
        }
        Ok(None) => run_upgrade(&dir, apply, full, rules),
    };
    match outcome {
        Ok(outcome) => {
            report(&outcome, apply, !rules.is_empty(), format);
            let has_unapplied_fixes = !apply
                && outcome
                    .suggestions
                    .iter()
                    .any(|s| s.kind == SuggestionKind::Fix);
            if has_unapplied_fixes || outcome.has_full_errors {
                std::process::exit(1);
            }
        }
        Err(e) => {
            let note = if llm { " (nothing was written)" } else { "" };
            eprintln!("aigent upgrade: {e}{note}", e = super::error(&e));
            std::process::exit(1);
        }
    }
}

/// The model-backed rules to run, or `None` for a run without a model.
fn llm_rules(llm: bool, rules: &[Rule]) -> std::result::Result<Option<Vec<LlmRule>>, String> {
    let selected: Vec<LlmRule> = rules.iter().filter_map(|r| r.llm_rule()).collect();
    match (llm, selected.is_empty()) {
        (false, true) => Ok(None),
        (false, false) => Err(format!("rule {} needs --llm", selected[0].code())),
        (true, true) if rules.is_empty() => Ok(Some(LlmRule::ALL.to_vec())),
        (true, true) => {
            Err("--llm needs at least one of the rules U004 to U007 in --rules".to_string())
        }
        (true, false) => Ok(Some(selected)),
    }
}

fn report(outcome: &Outcome, apply: bool, some_rules: bool, format: super::Format) {
    let Outcome {
        suggestions,
        full_messages,
        llm,
        ..
    } = outcome;

    if let Some(why) = llm.as_ref().and_then(|l| l.discarded.as_deref()) {
        eprintln!(
            "warning: U004: the model's description was discarded: {why}",
            why = super::line(why)
        );
    }
    let nothing = suggestions.is_empty() && full_messages.is_empty();
    if nothing {
        let discarded = llm.as_ref().is_some_and(|l| l.discarded.is_some());
        eprintln!(
            "{}",
            match (discarded, some_rules) {
                (true, _) => "No other upgrade suggestions.",
                (false, true) => "No upgrade suggestions from the selected rules.",
                (false, false) => "No upgrade suggestions — skill follows current best practices.",
            }
        );
    }
    match format {
        super::Format::Text if nothing => {}
        super::Format::Text => {
            for msg in full_messages {
                eprintln!("{msg}", msg = super::line(msg));
            }
            for s in suggestions {
                eprintln!("{s}");
            }
            if let Some(llm) = llm.as_ref().filter(|l| !l.diff.is_empty()) {
                eprint!("\n{}", super::lines(&llm.diff));
            }
            let count = |kind| suggestions.iter().filter(|s| s.kind == kind).count();
            let fix_count = count(SuggestionKind::Fix);
            let info_count = count(SuggestionKind::Info);
            if !apply && fix_count > 0 {
                eprint!("\nRun with --apply to apply {fix_count} fix(es).");
                if info_count > 0 {
                    eprint!(" {info_count} informational suggestion(s) shown above.");
                }
                eprintln!();
            } else if !apply && info_count > 0 {
                eprintln!("\n{info_count} informational suggestion(s) — no auto-fixes available.");
            }
        }
        // Without --llm, a run that finds nothing prints no JSON.
        super::Format::Json if nothing && llm.is_none() => {}
        super::Format::Json => {
            let json_suggestions: Vec<_> = suggestions.iter().map(Suggestion::to_json).collect();
            let mut json = serde_json::json!({
                "suggestions": json_suggestions,
                "applied": llm.as_ref().map_or(apply, |l| l.written),
            });
            if !full_messages.is_empty() {
                json["diagnostics"] = serde_json::json!(full_messages);
            }
            if let Some(llm) = llm {
                json["llm"] = serde_json::json!({
                    "provider": llm.provider,
                    "text_cut": llm.text_cut,
                    "discarded_description": llm.discarded,
                });
            }
            println!("{}", serde_json::to_string_pretty(&json).unwrap());
        }
    }
}

/// Whether a rule takes part in this run; no selection means all of them.
fn selected(rules: &[Rule], rule: Rule) -> bool {
    rules.is_empty() || rules.contains(&rule)
}

/// The heuristic rules U001 to U003.
fn heuristic_suggestions(
    props: &aigent::SkillProperties,
    body: &str,
    rules: &[Rule],
) -> Vec<Suggestion> {
    let mut suggestions = Vec::new();

    // U001: Check for missing compatibility field.
    if selected(rules, Rule::U001) && props.compatibility.is_none() {
        suggestions.push(Suggestion::new(
            Rule::U001,
            SuggestionKind::Fix,
            "Missing 'compatibility' field — recommended for multi-platform skills.",
        ));
    }

    // U002: Check for missing trigger phrase in description.
    let desc_lower = props.description.to_lowercase();
    let has_trigger = aigent::linter::TRIGGER_PHRASES
        .iter()
        .any(|p| desc_lower.contains(p));
    if selected(rules, Rule::U002) && !has_trigger {
        suggestions.push(Suggestion::new(
            Rule::U002,
            SuggestionKind::Info,
            "Description lacks 'Use when...' trigger phrase — helps Claude activate the skill.",
        ));
    }

    // U003: Check body length.
    let line_count = body.lines().count();
    if selected(rules, Rule::U003) && line_count > 500 {
        suggestions.push(Suggestion::new(
            Rule::U003,
            SuggestionKind::Info,
            format!(
                "Body is {line_count} lines — consider splitting into reference files (recommended < 500)."
            ),
        ));
    }

    suggestions
}

/// The diagnostics that `--full` can fix.
fn fixable(diags: &[Diagnostic]) -> Vec<Diagnostic> {
    diags
        .iter()
        .filter(|d| d.suggestion.is_some())
        .cloned()
        .collect()
}

fn fixes_message(count: usize) -> String {
    format!("[full] Applied {count} validation/lint fix(es)")
}

impl Outcome {
    /// Add the errors and warnings that `--full` reports.
    fn add_full_diagnostics(&mut self, diags: &[Diagnostic]) {
        for d in diags.iter().filter(|d| d.is_error()) {
            self.has_full_errors = true;
            // The text as it is: the JSON output holds these too. Text output escapes them.
            self.full_messages
                .push(format!("[full] error: {}", d.message));
        }
        for d in diags.iter().filter(|d| d.is_warning()) {
            self.full_messages
                .push(format!("[full] warning: warning: {}", d.message));
        }
    }
}

/// Run an upgrade with a model, and the heuristic rules beside it.
///
/// Works on the text read at the start: every change is made in memory and
/// written at the end in one go, and only if the file is still that text. So
/// an error at any point, the model call above all, leaves the file alone.
fn run_llm_upgrade(
    dir: &Path,
    apply: bool,
    full: bool,
    rules: &[Rule],
    llm_rules: &[LlmRule],
    provider: &dyn LlmProvider,
) -> std::result::Result<Outcome, aigent::AigentError> {
    let (path, original) = llm_upgrade::read_skill_text(dir)?;
    aigent::parse_skill(&original)?; // Send nothing that cannot be upgraded.

    let label = provider.label();
    let chars = original.chars().count();
    let text_cut = chars > llm_upgrade::MAX_SENT_CHARS;
    eprintln!(
        "Using {label}: the text of {} is sent to it",
        super::shown(&path)
    );
    if text_cut {
        eprintln!(
            "warning: the text is cut: only the first {} of {chars} characters are sent",
            llm_upgrade::MAX_SENT_CHARS
        );
    }
    let review = llm_upgrade::review_skill(&original, dir, llm_rules, provider)?;

    let mut outcome = Outcome::default();
    let mut updated = original.clone();
    let diagnose = |content: &str| {
        let mut diags = aigent::validate_content(content, dir, ValidationTarget::Standard);
        if let Ok((props, body)) = aigent::parse_skill(content) {
            diags.extend(aigent::lint(&props, &body));
        }
        diags
    };
    if full {
        let (fixed, count) = aigent::fix_content(&original, &fixable(&diagnose(&original)));
        if count > 0 {
            updated = fixed;
            if apply {
                outcome.full_messages.push(fixes_message(count));
            }
        }
    }

    let (props, body) = aigent::parse_skill(&updated)?;
    outcome.suggestions = heuristic_suggestions(&props, &body, rules);
    for s in review.suggestions {
        if let LlmSuggestion::Description { proposed, .. } = &s {
            updated = aigent::frontmatter::replace_description(&updated, proposed)?;
            if apply {
                // The new description has a trigger phrase: it was checked.
                outcome.suggestions.retain(|s| s.code != Rule::U002.code());
            }
        }
        outcome.suggestions.push(s.into());
    }
    if outcome
        .suggestions
        .iter()
        .any(|s| s.code == Rule::U001.code())
    {
        updated = aigent::frontmatter::append_field(&updated, "compatibility", "claude-code")?;
    }

    if full {
        // With --apply, report what is left after every change, U004 included.
        let reported = if apply { &updated } else { &original };
        outcome.add_full_diagnostics(&diagnose(reported));
    }

    let written = apply && updated != original;
    if written {
        llm_upgrade::write_if_unchanged(&path, &original, &updated)?;
        eprintln!("Applied upgrades to {}", super::shown(&path));
    }
    outcome.llm = Some(LlmOutcome {
        provider: label,
        text_cut,
        discarded: review.discarded,
        diff: aigent::formatter::diff_text(
            &original,
            &updated,
            &path.display().to_string(),
            "upgraded",
        ),
        written,
    });
    Ok(outcome)
}

/// Extract frontmatter lines from SKILL.md content (between the `---` delimiters).
///
/// Returns the lines without the delimiters.
fn extract_frontmatter_lines(content: &str) -> Vec<String> {
    content
        .lines()
        .skip(1) // skip opening ---
        .take_while(|l| l.trim_end() != "---")
        .map(|l| l.to_string())
        .collect()
}

/// Run upgrade analysis on a skill directory.
///
/// Checks for missing best-practice fields and returns structured suggestions.
/// With `apply = true`, attempts to add missing optional fields (fix-kind only).
/// With `full = true`, also runs validate + lint first (and applies fixes if
/// `apply` is also true). Only the selected `rules` run; none means all.
///
/// # Invariant
///
/// Upgrade rules MUST NOT modify the markdown body. Body-modifying
/// transformations belong in `format` (style) or require explicit user
/// confirmation beyond `--apply`.
fn run_upgrade(
    dir: &Path,
    apply: bool,
    full: bool,
    rules: &[Rule],
) -> std::result::Result<Outcome, aigent::AigentError> {
    let mut outcome = Outcome::default();

    // Full mode: run validate + lint before upgrade analysis.
    if full {
        let mut diags = aigent::validate(dir);
        if let Ok(props) = aigent::read_properties(dir) {
            let body = aigent::read_body(dir).unwrap_or_default();
            diags.extend(aigent::lint(&props, &body));
        }

        if apply {
            let fixable = fixable(&diags);
            if !fixable.is_empty() {
                let fix_count = aigent::apply_fixes(dir, &fixable)?;
                if fix_count > 0 {
                    outcome.full_messages.push(fixes_message(fix_count));
                }
                // Re-run diagnostics after fixes to get fresh state.
                diags = aigent::validate(dir);
                if let Ok(props) = aigent::read_properties(dir) {
                    let body = aigent::read_body(dir).unwrap_or_default();
                    diags.extend(aigent::lint(&props, &body));
                }
            }
        }

        outcome.add_full_diagnostics(&diags);
    }

    let props = aigent::read_properties(dir)?;
    let body = aigent::read_body(dir)?;
    outcome.suggestions = heuristic_suggestions(&props, &body, rules);

    // Apply upgrades if requested (fix-kind suggestions only).
    if apply
        && outcome
            .suggestions
            .iter()
            .any(|s| s.kind == SuggestionKind::Fix)
    {
        if let Some(path) = aigent::find_skill_md(dir) {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok((raw_map, body)) = aigent::parse_frontmatter(&content) {
                    let front_lines = extract_frontmatter_lines(&content);
                    let mut updated_lines = front_lines.clone();

                    // U001: Append compatibility if missing.
                    if props.compatibility.is_none() && !raw_map.contains_key("compatibility") {
                        updated_lines.push("compatibility: claude-code".to_string());
                    }

                    let updated_yaml = updated_lines.join("\n");
                    let new_content = format!("---\n{updated_yaml}\n---\n{body}");
                    if new_content != content {
                        std::fs::write(&path, &new_content)?;
                        eprintln!("Applied upgrades to {}", super::shown(&path));
                    }
                }
            }
        }
    }

    Ok(outcome)
}
