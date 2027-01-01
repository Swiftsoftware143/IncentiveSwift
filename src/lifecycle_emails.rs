//! Lifecycle email triggers — fires the correct entry/result/follow-up template
//! for each campaign type using the email_queue (scheduler) + sender.
//!
//! ## Where the merge-field values come from (kanban t_375c8c40)
//!
//! The stage-1 (entry) and stage-3 (24h follow-up) mails used to be rendered from exactly
//! `{first_name, last_name, email, campaign_name, campaign_type}`. The shipped
//! `email_templates` rows, however, ask for more than that — `{{user_score}}`,
//! `{{ticket_number}}`, `{{prize_name}}`, `{{reward_code}}`, `{{share_link}}`,
//! `{{referral_link}}` — so those mails left the box with the braces in them (and, since
//! `template_render::warn_unsubstituted`, with a warn naming each one).
//!
//! `entry_email_vars` is the ONE place that now answers "what does the platform know about
//! THIS entry", and it answers from the database, never by guessing:
//!
//! | key             | source                                                                     |
//! |-----------------|----------------------------------------------------------------------------|
//! | `ticket_number` | the entry's own reference (`entries.id`, first 8 hex, uppercased) — the platform has no OTHER ticket number |
//! | `user_score`    | the score the CALLER supplied (`entries.score`); never invented             |
//! | `prize_name`    | the contact's own `campaign_wins.prize_label` in this campaign -> the entry's `answers` (`prize_label` / `reward.label`) -> `campaigns.config->>'prize_name'` |
//! | `reward_code`   | the same win's `redemption_code` -> the entry's `answers->>'redemption_code'` -> `campaigns.config` (`reward_code` / `redemption_code` / `prize_code`) |
//! | `share_link` / `referral_link` | the campaign's public play URL — the same link the console's own "Direct Link" shows (`{origin}/play/{slug}`) |
//!
//! A key whose value does not exist is **not inserted**, so the placeholder stays in the
//! body and `template_render::warn_unsubstituted` names it: a value the platform cannot
//! answer is loud, never silently blank.

use crate::db::campaigns::Campaign;
use crate::delivery::sender;
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

/// Every campaign type this sender fires for, and the two `email_templates` rows it fires
/// (`entry` immediately, `followup` 24h later). Stage 2 (result) is the winner path in
/// `handlers::entries` step 8, which resolves `{campaign_type}_winner` and falls back to the
/// literal `winner`.
///
/// THE RULE THIS TABLE ENFORCES (kanban t_1adeb952): a key here MUST be a member of
/// `db::campaigns::VALID_MECHANIC_TYPES`, because that is the only vocabulary a campaign can
/// carry — `POST /api/v1/campaigns` refuses anything else (`db::campaigns::create_campaign` ->
/// `validate_mechanic_type`) and the served console's MECHANICS list is those same 15 strings.
/// The shipped map keyed five arms on strings no campaign can ever hold — `survey`, `iqs`,
/// `secret_codes`, `tier` and `scratch` — so the ten rows behind them could not be selected by
/// anything (measured: `/opt/swift/audits/t_1adeb952/20-census.txt`).
///
///   * `scratch` was the one drifted key whose mechanic EXISTS under another name
///     (`scratch_card`), so the arm is corrected here: a scratch-card campaign now fires
///     `scratch_confirm_prize` / `second_chance_replay` instead of falling to the default arm.
///   * the other four arms are DELETED, and the rows they named are retired by
///     `20260927_retire_unreachable_email_templates.sql` — the map no longer claims a producer
///     for a mechanic the product cannot create.
///
/// `every_arm_keys_a_creatable_mechanic` keeps the next drift from landing.
///
/// THE QUIZ ARM HAS ITS OWN FOLLOW-UP (kanban t_d8eef6ae). It used to share `challenge_share`
/// with the default pair, and that row had to stop promising `{{user_score}}` (migration
/// `20260928_challenge_share_stops_promising_a_score.sql`) because personality/chat/leaderboard/
/// loyalty cannot produce a score on any served surface. The quiz CAN — `www-app/play.html` now
/// plays a quiz through `quiz_handler::submit_quiz`, which scores the answers and carries the
/// number into `entry_email_vars` — so the quiz's follow-up is its OWN row,
/// `quiz_challenge_share`, which asks for the score again. The default pair keeps the de-scored
/// row, so no other mechanic's recipient ever sees a brace. The score-shaped row is also guarded
/// at SEND time (`followup_template`): a quiz entry that has no score — the same campaign played
/// through the generic capture route — gets the de-scored row instead.
const LIFECYCLE_MAP: &[(&str, &str, &str)] = &[
    ("quiz", "entry_ack", "quiz_challenge_share"),
    ("poll", "vote_confirm", "next_topic"),
    ("spin_wheel", "win_voucher", "post_redemption_thanks"),
    ("raffle", "entry_ticket", "bonus_entry_prompt"),
    ("calculator", "calc_summary", "re_run_prompt"),
    ("b2b_loyalty", "welcome_listing", "loyalty_digest"),
    ("mystery", "mystery_secured", "urgent_expiry_notice"),
    ("countdown", "registration_lockin", "post_deadline_followup"),
    ("score_reveal", "processing_notice", "improvement_roadmap"),
    (
        "scratch_card",
        "scratch_confirm_prize",
        "second_chance_replay",
    ),
    (
        "long_form_qualifier",
        "application_received",
        "review_complete_decision",
    ),
];

/// What a creatable campaign type with no arm of its own fires — `personality`, `chat`,
/// `leaderboard` and `loyalty` reach the sender through this pair.
const DEFAULT_LIFECYCLE: (&str, &str) = ("entry_confirmation", "challenge_share");

/// Every template name a SENDER can reach through this path: the entry and follow-up template of
/// every arm plus the default pair, deduplicated, in map order. The tenant-facing picker renders
/// exactly this list (`crate::template_types::sendable_types`, kanban t_0eed3151), so an arm added
/// here is offered for editing with no second edit there — and `every_arm_keys_a_creatable_mechanic`
/// still keeps an unmatchable KEY from landing.
pub fn lifecycle_template_names() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for (_key, entry, followup) in LIFECYCLE_MAP {
        for name in [entry, followup] {
            if !out.contains(name) {
                out.push(name);
            }
        }
    }
    for name in [DEFAULT_LIFECYCLE.0, DEFAULT_LIFECYCLE.1] {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Map a campaign type → (entry_template, followup_template).
/// Stage 2 (result) is handled inline in create_entry (winner/result path).
pub fn lifecycle_templates(campaign_type: &str) -> (&'static str, &'static str) {
    for (key, entry, followup) in LIFECYCLE_MAP {
        if *key == campaign_type {
            return (entry, followup);
        }
    }
    DEFAULT_LIFECYCLE
}

/// The follow-up rows that ASK THE RECIPIENT FOR A SCORE — i.e. whose copy carries
/// `{{user_score}}`. The renderer implements no mustache sections (kanban t_c8df11e6 ships them
/// verbatim), so a row on this list may only be sent to an entry that HAS a score; otherwise the
/// recipient reads the braces.
const SCORE_SHAPED_FOLLOWUPS: &[&str] = &["quiz_challenge_share"];

/// The rows that PROMISE A PRIZE in their own copy — i.e. whose text carries `{{prize_name}}`
/// (and usually `{{reward_code}}`). Same reason as the score list above: the renderer ships
/// mustache placeholders verbatim, so a row on this list may only be sent to an entry that
/// actually won something; otherwise the recipient reads "You won {{prize_name}}!".
const PRIZE_SHAPED_ENTRIES: &[&str] = &["win_voucher", "scratch_confirm_prize"];
const PRIZE_SHAPED_FOLLOWUPS: &[&str] = &["post_redemption_thanks", "urgent_expiry_notice"];

/// Does this entry's var set answer for a prize? `resolve_prize_fields` binds `prize_name` only
/// when a win row, the entry's own answers, or the campaign config actually produced a label, so
/// an absent/blank name means "this participant won nothing".
fn has_prize(vars: &Value) -> bool {
    vars.get("prize_name")
        .and_then(|v| v.as_str())
        .map(|p| !p.trim().is_empty())
        .unwrap_or(false)
}

/// The STAGE-1 (immediate acknowledgement) row THIS entry actually gets.
///
/// It is its arm's entry template (`lifecycle_templates`), UNLESS that row promises a prize the
/// entry did not win — then it is the neutral `entry_confirmation` ("You are entered!").
///
/// The spin-wheel arm is the case this exists for, and it was measured live 2026-10-18: a
/// spin_wheel campaign captured through the generic `POST /api/v1/entries` route returns the
/// outcome `entrant` when nothing was won (`entries.rs`, `default_outcome`), `resolve_prize_fields`
/// consequently binds no `prize_name`/`reward_code`, and the arm's entry template is
/// `win_voucher` — so a participant who lost was mailed the SUBJECT "You won! Here is your prize"
/// with the body reading `You won {{prize_name}} on …! Code: {{reward_code}}.` verbatim
/// (`email_send_log` row `probe-arm-…@example.invalid | You won! Here is your prize`, plus the
/// renderer's own `template_render` WARN naming both placeholders). The winners are unaffected:
/// their prize fields are bound, and the inline result path uses the separate `spin_wheel_winner`
/// / `scratch_card_winner` rows.
///
/// The discriminator is the DATA in `vars`, never the caller's word for the outcome, so a winner
/// can never be downgraded by a caller bug — the same construction `followup_template` uses.
pub fn entry_template(campaign_type: &str, vars: &Value) -> &'static str {
    let (entry, _) = lifecycle_templates(campaign_type);
    if PRIZE_SHAPED_ENTRIES.contains(&entry) && !has_prize(vars) {
        DEFAULT_LIFECYCLE.0
    } else {
        entry
    }
}

/// The follow-up row THIS entry actually gets.
///
/// It is its arm's follow-up (`lifecycle_templates`), UNLESS that row asks for a score or a prize
/// the entry does not have — then it is the neutral `challenge_share`. The quiz arm is the case
/// the score guard exists for: its follow-up promises `{{user_score}}` because the SERVED quiz
/// player produces one (`www-app/play.html` -> `POST /api/v1/quiz/{id}/submit` -> `entries.score`,
/// kanban t_d8eef6ae), but the same campaign type can also be captured through the generic
/// `POST /api/v1/entries` (a quiz campaign with no questions configured keeps that form), and THAT
/// entry has no score.
///
/// The prize guard is its twin and was measured live 2026-10-18: a spin_wheel entrant who won
/// nothing was scheduled `post_redemption_thanks` ("Thanks for redeeming {{prize_name}}!") 24h
/// later, for a reward they never had. `urgent_expiry_notice` ("Your {{prize_name}} is about to
/// expire") is the mystery arm's follow-up and gets the same guard.
///
/// Deciding here rather than at the call site means every path is safe by construction, including
/// a future score or prize producer on another arm.
pub fn followup_template(campaign_type: &str, vars: &Value) -> &'static str {
    let (_, followup) = lifecycle_templates(campaign_type);
    let wants_score =
        SCORE_SHAPED_FOLLOWUPS.contains(&followup) && vars.get("user_score").is_none();
    let wants_prize = PRIZE_SHAPED_FOLLOWUPS.contains(&followup) && !has_prize(vars);
    if wants_score || wants_prize {
        DEFAULT_LIFECYCLE.1
    } else {
        followup
    }
}

/// The entry's ticket reference: the first 8 hex characters of the entry id, uppercased.
/// `entries` has no ticket column and no sequence, so the entry's own id IS the ticket the
/// platform can point at — deterministic, stable, and quoteable by the recipient.
fn ticket_ref(entry_id: Uuid) -> String {
    entry_id
        .simple()
        .to_string()
        .chars()
        .take(8)
        .collect::<String>()
        .to_uppercase()
}

/// First non-empty string among `keys` in the entry's own `answers` object.
fn answer_str(answers: Option<&Value>, keys: &[&str]) -> String {
    let Some(obj) = answers.and_then(|a| a.as_object()) else {
        return String::new();
    };
    for k in keys {
        if let Some(v) = obj.get(*k).and_then(|v| v.as_str()) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
        // the mystery handler stores `{"reward": {"label": "..."}}`
        if let Some(v) = obj
            .get(*k)
            .and_then(|v| v.get("label"))
            .and_then(|v| v.as_str())
        {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    String::new()
}

/// `campaigns.config` fallbacks for a prize label.
fn config_prize_label(campaign: &Campaign) -> String {
    for ptr in ["/prize_name", "/reward/label", "/prize_label"] {
        if let Some(v) = campaign.config.pointer(ptr).and_then(|v| v.as_str()) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    String::new()
}

/// `campaigns.config` fallbacks for a reward CODE — the twin of [`config_prize_label`].
///
/// A prize that comes from the campaign config has no code of its own: the mechanics mint one PER
/// WIN (`spin_handler::generate_redemption_code` -> `campaign_wins.redemption_code`), and that is
/// the code the voucher has always shown. But a tenant can also run one campaign-wide promo code
/// (a counter code, a discount), and the only place a config prize could carry it is the config.
/// Binding it here is what stops a real, tenant-issued code from being dropped just because there
/// is no win row to read it from (kanban t_cdc24339).
///
/// The voucher's code sentence is itself optional (`{{#if reward_code}}`), so a config prize with
/// NO code of any kind now says "You won <prize> on <campaign>!" instead of promising a code.
fn config_reward_code(campaign: &Campaign) -> String {
    for ptr in [
        "/reward_code",
        "/redemption_code",
        "/prize_code",
        "/reward/code",
    ] {
        if let Some(v) = campaign.config.pointer(ptr).and_then(|v| v.as_str()) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    String::new()
}

/// Prize label + reward code for this contact in this campaign, best-effort.
///
/// The win row is the exact artifact the app writes when a mechanic awards something
/// (`campaign_wins.prize_label`/`redemption_code`, written by `prize_draw::record_win`,
/// `scratch_handler` and `milestone_engine`), so it is consulted first; the entry's own
/// `answers` and the campaign config are the fallbacks. Anything still unknown is left out
/// of `vars` on purpose.
async fn resolve_prize_fields(
    state: &AppState,
    campaign: &Campaign,
    contact_id: Uuid,
    answers: Option<&Value>,
    vars: &mut serde_json::Map<String, Value>,
) {
    let mut label = String::new();
    let mut code = String::new();

    let win: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT prize_label, redemption_code FROM campaign_wins
         WHERE campaign_id = $1 AND contact_id = $2
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(campaign.id)
    .bind(contact_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    if let Some((l, c)) = win {
        label = l.trim().to_string();
        code = c.unwrap_or_default().trim().to_string();
    }

    if label.is_empty() {
        label = answer_str(answers, &["prize_label", "prize_name", "reward"]);
    }
    if label.is_empty() {
        label = config_prize_label(campaign);
    }
    if code.is_empty() {
        code = answer_str(answers, &["redemption_code", "reward_code", "code"]);
    }
    if code.is_empty() {
        code = config_reward_code(campaign);
    }

    if !label.is_empty() {
        vars.insert("prize_name".to_string(), json!(label));
    }
    if !code.is_empty() {
        vars.insert("reward_code".to_string(), json!(code));
    }
}

/// Every merge field the lifecycle sender can answer for THIS entry.
///
/// Built ONCE at the entry call site and then used for both stages: the immediate send and
/// the vars persisted in `pending_emails` (which the 24h ticker replays through the same
/// `sender::send_template_by_type`), so the two stages can never disagree.
#[allow(clippy::too_many_arguments)]
pub async fn entry_email_vars(
    state: &AppState,
    campaign: &Campaign,
    contact_id: Uuid,
    entry_id: Uuid,
    score: Option<i32>,
    answers: Option<&Value>,
    first_name: Option<&str>,
    last_name: Option<&str>,
    to_email: &str,
) -> Value {
    let mut vars = serde_json::Map::new();
    vars.insert("first_name".to_string(), json!(first_name.unwrap_or("")));
    vars.insert("last_name".to_string(), json!(last_name.unwrap_or("")));
    vars.insert("email".to_string(), json!(to_email));
    vars.insert("campaign_name".to_string(), json!(campaign.name.clone()));
    vars.insert("campaign_type".to_string(), json!(campaign.r#type.clone()));
    // The entry's own ticket reference — the only ticket number this platform has.
    vars.insert("ticket_number".to_string(), json!(ticket_ref(entry_id)));
    // The score is the CALLER's number (entries.score has no server-side producer for the
    // generic entry route). Absent = left out, so the warn names it instead of a blank.
    if let Some(s) = score {
        vars.insert("user_score".to_string(), json!(s));
    }
    // Share / referral link: the campaign's public play URL — the same string the console's
    // own "Direct Link" (GET /api/v1/embed/campaign/:slug -> play_url) hands a tenant.
    let link = format!(
        "{}{}",
        crate::email::APP_URL,
        crate::campaign_paths::public_path(&campaign.r#type, &campaign.slug)
    );
    vars.insert("share_link".to_string(), json!(link.clone()));
    vars.insert("referral_link".to_string(), json!(link));

    resolve_prize_fields(state, campaign, contact_id, answers, &mut vars).await;

    Value::Object(vars)
}

/// Fire the stage-1 entry email immediately + schedule stage-3 follow-up (24h).
/// Best-effort: never fails the entry. `vars` comes from `entry_email_vars`.
pub async fn trigger_entry_lifecycle(
    state: &AppState,
    account_id: Uuid,
    to_email: &str,
    campaign_type: &str,
    vars: &Value,
) {
    if to_email.is_empty() {
        return;
    }
    let entry_tpl = entry_template(campaign_type, vars);
    // ...and the FOLLOW-UP is chosen by what this entry actually has (a row that asks for a score
    // or a prize is never sent to an entry without one — see `followup_template`).
    let followup_tpl = followup_template(campaign_type, vars);

    // Stage 1 — immediate
    let consent = crate::consent_check::gate(
        &state.db,
        &crate::consent_check::CheckRequest {
            account_id,
            channel: "email",
            purpose: crate::consent_check::purpose_for_template(entry_tpl),
            identifier_kind: "email",
            identifier: to_email,
            correlation_key: &format!("incentiveswift:lifecycle:send:{account_id}:{entry_tpl}"),
            point: crate::consent_check::Point::Send,
            template_type: Some(entry_tpl),
            never_block: false,
        },
    )
    .await;
    if let Some(reason) = consent {
        tracing::info!(
            "Entry email ({entry_tpl}) skipped: consent check withheld this send: {reason}"
        );
    } else {
        let r =
            sender::send_template_by_type(&state.db, account_id, to_email, entry_tpl, vars).await;
        if let Err(e) = r {
            tracing::warn!("Entry email ({} ) skipped: {e}", entry_tpl);
        }
    }

    // Stage 3 — schedule 24h later (dedupe by campaign handled by caller's call site)
    let send_at = chrono::Utc::now() + chrono::Duration::hours(24);
    if let Err(e) = crate::email_queue::schedule_email(
        &state.db,
        account_id,
        to_email,
        followup_tpl,
        vars,
        send_at,
    )
    .await
    {
        tracing::warn!("Failed to schedule follow-up email: {e}");
    }
}

/// Check + enforce dedupe: only one entry email per contact per campaign.
pub async fn already_emailed(
    pool: &PgPool,
    account_id: Uuid,
    to_email: &str,
    campaign_type: &str,
) -> bool {
    // Dedupe on pending_emails OR already-sent stage-1 for this campaign.
    // We use a lightweight marker: check if any entry-ack for this email+type exists in last 24h.
    let (entry_tpl, _) = lifecycle_templates(campaign_type);
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pending_emails
         WHERE account_id = $1 AND to_email = $2 AND template_type IN ($3, $4)
           AND created_at > NOW() - INTERVAL '24 hours'",
    )
    .bind(account_id)
    .bind(to_email)
    .bind(entry_tpl)
    .bind("entry_confirmation")
    .fetch_one(pool)
    .await
    .unwrap_or(0);
    count > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defect this table was flattened for (kanban t_1adeb952): an arm keyed on a string no
    /// campaign can carry never matches, so the rows it names are unreachable forever while the
    /// map still claims a producer exists. Four such arms shipped (`survey`, `iqs`,
    /// `secret_codes`, `tier`) and one more was a typo (`scratch` for `scratch_card`).
    #[test]
    fn every_arm_keys_a_creatable_mechanic() {
        for (key, entry, followup) in LIFECYCLE_MAP {
            assert!(
                crate::db::campaigns::validate_mechanic_type(key),
                "lifecycle arm '{key}' is not in VALID_MECHANIC_TYPES, so no campaign can ever \
                 carry it and its rows ({entry}/{followup}) can never be selected"
            );
        }
    }

    /// The promise survives only where the datum exists (kanban t_d8eef6ae). A quiz entry that HAS
    /// a score gets the score-shaped follow-up; one that does not (the same campaign played through
    /// the generic capture route, e.g. a quiz with no questions configured) gets the de-scored row
    /// — because the renderer ships `{{user_score}}` verbatim and the recipient would read braces.
    #[test]
    fn a_score_shaped_followup_is_only_sent_to_a_scored_entry() {
        let scored = serde_json::json!({"campaign_name": "Quiz", "user_score": 2});
        let unscored = serde_json::json!({"campaign_name": "Quiz"});
        assert_eq!(followup_template("quiz", &scored), "quiz_challenge_share");
        assert_eq!(followup_template("quiz", &unscored), "challenge_share");
        assert_eq!(followup_template("personality", &scored), "challenge_share");
        // A spin follow-up promises the redemption of a prize, so it is only for an entry that HAS
        // one; the scored-but-prizeless var set is exactly the losing entrant measured live.
        let won = serde_json::json!({"campaign_name": "Spin", "prize_name": "Free coffee"});
        assert_eq!(
            followup_template("spin_wheel", &won),
            "post_redemption_thanks"
        );
        assert_eq!(followup_template("spin_wheel", &scored), "challenge_share");
        // the list may only name a row some arm actually selects, or the guard protects nothing
        for name in SCORE_SHAPED_FOLLOWUPS {
            assert!(
                LIFECYCLE_MAP
                    .iter()
                    .any(|(_, _, followup)| followup == name),
                "score-shaped follow-up '{name}' is NO arm's follow-up, so this list is dead code"
            );
        }
    }

    /// The measured defect (kanban t_cdc24339): a prize that comes from the campaign config has no
    /// redemption code (codes are minted per `campaign_wins` row), so the shipped voucher must not
    /// promise one — while a winner who DOES have a code still reads exactly the sentence it always
    /// did. The two template strings are the shipped rows' own bytes after
    /// `zz_is17_voucher_code_clause_is_conditional.sql`.
    #[test]
    fn the_voucher_promises_a_code_only_when_the_entry_has_one() {
        let voucher = "You won {{prize_name}} on {{campaign_name}}!\
                       {{#if reward_code}} Code: {{reward_code}}.{{/if}}";
        let code_free =
            serde_json::json!({"prize_name": "Free coffee", "campaign_name": "Probe spin"});
        assert_eq!(
            crate::delivery::sender::render_template(voucher, &code_free),
            "You won Free coffee on Probe spin!",
            "a code-less prize must not leave a literal placeholder (or an empty \"Code: .\")"
        );
        let coded = serde_json::json!({
            "prize_name": "Free coffee",
            "campaign_name": "Probe spin",
            "reward_code": "REDEEM-AB12CD34",
        });
        assert_eq!(
            crate::delivery::sender::render_template(voucher, &coded),
            "You won Free coffee on Probe spin! Code: REDEEM-AB12CD34.",
            "a winner WITH a code keeps the shipped sentence unchanged"
        );

        // The scratch arm's twin row is exposed the same way and gets the same treatment.
        let scratch = "You won {{prize_name}}!{{#if reward_code}} Code: {{reward_code}}.{{/if}}";
        assert_eq!(
            crate::delivery::sender::render_template(
                scratch,
                &serde_json::json!({"prize_name": "Free coffee"})
            ),
            "You won Free coffee!"
        );
        assert_eq!(
            crate::delivery::sender::render_template(
                scratch,
                &serde_json::json!({"prize_name": "Free coffee", "reward_code": "REDEEM-99"})
            ),
            "You won Free coffee! Code: REDEEM-99."
        );

        // The HTML body's code line is the same conditional, so the wire carries no <p>Code: </p>.
        let html = "<h2>You won!</h2><p>Prize: <b>{{prize_name}}</b></p>\
                    {{#if reward_code}}<p>Code: <b>{{reward_code}}</b></p>{{/if}}";
        assert_eq!(
            crate::delivery::sender::render_template(html, &code_free),
            "<h2>You won!</h2><p>Prize: <b>Free coffee</b></p>"
        );
    }

    /// A prize-claiming stage-1 row goes only to an entry that actually won something
    /// (measured live 2026-10-18: a losing spin_wheel entrant was mailed "You won! Here is your
    /// prize" with `{{prize_name}}`/`{{reward_code}}` verbatim).
    #[test]
    fn a_prize_shaped_entry_row_is_only_sent_to_an_entry_that_won() {
        let lost = serde_json::json!({"campaign_name": "Spin", "first_name": "Ada"});
        let blank = serde_json::json!({"campaign_name": "Spin", "prize_name": "   "});
        let won = serde_json::json!({"campaign_name": "Spin", "prize_name": "Free coffee"});

        // spin_wheel: the loser gets the neutral acknowledgement, the winner the voucher
        assert_eq!(entry_template("spin_wheel", &lost), "entry_confirmation");
        assert_eq!(entry_template("spin_wheel", &blank), "entry_confirmation");
        assert_eq!(entry_template("spin_wheel", &won), "win_voucher");

        // scratch_card: same rule, its own rows
        assert_eq!(entry_template("scratch_card", &lost), "entry_confirmation");
        assert_eq!(
            entry_template("scratch_card", &won),
            "scratch_confirm_prize"
        );

        // an arm whose copy promises no prize is untouched by this guard
        assert_eq!(entry_template("quiz", &lost), "entry_ack");
        assert_eq!(entry_template("raffle", &lost), "entry_ticket");
        assert_eq!(entry_template("personality", &lost), "entry_confirmation");

        // a name on either list must be a row some arm actually selects, or the guard is dead
        for name in PRIZE_SHAPED_ENTRIES {
            assert!(
                LIFECYCLE_MAP.iter().any(|(_, entry, _)| entry == name),
                "prize-shaped entry '{name}' is NO arm's entry template, so this list is dead code"
            );
        }
        for name in PRIZE_SHAPED_FOLLOWUPS {
            assert!(
                LIFECYCLE_MAP
                    .iter()
                    .any(|(_, _, followup)| followup == name),
                "prize-shaped follow-up '{name}' is NO arm's follow-up, so this list is dead code"
            );
        }
    }

    /// The one drifted key whose mechanic exists: a scratch-card campaign must fire ITS rows,
    /// not fall through to the default pair.
    #[test]
    fn scratch_card_fires_its_own_rows() {
        assert_eq!(
            lifecycle_templates("scratch_card"),
            ("scratch_confirm_prize", "second_chance_replay")
        );
    }

    /// A creatable mechanic with no arm of its own still gets a mail (the default pair).
    #[test]
    fn an_armless_creatable_mechanic_gets_the_default_pair() {
        assert_eq!(lifecycle_templates("personality"), DEFAULT_LIFECYCLE);
        assert_eq!(lifecycle_templates("loyalty"), DEFAULT_LIFECYCLE);
    }

    /// The quiz's follow-up asks for the score, and ONLY the quiz gets that row (kanban
    /// t_d8eef6ae). The score has one producer on a served surface — the served quiz player ->
    /// `quiz_handler::submit_quiz` -> `entries.score` -> `entry_email_vars`'s `user_score` — so
    /// the row that promises `{{user_score}}` must be reachable from the quiz arm alone. The
    /// default pair keeps `challenge_share`, which was de-scored precisely because personality/
    /// chat/leaderboard/loyalty have no such producer.
    #[test]
    fn only_the_quiz_arm_asks_for_a_score() {
        assert_eq!(lifecycle_templates("quiz").1, "quiz_challenge_share");
        assert_eq!(DEFAULT_LIFECYCLE.1, "challenge_share");
        for (key, _entry, followup) in LIFECYCLE_MAP {
            assert_eq!(
                *followup == "quiz_challenge_share",
                *key == "quiz",
                "the score-shaped follow-up is reachable from arm '{key}' — only the quiz may \
                 select it, because only the quiz has a served score producer"
            );
        }
    }
}
