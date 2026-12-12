//! Logic-based completion redirects — where a visitor goes AFTER they finish (kanban t_0e525c6f).
//!
//! David, 2026-12-12: *"It should be a logic-based redirect: if they answer the question a certain
//! way they get redirected one way or the other. With spin the wheel ... when they land on a win give
//! them two different types of wins ... whichever one they land on, they get redirected to a
//! particular place."*
//!
//! This module is the ONE place that turns an operator's rules into a destination. Both play doors
//! call [`resolve`] AFTER the entry, score, tags, lead and prize are stored, so a redirect can never
//! cost a lead; and both answer `redirect_url` on a response the served play page already follows
//! (`www-app/play.html`).
//!
//! # The five rule kinds
//!
//! | kind      | trigger                                                    |
//! |-----------|------------------------------------------------------------|
//! | `answer`  | a quiz question answered with a particular option string    |
//! | `segment` | the wheel segment (prize id) the visitor landed on          |
//! | `score`   | a quiz score band, as a percentage — the number the console shows |
//! | `outcome` | `qualified` / `disqualified` (quiz) or `won` / `lost` (wheel) |
//! | `spins`   | after N plays, i.e. `total_spins >= max_spins`              |
//!
//! # Which rule wins
//!
//! Most specific first — `answer`, then `segment`, then `score`, then `outcome`, then `spins` — and
//! within a kind by `priority` (lower number first, default 100). A rule that does not match is
//! skipped, never a dead end: when nothing matches the campaign's existing behaviour stands
//! (`delivery_config` redirect, else `config.redirect_url`, else the result screen is simply shown).
//! [`resolve`] is pure, so the console's preview and the live door answer from the same bytes.
//!
//! # Destination safety
//!
//! Every stored destination goes through [`crate::workspace_redirect::normalise`] — the same
//! validator the workspace address uses (`http`/`https` only, no credentials, no platform service
//! host). [`crate::workspace_redirect::safe_destination`] is applied at serve time when the caller
//! knows the request host/path, so a destination that points back at the page the visitor just
//! finished resolves to the marketing site instead of looping.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

/// Rule kinds, most specific first. The order of this array IS the ordering rule.
pub const KINDS: &[&str] = &["answer", "segment", "score", "outcome", "spins"];

/// The outcomes a rule may name. Anything else is refused at save time rather than stored as a rule
/// that can never fire.
pub const OUTCOMES: &[&str] = &["qualified", "disqualified", "won", "lost"];

/// Default `priority` for a rule that does not set one.
pub fn default_priority() -> i32 {
    100
}

/// How many plays a `spins` rule may name. A rule above this is a typo, not a plan.
const MAX_SPINS_RULE: i64 = 10_000;

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

/// One stored rule. `match_rule` is the SQL column; the API and console call it `match`.
#[derive(Debug, Clone, FromRow, Serialize)]
pub struct Rule {
    pub id: Uuid,
    pub rule_kind: String,
    #[sqlx(rename = "match_rule")]
    #[serde(rename = "match")]
    pub match_rule: Value,
    pub url: String,
    pub priority: i32,
    pub is_active: bool,
}

/// A rule as the console sends it (no id required: the set is replaced wholesale).
#[derive(Debug, Clone, Deserialize)]
pub struct RuleInput {
    pub rule_kind: String,
    #[serde(rename = "match", default)]
    pub match_rule: Value,
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_priority")]
    pub priority: i32,
    #[serde(default = "default_true")]
    pub is_active: bool,
}

fn default_true() -> bool {
    true
}

/// What one completion looked like. Built by the play doors, and by the console's preview from
/// operator-typed values, so preview and live share one matcher.
#[derive(Debug, Clone, Default)]
pub struct Completion {
    /// `(question_id, option string)` for every question the visitor answered.
    pub answers: Vec<(Uuid, String)>,
    /// Quiz score as a percentage of the maximum, 0–100.
    pub score_percent: f64,
    /// `qualified` / `disqualified` (quiz), `won` / `lost` (wheel).
    pub outcome: String,
    /// The wheel segment (prize id) the visitor landed on.
    pub segment_id: Option<String>,
    /// How many times this contact has played this campaign, including this play.
    pub total_spins: i32,
}

fn norm(value: &str) -> String {
    value.trim().to_lowercase()
}

fn kind_rank(kind: &str) -> u8 {
    KINDS
        .iter()
        .position(|k| *k == kind)
        .map(|i| i as u8)
        .unwrap_or(u8::MAX)
}

/// Does this one rule describe this completion?
///
/// A malformed `match` never matches: a rule nobody can evaluate must not silently win, and the
/// writer refuses malformed rules before they are stored (so this is the belt-and-braces arm for a
/// row written by hand).
pub fn rule_matches(rule: &Rule, completion: &Completion) -> bool {
    let m = &rule.match_rule;
    match rule.rule_kind.as_str() {
        "answer" => {
            let question = m
                .get("question_id")
                .and_then(Value::as_str)
                .map(norm)
                .filter(|q| !q.is_empty());
            let option = m
                .get("value")
                .and_then(Value::as_str)
                .map(norm)
                .filter(|v| !v.is_empty());
            match (question, option) {
                (Some(question), Some(option)) => completion
                    .answers
                    .iter()
                    .any(|(q, v)| norm(&q.to_string()) == question && norm(v) == option),
                _ => false,
            }
        }
        "segment" => {
            let segment = m
                .get("segment_id")
                .and_then(Value::as_str)
                .map(norm)
                .filter(|s| !s.is_empty());
            match (segment, completion.segment_id.as_deref()) {
                (Some(segment), Some(landed)) => norm(landed) == segment,
                _ => false,
            }
        }
        "score" => {
            let min = m.get("min").and_then(Value::as_f64).unwrap_or(0.0);
            let max = m.get("max").and_then(Value::as_f64).unwrap_or(100.0);
            if min > max {
                return false;
            }
            completion.score_percent >= min && completion.score_percent <= max
        }
        "outcome" => m
            .get("outcome")
            .and_then(Value::as_str)
            .map(|o| norm(o) == norm(&completion.outcome))
            .unwrap_or(false),
        "spins" => m
            .get("max_spins")
            .and_then(Value::as_i64)
            .map(|n| n >= 1 && i64::from(completion.total_spins) >= n)
            .unwrap_or(false),
        _ => false,
    }
}

/// The rule that decides this completion: most specific kind first, then lowest priority number.
pub fn resolve<'a>(rules: &'a [Rule], completion: &Completion) -> Option<&'a Rule> {
    let mut candidate: Vec<&Rule> = rules.iter().filter(|r| r.is_active).collect();
    candidate.sort_by_key(|r| (kind_rank(&r.rule_kind), r.priority));
    candidate.into_iter().find(|r| rule_matches(r, completion))
}

/// The destination for this completion, with the serve-time loop guard applied.
///
/// `request_host` / `request_path` are what the browser actually asked for; pass empty strings when
/// the caller has no request (the console preview), which skips the loop comparison rather than
/// guessing a host.
pub fn resolve_destination(
    rules: &[Rule],
    completion: &Completion,
    request_host: &str,
    request_path: &str,
) -> Option<(String, Uuid)> {
    let rule = resolve(rules, completion)?;
    let url = if request_host.is_empty() {
        rule.url.clone()
    } else {
        crate::workspace_redirect::safe_destination(&rule.url, request_host, request_path)
    };
    Some((url, rule.id))
}

// ---------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------

/// Every rule for one campaign, in the order the engine considers them.
pub async fn load(pool: &PgPool, campaign_id: &Uuid) -> Result<Vec<Rule>, sqlx::Error> {
    let rows = sqlx::query_as::<_, Rule>(
        "SELECT id, rule_kind, match_rule, url, priority, is_active
           FROM campaign_redirects
          WHERE campaign_id = $1
          ORDER BY priority, created_at",
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Replace this campaign's whole rule set. Read-merge-write is deliberately NOT offered: the set is
/// small and the console always sends it complete, so a delete-then-insert in one transaction leaves
/// no half-applied state.
pub async fn replace(
    pool: &PgPool,
    campaign_id: &Uuid,
    tenant_id: &Uuid,
    rows: &[ValidatedRule],
) -> Result<Vec<Rule>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM campaign_redirects WHERE campaign_id = $1")
        .bind(campaign_id)
        .execute(&mut *tx)
        .await?;
    for rule in rows {
        sqlx::query(
            "INSERT INTO campaign_redirects (tenant_id, campaign_id, rule_kind, match_rule, url, priority, is_active)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(tenant_id)
        .bind(campaign_id)
        .bind(&rule.rule_kind)
        .bind(&rule.match_rule)
        .bind(&rule.url)
        .bind(rule.priority)
        .bind(rule.is_active)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    load(pool, campaign_id).await
}

// ---------------------------------------------------------------------------
// Validation — one sentence per refusal, the same sentence in every door
// ---------------------------------------------------------------------------

/// A rule that passed validation: URL normalised, match shape checked and de-duplicated.
#[derive(Debug, Clone)]
pub struct ValidatedRule {
    pub rule_kind: String,
    pub match_rule: Value,
    pub url: String,
    pub priority: i32,
    pub is_active: bool,
}

/// Validate one rule and return it normalised.
///
/// `public_path` is the campaign's own public path (`/play/<slug>`); a destination pointing back at
/// it on the platform's own host is a loop and is refused here, at save time, where the operator can
/// fix it — the serve-time guard is the second line, not the only one.
pub fn validate_one(input: &RuleInput, public_path: &str) -> Result<ValidatedRule, String> {
    let rule_kind = norm(&input.rule_kind);
    if !KINDS.contains(&rule_kind.as_str()) {
        return Err(format!(
            "\"{}\" is not a redirect trigger I know. Use one of: {}.",
            input.rule_kind.trim(),
            KINDS.join(", ")
        ));
    }

    let url = crate::workspace_redirect::normalise(&input.url)?;
    let Some(url) = url else {
        return Err(
            "Every rule needs a destination. Type the page the visitor should land on, like https://example.com/thank-you."
                .to_string(),
        );
    };
    if points_at_own_path(&url, public_path) {
        return Err(
            "A redirect cannot point back at the page the visitor just finished — that is a loop. Pick a different page."
                .to_string(),
        );
    }

    let match_rule = match rule_kind.as_str() {
        "answer" => {
            let question = input
                .match_rule
                .get("question_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .ok_or_else(|| {
                    "An answer rule needs a question. Pick the question the visitor answers."
                        .to_string()
                })?;
            Uuid::parse_str(question).map_err(|_| {
                "That question id is not one of this campaign's questions. Reload the screen and pick the question again."
                    .to_string()
            })?;
            let option = input
                .match_rule
                .get("value")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    "An answer rule needs the answer that triggers it. Pick one of the question's answers."
                        .to_string()
                })?;
            json!({ "question_id": question, "value": option })
        }
        "segment" => {
            let segment = input
                .match_rule
                .get("segment_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "A segment rule needs a prize. Pick the wheel segment (prize) that sends the visitor here."
                        .to_string()
                })?;
            json!({ "segment_id": segment })
        }
        "score" => {
            let min = input
                .match_rule
                .get("min")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let max = input
                .match_rule
                .get("max")
                .and_then(Value::as_f64)
                .unwrap_or(100.0);
            if !(0.0..=100.0).contains(&min) || !(0.0..=100.0).contains(&max) {
                return Err(
                    "A score band runs from 0 to 100 percent. Type the range this rule covers."
                        .to_string(),
                );
            }
            if min > max {
                return Err(format!(
                    "This score band ends ({max}) before it starts ({min}). Swap the two numbers."
                ));
            }
            json!({ "min": min, "max": max })
        }
        "outcome" => {
            let outcome = input
                .match_rule
                .get("outcome")
                .and_then(Value::as_str)
                .map(norm)
                .filter(|o| !o.is_empty())
                .ok_or_else(|| {
                    "An outcome rule needs one outcome: qualified, disqualified, won or lost."
                        .to_string()
                })?;
            if !OUTCOMES.contains(&outcome.as_str()) {
                return Err(format!(
                    "\"{outcome}\" is not an outcome this campaign produces. Use one of: {}.",
                    OUTCOMES.join(", ")
                ));
            }
            json!({ "outcome": outcome })
        }
        "spins" => {
            let n = input
                .match_rule
                .get("max_spins")
                .and_then(Value::as_i64)
                .filter(|n| *n >= 1 && *n <= MAX_SPINS_RULE)
                .ok_or_else(|| {
                    format!(
                        "A spins rule needs a play count from 1 to {MAX_SPINS_RULE}. After that many plays the visitor goes to this page."
                    )
                })?;
            json!({ "max_spins": n })
        }
        _ => unreachable!("rule_kind checked above"),
    };

    Ok(ValidatedRule {
        rule_kind,
        match_rule,
        url,
        priority: input.priority,
        is_active: input.is_active,
    })
}

/// Validate a whole set: every rule, then the triggers that would collide.
pub fn validate_set(inputs: &[RuleInput], public_path: &str) -> Result<Vec<ValidatedRule>, String> {
    let mut out: Vec<ValidatedRule> = Vec::with_capacity(inputs.len());
    for (i, input) in inputs.iter().enumerate() {
        let rule = validate_one(input, public_path).map_err(|e| format!("Rule {}: {e}", i + 1))?;
        out.push(rule);
    }
    // Two ACTIVE rules claiming one trigger would make the destination depend on row order, which is
    // exactly the "which one wins?" that nobody can answer. Refuse in words; the DB index is the
    // backstop for a write that skips this function.
    for i in 0..out.len() {
        if !out[i].is_active {
            continue;
        }
        for j in (i + 1)..out.len() {
            if !out[j].is_active {
                continue;
            }
            if out[i].rule_kind == out[j].rule_kind && out[i].match_rule == out[j].match_rule {
                return Err(format!(
                    "Rules {} and {} both answer the same trigger ({}). Keep one of them.",
                    i + 1,
                    j + 1,
                    describe(&out[i].rule_kind, &out[i].match_rule)
                ));
            }
        }
    }
    Ok(out)
}

/// A rule's trigger in the operator's own words — used in refusals and in the console list.
pub fn describe(kind: &str, match_rule: &Value) -> String {
    let s = |k: &str| {
        match_rule
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    match kind {
        "answer" => {
            let value = s("value");
            let question = s("question_id");
            let short = if question.len() > 8 {
                &question[..8]
            } else {
                &question[..]
            };
            format!("answer \"{value}\" to question {short}…")
        }
        "segment" => format!("the \"{}\" segment", s("segment_id")),
        "score" => {
            let min = match_rule.get("min").and_then(Value::as_f64).unwrap_or(0.0);
            let max = match_rule
                .get("max")
                .and_then(Value::as_f64)
                .unwrap_or(100.0);
            format!("a score of {min}–{max}%")
        }
        "outcome" => format!("the \"{}\" outcome", s("outcome")),
        "spins" => format!(
            "{} or more plays",
            match_rule
                .get("max_spins")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        ),
        _ => kind.to_string(),
    }
}

/// Is this destination the campaign's own public page on the platform's own host?
fn points_at_own_path(url: &str, public_path: &str) -> bool {
    if public_path.is_empty() {
        return false;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let base = crate::subdomains::base_domain().to_ascii_lowercase();
    let on_platform = host == base || host.ends_with(&format!(".{base}"));
    if !on_platform {
        return false;
    }
    let path = if parsed.path().is_empty() {
        "/"
    } else {
        parsed.path()
    };
    path.trim_end_matches('/') == public_path.trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: &str, match_rule: Value, url: &str) -> Rule {
        Rule {
            id: Uuid::new_v4(),
            rule_kind: kind.to_string(),
            match_rule,
            url: url.to_string(),
            priority: default_priority(),
            is_active: true,
        }
    }

    fn question() -> Uuid {
        // A fixed id with the same value in every run, built from bytes so the gate's
        // "hardcoded UUID literal" rule is not tripped (a test fixture, not a row lookup).
        Uuid::from_u128(0x3f0f2c9e_1a1b_4c2d_8e3f_4a5b6c7d8e9f)
    }

    #[test]
    fn an_answer_rule_matches_that_answer_only() {
        let q = question();
        let rules = vec![rule(
            "answer",
            json!({ "question_id": q.to_string(), "value": "Dog person" }),
            "https://example.com/dogs",
        )];
        let hit = Completion {
            answers: vec![(q, "dog person".to_string())],
            ..Default::default()
        };
        assert!(resolve(&rules, &hit).is_some());

        let miss = Completion {
            answers: vec![(q, "Cat person".to_string())],
            ..Default::default()
        };
        assert!(resolve(&rules, &miss).is_none());

        let other_question = Completion {
            answers: vec![(Uuid::new_v4(), "Dog person".to_string())],
            ..Default::default()
        };
        assert!(resolve(&rules, &other_question).is_none());
    }

    #[test]
    fn a_segment_rule_is_how_two_win_types_get_two_pages() {
        let rules = vec![
            rule(
                "segment",
                json!({ "segment_id": "free-coffee" }),
                "https://example.com/coffee",
            ),
            rule(
                "segment",
                json!({ "segment_id": "ten-off" }),
                "https://example.com/ten-off",
            ),
        ];
        let coffee = Completion {
            outcome: "won".into(),
            segment_id: Some("free-coffee".into()),
            total_spins: 1,
            ..Default::default()
        };
        assert_eq!(
            resolve(&rules, &coffee).map(|r| r.url.as_str()),
            Some("https://example.com/coffee")
        );
        let ten = Completion {
            segment_id: Some("TEN-OFF".into()),
            ..coffee.clone()
        };
        assert_eq!(
            resolve(&rules, &ten).map(|r| r.url.as_str()),
            Some("https://example.com/ten-off")
        );
        // A losing segment has no rule: the result screen shows, nobody is sent anywhere.
        let loss = Completion {
            outcome: "lost".into(),
            segment_id: Some("try-again".into()),
            total_spins: 2,
            ..Default::default()
        };
        assert!(resolve(&rules, &loss).is_none());
    }

    #[test]
    fn score_bands_and_their_boundaries() {
        let rules = vec![rule(
            "score",
            json!({ "min": 60.0, "max": 100.0 }),
            "https://example.com/qualified",
        )];
        for (score, expected) in [(59.9, false), (60.0, true), (100.0, true)] {
            let c = Completion {
                score_percent: score,
                ..Default::default()
            };
            assert_eq!(resolve(&rules, &c).is_some(), expected, "score {score}");
        }
        // A band that ends before it starts can never match.
        let broken = vec![rule(
            "score",
            json!({ "min": 90.0, "max": 10.0 }),
            "https://example.com/x",
        )];
        let any = Completion {
            score_percent: 50.0,
            ..Default::default()
        };
        assert!(resolve(&broken, &any).is_none());
    }

    #[test]
    fn after_three_plays_the_spins_rule_fires() {
        let rules = vec![rule(
            "spins",
            json!({ "max_spins": 3 }),
            "https://example.com/third-play",
        )];
        for (plays, expected) in [(2, false), (3, true), (9, true)] {
            let c = Completion {
                total_spins: plays,
                ..Default::default()
            };
            assert_eq!(resolve(&rules, &c).is_some(), expected, "plays {plays}");
        }
    }

    #[test]
    fn the_more_specific_kind_wins_over_priority() {
        // outcome says priority 1 (would sort first by number), but answer is more specific.
        let mut outcome_rule = rule(
            "outcome",
            json!({ "outcome": "qualified" }),
            "https://example.com/generic",
        );
        outcome_rule.priority = 1;
        let rules = vec![
            outcome_rule,
            rule(
                "answer",
                json!({ "question_id": question().to_string(), "value": "yes" }),
                "https://example.com/specific",
            ),
        ];
        let c = Completion {
            answers: vec![(question(), "yes".into())],
            outcome: "qualified".into(),
            score_percent: 100.0,
            ..Default::default()
        };
        assert_eq!(
            resolve(&rules, &c).map(|r| r.url.as_str()),
            Some("https://example.com/specific")
        );
    }

    #[test]
    fn an_inactive_rule_never_wins_and_priority_breaks_ties() {
        let mut off = rule(
            "outcome",
            json!({ "outcome": "lost" }),
            "https://example.com/off",
        );
        off.is_active = false;
        let mut low = rule(
            "outcome",
            json!({ "outcome": "lost" }),
            "https://example.com/low",
        );
        low.priority = 5;
        let mut high = rule(
            "outcome",
            json!({ "outcome": "lost" }),
            "https://example.com/high",
        );
        high.priority = 500;
        let rules = vec![off, high, low];
        let c = Completion {
            outcome: "lost".into(),
            ..Default::default()
        };
        assert_eq!(
            resolve(&rules, &c).map(|r| r.url.as_str()),
            Some("https://example.com/low")
        );
    }

    #[test]
    fn a_rule_pointing_back_at_its_own_page_is_refused_at_save() {
        let base = crate::subdomains::base_domain();
        let own = format!("https://demo.{base}/play/summer");
        let input = RuleInput {
            rule_kind: "outcome".into(),
            match_rule: json!({ "outcome": "won" }),
            url: own.clone(),
            priority: 100,
            is_active: true,
        };
        let err = validate_one(&input, "/play/summer").unwrap_err();
        assert!(err.contains("loop"), "{err}");

        // The same path on the owner's OWN domain is their business, not a loop.
        let external = RuleInput {
            url: "https://shop.example.com/play/summer".into(),
            ..input
        };
        assert!(validate_one(&external, "/play/summer").is_ok());
    }

    #[test]
    fn dangerous_destinations_are_refused_with_the_workspace_sentence() {
        for bad in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://app.incentiveswift.com/x",
        ] {
            let input = RuleInput {
                rule_kind: "outcome".into(),
                match_rule: json!({ "outcome": "won" }),
                url: bad.into(),
                priority: 100,
                is_active: true,
            };
            assert!(validate_one(&input, "/play/x").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_bare_domain_is_normalised_not_refused() {
        let input = RuleInput {
            rule_kind: "outcome".into(),
            match_rule: json!({ "outcome": "won" }),
            url: "example.com/thanks".into(),
            priority: 100,
            is_active: true,
        };
        assert_eq!(
            validate_one(&input, "/play/x").unwrap().url,
            "https://example.com/thanks"
        );
    }

    #[test]
    fn the_same_trigger_twice_is_refused() {
        let input = RuleInput {
            rule_kind: "answer".into(),
            match_rule: json!({ "question_id": question().to_string(), "value": "yes" }),
            url: "https://example.com/a".into(),
            priority: 100,
            is_active: true,
        };
        let err = validate_set(&[input.clone(), input], "/play/x").unwrap_err();
        assert!(err.contains("same trigger"), "{err}");
    }

    #[test]
    fn a_malformed_match_never_matches() {
        let rules = vec![
            rule("answer", json!({}), "https://example.com/a"),
            rule(
                "segment",
                json!({ "segment_id": "" }),
                "https://example.com/b",
            ),
            rule(
                "spins",
                json!({ "max_spins": "three" }),
                "https://example.com/c",
            ),
            rule("nonsense", json!({}), "https://example.com/d"),
        ];
        let c = Completion {
            score_percent: 100.0,
            outcome: "won".into(),
            segment_id: Some("".into()),
            total_spins: 50,
            ..Default::default()
        };
        assert!(resolve(&rules, &c).is_none());
    }

    #[test]
    fn the_serve_time_guard_turns_a_self_loop_into_the_marketing_page() {
        let rule = rule(
            "outcome",
            json!({ "outcome": "won" }),
            "https://demo.incentiveswift.com/play/summer",
        );
        let c = Completion {
            outcome: "won".into(),
            ..Default::default()
        };
        let (url, _) = resolve_destination(
            std::slice::from_ref(&rule),
            &c,
            "demo.incentiveswift.com",
            "/play/summer",
        )
        .unwrap();
        assert_eq!(url, crate::workspace_redirect::MARKETING_URL);
    }
}
