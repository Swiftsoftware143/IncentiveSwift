//! `referral_engine` — the referral REWARD LADDER and its abuse rules (kanban t_9fb638ee, item 1),
//! plus the rule-awarded badges shared with the leaderboard (item 3).
//!
//! # What was here before
//!
//! `handlers::viral_handler::handle_referral_credit` paid ONE hard-coded number
//! (`campaign.config.referrer_points`, default 10) to the REFERRER, once per earning action. The
//! friend who arrived through the link got nothing, there was no milestone, and the only abuse
//! rule was `referrer == earner`, which was written to `tracing::debug` — so a script could point a
//! second contact at its own code and farm points with no record anywhere.
//!
//! # What this module decides (and what it does not)
//!
//! * DOUBLE-SIDED: the referrer is paid `loyalty_programs.referral_points` (falling back to the
//!   campaign's `config.referrer_points`, then 10, so an untouched campaign keeps paying exactly
//!   what it paid before), and the friend is paid `loyalty_programs.referral_referee_points`
//!   (default 0 = no change for an owner who never set it).
//! * MILESTONE: every `referral_milestone_count` CONVERTED referrals pays the referrer
//!   `referral_milestone_bonus` once. Count 0 means no milestone, and that is the default.
//! * ABUSE: self-referral (same contact or the referrer's own address), same-IP (the friend's
//!   entry IP equals the referrer's last entry IP in this campaign) and velocity (more converted
//!   referrals from one code inside an hour than `referral_velocity_per_hour`). A refused referral
//!   writes a `referral_fraud_flags` row and pays nobody.
//!
//! NOT here: money, payouts, CAPTCHA, e-mail deliverability. Points are not cash in this app
//! (redemption is a separate, owner-approved path) and reward fulfilment is deliberately on hold.
//!
//! FAIL-OPEN on our own bugs, FAIL-CLOSED on a proven abuse rule: a lookup that errors must never
//! turn a valid entry into a 500, but a positive same-IP/self-referral match must refuse the reward.

use crate::error::AppError;
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

/// One campaign's facts this module needs. Read once per credit, never inferred from a caller.
pub struct CampaignRef {
    pub id: Uuid,
    pub account_id: Uuid,
    pub slug: String,
    pub config: Value,
    pub loyalty_program_id: Option<Uuid>,
}

/// The owner's published referral terms. Every field has a default that leaves an untouched
/// campaign behaving exactly as it did before this module existed.
#[derive(Debug, Clone, PartialEq)]
pub struct Ladder {
    pub referrer_points: i32,
    pub referee_points: i32,
    pub milestone_count: i32,
    pub milestone_bonus: i32,
    pub velocity_per_hour: i32,
    pub block_same_ip: bool,
}

impl Ladder {
    /// The pre-existing behaviour, used when a campaign has no loyalty programme (or the programme
    /// row cannot be read). `campaign.config.referrer_points` is honoured so a campaign that tuned
    /// the old number keeps it.
    pub fn legacy(config: &Value) -> Ladder {
        let referrer_points = config
            .get("referrer_points")
            .and_then(Value::as_i64)
            .map(|v| v.clamp(0, 1_000_000) as i32)
            .unwrap_or(10);
        Ladder {
            referrer_points,
            referee_points: 0,
            milestone_count: 0,
            milestone_bonus: 0,
            velocity_per_hour: 30,
            block_same_ip: true,
        }
    }
}

/// What one credit attempt did. Serialisable so a console/log can quote it.
#[derive(Debug, Clone, PartialEq)]
pub struct CreditOutcome {
    pub status: &'static str,
    pub referrer_points: i32,
    pub referee_points: i32,
    pub milestone_bonus: i32,
    pub fraud_reason: Option<String>,
}

impl CreditOutcome {
    fn paid(referrer: i32, referee: i32, milestone: i32) -> Self {
        CreditOutcome {
            status: "paid",
            referrer_points: referrer,
            referee_points: referee,
            milestone_bonus: milestone,
            fraud_reason: None,
        }
    }
    /// Held for the owner instead of auto-approved: the evidence is ambiguous (a shared network),
    /// so a human decides. No points move until they do.
    fn pending_review(reason: &str) -> Self {
        CreditOutcome {
            status: "pending_review",
            referrer_points: 0,
            referee_points: 0,
            milestone_bonus: 0,
            fraud_reason: Some(reason.to_string()),
        }
    }
    fn refused(reason: &str) -> Self {
        CreditOutcome {
            status: "refused",
            referrer_points: 0,
            referee_points: 0,
            milestone_bonus: 0,
            fraud_reason: Some(reason.to_string()),
        }
    }
    pub fn to_json(&self) -> Value {
        json!({
            "status": self.status,
            "referrer_points": self.referrer_points,
            "referee_points": self.referee_points,
            "milestone_bonus": self.milestone_bonus,
            "fraud_reason": self.fraud_reason,
        })
    }
}

pub async fn load_campaign(
    pool: &sqlx::PgPool,
    campaign_id: Uuid,
) -> Result<CampaignRef, AppError> {
    // Which programme pays this campaign's members. Three pointers have been written in this app's
    // history: the campaign's own forward column (set at campaign creation), a programme that names
    // the campaign (the console's programme form), and a campaign-less programme owned by the
    // workspace (what "+ Add Program" actually creates — it sends no campaign_id). Reading only the
    // forward column declared every console-made programme "not linked" and refused the ladder with
    // a sentence telling the operator to link one, which no screen could do. Resolve all three,
    // forward first.
    let row = sqlx::query(
        "SELECT c.id, c.account_id, c.slug, COALESCE(c.config, '{}'::jsonb) AS config, \
                COALESCE(c.loyalty_program_id, \
                    (SELECT lp.id FROM loyalty_programs lp WHERE lp.campaign_id = c.id \
                      ORDER BY lp.created_at LIMIT 1), \
                    (SELECT lp.id FROM loyalty_programs lp \
                      WHERE lp.account_id = c.account_id AND lp.campaign_id IS NULL \
                        AND lp.is_active = true ORDER BY lp.created_at LIMIT 1)) AS loyalty_program_id \
         FROM campaigns c WHERE c.id = $1",
    )
    .bind(campaign_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;
    Ok(CampaignRef {
        id: row.get("id"),
        account_id: row.get("account_id"),
        slug: row.get("slug"),
        config: row.get("config"),
        loyalty_program_id: row.get("loyalty_program_id"),
    })
}

/// The owner's terms for this campaign. A campaign without a programme keeps the legacy numbers.
pub async fn load_ladder(pool: &sqlx::PgPool, camp: &CampaignRef) -> Ladder {
    let Some(program_id) = camp.loyalty_program_id else {
        return Ladder::legacy(&camp.config);
    };
    let row = sqlx::query(
        "SELECT referral_points, referral_referee_points, referral_milestone_count, \
                referral_milestone_bonus, referral_velocity_per_hour, referral_block_same_ip \
         FROM loyalty_programs WHERE id = $1",
    )
    .bind(program_id)
    .fetch_optional(pool)
    .await;
    match row {
        Ok(Some(r)) => {
            let mut ladder = Ladder::legacy(&camp.config);
            // A programme's own number wins when it is set; 0 is a real choice ("pay the referrer
            // nothing") only for the referee side, so the referrer keeps the legacy fallback when
            // the programme never configured one.
            let referral_points: i32 = r.get("referral_points");
            if referral_points > 0 {
                ladder.referrer_points = referral_points;
            }
            ladder.referee_points = r.get::<i32, _>("referral_referee_points").max(0);
            ladder.milestone_count = r.get::<i32, _>("referral_milestone_count").max(0);
            ladder.milestone_bonus = r.get::<i32, _>("referral_milestone_bonus").max(0);
            ladder.velocity_per_hour = r.get::<i32, _>("referral_velocity_per_hour").max(1);
            ladder.block_same_ip = r.get::<bool, _>("referral_block_same_ip");
            ladder
        }
        // A deleted/unreadable programme must not break the entry path; the campaign's own numbers
        // are still a published offer.
        Ok(None) | Err(_) => Ladder::legacy(&camp.config),
    }
}

/// One attempted referral credit.
pub struct Credit<'a> {
    pub campaign_id: Uuid,
    pub referral_id: Uuid,
    pub referrer_contact_id: Option<Uuid>,
    pub earning_contact_id: Uuid,
    pub already_converted: bool,
    pub referee_email: Option<&'a str>,
    pub ip: Option<&'a str>,
    pub action_type: &'a str,
}

/// The operator-facing sentence for a refusal reason. The vocabulary ('self_referral', 'same_ip',
/// 'velocity') is owned by `credit` above; the screen and the MCP list render THIS, so a new rule
/// cannot reach an operator as a raw token.
pub fn reason_label(reason: &str) -> &'static str {
    match reason {
        "self_referral" => "The friend is the sharer — a self-referral",
        "same_ip" => "The friend joined from the same IP address as the sharer",
        "same_ip_subnet" => "Held for review: the friend joined from the sharer's own network",
        "velocity" => "Too many joined referrals from this code inside an hour",
        _ => "Refused by a referral abuse rule",
    }
}

/// Judge, then pay. The single entry point `handle_referral_credit` calls.
pub async fn credit(state: &AppState, input: Credit<'_>) -> Result<CreditOutcome, AppError> {
    let camp = load_campaign(&state.db, input.campaign_id).await?;
    let Some(referrer) = input.referrer_contact_id else {
        return Ok(CreditOutcome {
            status: "no_referrer",
            referrer_points: 0,
            referee_points: 0,
            milestone_bonus: 0,
            fraud_reason: None,
        });
    };

    // 1. Self-referral: a code cannot pay its own owner. Recorded, not debug-logged.
    if referrer == input.earning_contact_id {
        record_flag(
            state,
            &camp,
            input.referral_id,
            input.earning_contact_id,
            input.referee_email,
            input.ip,
            "self_referral",
            "the earning contact owns this referral code",
            false,
        )
        .await;
        return Ok(CreditOutcome::refused("self_referral"));
    }

    let ladder = load_ladder(&state.db, &camp).await;

    // 2. The friend's address is the code owner's own address.
    if let (Some(friend), true) = (
        input.referee_email.map(str::trim),
        input.referee_email.is_some(),
    ) {
        if !friend.is_empty() && same_contact_email(&state.db, referrer, friend).await {
            record_flag(
                state,
                &camp,
                input.referral_id,
                input.earning_contact_id,
                input.referee_email,
                input.ip,
                "self_referral",
                "the friend's address is the code owner's own address",
                false,
            )
            .await;
            return Ok(CreditOutcome::refused("self_referral"));
        }
    }

    // 3. Same IP / SUBNET as the code owner's own last entry in this campaign.
    //
    // David, 2026-12-12 (kanban t_570d3193): a shared office or mobile network is not proof of a
    // double identity, so this arm no longer refuses outright — it HOLDS the reward for the owner
    // (`pending_review`) and pays nobody until they decide. The exact-IP arm is unchanged in
    // spirit: same address or same /24 (IPv4) / /64 (IPv6) is the trigger.
    if ladder.block_same_ip {
        if let (Some(ip), true) = (input.ip.map(str::trim), input.ip.is_some()) {
            if !ip.is_empty() {
                if let Some(owner_ip) = referrer_last_ip(&state.db, camp.id, referrer).await {
                    if crate::actions::same_subnet(ip, &owner_ip) {
                        record_flag(
                            state,
                            &camp,
                            input.referral_id,
                            input.earning_contact_id,
                            input.referee_email,
                            input.ip,
                            "same_ip_subnet",
                            "the friend arrived from the same IP/subnet as the code owner's last entry",
                            true,
                        )
                        .await;
                        return Ok(CreditOutcome::pending_review("same_ip_subnet"));
                    }
                }
            }
        }
    }

    // 4. Velocity: how many referrals this code converted in the last hour.
    let recent = conversions_last_hour(&state.db, camp.id, referrer).await;
    if recent >= ladder.velocity_per_hour as i64 {
        record_flag(
            state,
            &camp,
            input.referral_id,
            input.earning_contact_id,
            input.referee_email,
            input.ip,
            "velocity",
            &format!(
                "{recent} referrals from this code in the last hour (owner's ceiling {})",
                ladder.velocity_per_hour
            ),
            false,
        )
        .await;
        return Ok(CreditOutcome::refused("velocity"));
    }

    // ── WHEN does this referral pay? (David, 2026-12-07) ─────────────────────────────────────
    //
    // 'verified_purchase' (the default, and David's decision) parks the referral as PENDING and pays
    // nothing. The money arrives only when the PAYMENT PATH records a verified purchase for the
    // friend (`referral_vesting::record`). 'signup' keeps the old behaviour, but through the same
    // ledger, so a second arrival for the same friend cannot pay twice.
    match vesting_trigger(&camp.config) {
        "signup" => {
            let claim = crate::referral_vesting::claim_signup(
                state,
                &camp,
                input.referral_id,
                referrer,
                input.earning_contact_id,
                input.referee_email,
                input.action_type,
                &ladder,
            )
            .await?;
            let Some(credit_id) = claim else {
                // The unique index says this friend was already paid in this campaign.
                return Ok(CreditOutcome {
                    status: "already_credited",
                    referrer_points: 0,
                    referee_points: 0,
                    milestone_bonus: 0,
                    fraud_reason: None,
                });
            };
            let (paid_referrer, paid_referee, milestone) = settle(
                state,
                &camp,
                input.referral_id,
                referrer,
                Some(input.earning_contact_id),
                &ladder,
                input.action_type,
            )
            .await?;
            crate::referral_vesting::stamp_points(
                &state.db,
                credit_id,
                paid_referrer,
                paid_referee,
                &format!("credited on signup via {}", input.action_type),
            )
            .await?;
            Ok(CreditOutcome::paid(paid_referrer, paid_referee, milestone))
        }
        _ => {
            crate::referral_vesting::park_pending(
                state,
                &camp,
                input.referral_id,
                referrer,
                input.earning_contact_id,
                input.referee_email,
                input.already_converted,
                input.action_type,
            )
            .await?;
            Ok(CreditOutcome {
                status: "pending_purchase",
                referrer_points: 0,
                referee_points: 0,
                milestone_bonus: 0,
                fraud_reason: None,
            })
        }
    }
}

/// Pay the ladder for ONE referral and record every consequence: the conversion, the credit log, the
/// balance, the reward log, the referee side, the milestone bonus, the campaign's own milestone engine
/// and the badges. The ladder, its caps and its floors are untouched by the trigger — this is the SAME
/// payment code whether the trigger was a signup or a verified purchase.
pub async fn settle(
    state: &AppState,
    camp: &CampaignRef,
    referral_id: Uuid,
    referrer: Uuid,
    earning_contact_id: Option<Uuid>,
    ladder: &Ladder,
    action_type: &str,
) -> Result<(i32, i32, i32), AppError> {
    if let Some(friend) = earning_contact_id {
        crate::db::viral::mark_referral_converted(&state.db, &referral_id, &friend).await?;
    }

    if ladder.referrer_points > 0 {
        crate::db::viral::log_referral_credit(
            &state.db,
            &referral_id,
            Some(referrer),
            &camp.id,
            None,
            action_type,
            ladder.referrer_points,
        )
        .await?;
        crate::db::viral::upsert_campaign_points(
            &state.db,
            &camp.id,
            &referrer,
            ladder.referrer_points,
        )
        .await?;
        log_reward(
            &state.db,
            referral_id,
            camp.id,
            Some(referrer),
            "referrer",
            ladder.referrer_points,
            action_type,
        )
        .await;
    }

    let mut paid_referee = 0;
    if let Some(friend) = earning_contact_id {
        if ladder.referee_points > 0 {
            crate::db::viral::upsert_campaign_points(
                &state.db,
                &camp.id,
                &friend,
                ladder.referee_points,
            )
            .await?;
            log_reward(
                &state.db,
                referral_id,
                camp.id,
                Some(friend),
                "referee",
                ladder.referee_points,
                action_type,
            )
            .await;
            sqlx::query(
                "UPDATE campaign_referrals SET points_to_referee = points_to_referee + $1 WHERE id = $2",
            )
            .bind(ladder.referee_points)
            .bind(referral_id)
            .execute(&state.db)
            .await?;
            paid_referee = ladder.referee_points;
        }
    }

    // Milestone: every N converted referrals, once.
    let mut milestone_bonus = 0;
    if ladder.milestone_count > 0 && ladder.milestone_bonus > 0 {
        let converted = conversions_total(&state.db, camp.id, referrer).await;
        if converted > 0 && converted % ladder.milestone_count as i64 == 0 {
            milestone_bonus = ladder.milestone_bonus;
            crate::db::viral::upsert_campaign_points(
                &state.db,
                &camp.id,
                &referrer,
                milestone_bonus,
            )
            .await?;
            log_reward(
                &state.db,
                referral_id,
                camp.id,
                Some(referrer),
                "milestone",
                milestone_bonus,
                &format!("{converted} converted referrals"),
            )
            .await;
        }
    }

    // The campaign's own points-milestone engine already runs off the balance; keep that behaviour
    // for the referrer (an award can legitimately cross a threshold).
    if let Ok(points) = crate::db::viral::get_campaign_points(&state.db, &camp.id, &referrer).await
    {
        let _ = crate::mechanics::milestone_engine::check_milestones(
            state, &camp.id, &referrer, points,
        )
        .await;
    }

    // Badges: the rule engine reads real totals, so a referral can be the event that earns one.
    let _ = evaluate_badges(state, camp, referrer).await;
    if let Some(friend) = earning_contact_id {
        let _ = evaluate_badges(state, camp, friend).await;
    }

    Ok((ladder.referrer_points, paid_referee, milestone_bonus))
}

/// The trigger that was in force when a referral counted (David, 2026-12-07). Stored per campaign so
/// one workspace can pay on signup while another waits for a verified purchase.
pub fn vesting_trigger(config: &Value) -> &'static str {
    match config
        .get("referral_vesting_trigger")
        .and_then(Value::as_str)
    {
        Some("signup") => "signup",
        _ => "verified_purchase",
    }
}

async fn same_contact_email(pool: &sqlx::PgPool, contact_id: Uuid, email: &str) -> bool {
    let row = sqlx::query("SELECT email FROM contacts WHERE id = $1")
        .bind(contact_id)
        .fetch_optional(pool)
        .await;
    match row {
        Ok(Some(r)) => r
            .get::<Option<String>, _>("email")
            .map(|e| e.eq_ignore_ascii_case(email))
            .unwrap_or(false),
        _ => false,
    }
}

async fn referrer_last_ip(
    pool: &sqlx::PgPool,
    campaign_id: Uuid,
    referrer: Uuid,
) -> Option<String> {
    let row = sqlx::query(
        "SELECT ip_address FROM entries \
         WHERE campaign_id = $1 AND contact_id = $2 AND ip_address IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(campaign_id)
    .bind(referrer)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()?;
    row.get::<Option<String>, _>("ip_address")
}

async fn conversions_last_hour(pool: &sqlx::PgPool, campaign_id: Uuid, referrer: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM campaign_referrals \
         WHERE campaign_id = $1 AND referrer_contact_id = $2 \
           AND converted = true AND converted_at > now() - interval '1 hour'",
    )
    .bind(campaign_id)
    .bind(referrer)
    .fetch_one(pool)
    .await
    .unwrap_or(0)
}

async fn conversions_total(pool: &sqlx::PgPool, campaign_id: Uuid, referrer: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM campaign_referrals \
         WHERE campaign_id = $1 AND referrer_contact_id = $2 AND converted = true",
    )
    .bind(campaign_id)
    .bind(referrer)
    .fetch_one(pool)
    .await
    .unwrap_or(0)
}

/// Record a refused reward. Best-effort: a flag write must never fail the entry path, but it is
/// logged at `warn` when it cannot be written so the refusal is never invisible.
#[allow(clippy::too_many_arguments)]
async fn record_flag(
    state: &AppState,
    camp: &CampaignRef,
    referral_id: Uuid,
    referee_contact_id: Uuid,
    referee_email: Option<&str>,
    ip: Option<&str>,
    reason: &str,
    detail: &str,
    pending: bool,
) {
    let r = sqlx::query(
        "INSERT INTO referral_fraud_flags \
         (campaign_id, referral_id, account_id, referee_contact_id, referee_email, ip, reason, detail, status) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(camp.id)
    .bind(referral_id)
    .bind(camp.account_id)
    .bind(referee_contact_id)
    .bind(referee_email)
    .bind(ip)
    .bind(reason)
    .bind(detail)
    .bind(if pending { "pending_review" } else { "open" })
    .execute(&state.db)
    .await;

    // The referral itself wears the flag, so the stats screen can show the state without a join.
    // A held referral reads `pending_review`; a refused one keeps `flagged`.
    let _ = sqlx::query(
        "UPDATE campaign_referrals SET fraud_status = $4, referee_email = COALESCE($2, referee_email), \
                signup_ip = COALESCE($3, signup_ip) WHERE id = $1",
    )
    .bind(referral_id)
    .bind(referee_email)
    .bind(ip)
    .bind(if pending { "pending_review" } else { "flagged" })
    .execute(&state.db)
    .await;

    if let Err(e) = r {
        tracing::warn!(
            "referral {} on campaign {} refused ({reason}) but the flag could not be recorded: {e}",
            referral_id,
            camp.slug
        );
    }
}

async fn log_reward(
    pool: &sqlx::PgPool,
    referral_id: Uuid,
    campaign_id: Uuid,
    contact_id: Option<Uuid>,
    side: &str,
    points: i32,
    detail: &str,
) {
    let _ = sqlx::query(
        "INSERT INTO referral_reward_log (referral_id, campaign_id, contact_id, side, points, detail) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(referral_id)
    .bind(campaign_id)
    .bind(contact_id)
    .bind(side)
    .bind(points)
    .bind(detail)
    .execute(pool)
    .await;
}

// ── Badges: a rule evaluated against real totals ────────────────────────────────────────────────

/// The five rule kinds the engine understands. Stored as text in `loyalty_badges.rule_kind`.
pub const RULE_KINDS: [&str; 5] = [
    "points",
    "lifetime_points",
    "referrals",
    "checkins",
    "streak",
];

/// Default definitions seeded for a campaign that has none, so "leaderboard and badges" is real on
/// day one instead of an empty table an owner must discover and fill.
pub const DEFAULT_BADGES: [(&str, &str, &str, &str, i32, &str); 5] = [
    (
        "first_points",
        "First Points",
        "Earned the first point in this campaign",
        "points",
        1,
        "#0ea5e9",
    ),
    (
        "century",
        "Century",
        "Reached 100 points",
        "points",
        100,
        "#8b5cf6",
    ),
    (
        "connector",
        "Connector",
        "Brought 3 friends who joined",
        "referrals",
        3,
        "#f59e0b",
    ),
    (
        "regular",
        "Regular",
        "Checked in 10 times",
        "checkins",
        10,
        "#10b981",
    ),
    (
        "streak_7",
        "Seven-Day Streak",
        "Seven check-ins in a row",
        "streak",
        7,
        "#ef4444",
    ),
];

/// Seed the defaults for a campaign that has no badge definitions yet. Idempotent through the
/// `loyalty_badges_scope_key` unique index, so two concurrent readers cannot double-seed.
pub async fn ensure_default_badges(
    pool: &sqlx::PgPool,
    account_id: Uuid,
    campaign_id: Uuid,
) -> Result<(), AppError> {
    let existing: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM loyalty_badges WHERE account_id = $1 AND campaign_id = $2",
    )
    .bind(account_id)
    .bind(campaign_id)
    .fetch_one(pool)
    .await?;
    if existing > 0 {
        return Ok(());
    }
    for (key, name, description, rule_kind, threshold, color) in DEFAULT_BADGES {
        sqlx::query(
            "INSERT INTO loyalty_badges \
             (account_id, campaign_id, key, name, description, rule_kind, threshold, color) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT DO NOTHING",
        )
        .bind(account_id)
        .bind(campaign_id)
        .bind(key)
        .bind(name)
        .bind(description)
        .bind(rule_kind)
        .bind(threshold)
        .bind(color)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// A member's real totals, the only inputs a badge rule may use.
#[derive(Debug, Default, Clone)]
pub struct MemberTotals {
    pub points: i64,
    pub lifetime_points: i64,
    pub referrals: i64,
    pub checkins: i64,
    pub streak: i64,
}

pub async fn member_totals(
    pool: &sqlx::PgPool,
    campaign_id: Uuid,
    contact_id: Uuid,
) -> MemberTotals {
    let row = sqlx::query(
        "SELECT COALESCE(points_balance, 0) AS points, COALESCE(lifetime_points, 0) AS lifetime_points \
         FROM campaign_points_balance WHERE campaign_id = $1 AND contact_id = $2",
    )
    .bind(campaign_id)
    .bind(contact_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    let referrals: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM campaign_referrals \
         WHERE campaign_id = $1 AND referrer_contact_id = $2 AND converted = true",
    )
    .bind(campaign_id)
    .bind(contact_id)
    .fetch_one(pool)
    .await
    .unwrap_or(0);

    let checkin_row = sqlx::query(
        "SELECT COUNT(lc.id) AS checkins, COALESCE(MAX(lm.current_streak), 0) AS streak \
         FROM loyalty_members lm LEFT JOIN loyalty_checkins lc ON lc.member_id = lm.id \
         WHERE lm.contact_id = $1 GROUP BY lm.id",
    )
    .bind(contact_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    MemberTotals {
        points: row
            .as_ref()
            .map(|r| r.get::<i32, _>("points") as i64)
            .unwrap_or(0),
        lifetime_points: row
            .as_ref()
            .map(|r| r.get::<i32, _>("lifetime_points") as i64)
            .unwrap_or(0),
        referrals,
        checkins: checkin_row
            .as_ref()
            .map(|r| r.get::<i64, _>("checkins"))
            .unwrap_or(0),
        streak: checkin_row
            .as_ref()
            .map(|r| r.get::<i32, _>("streak") as i64)
            .unwrap_or(0),
    }
}

/// Award every active badge whose rule the member now satisfies. Returns the keys awarded NOW
/// (an already-held badge is not re-awarded, and returns nothing).
pub async fn evaluate_badges(
    state: &AppState,
    camp: &CampaignRef,
    contact_id: Uuid,
) -> Result<Vec<String>, AppError> {
    let totals = member_totals(&state.db, camp.id, contact_id).await;
    let badges = sqlx::query(
        "SELECT id, key, name, rule_kind, threshold, COALESCE(campaign_id, $1::uuid) AS resolved_campaign \
         FROM loyalty_badges \
         WHERE account_id = $2 AND is_active = true \
           AND (campaign_id = $1 OR campaign_id IS NULL)",
    )
    .bind(camp.id)
    .bind(camp.account_id)
    .fetch_all(&state.db)
    .await?;

    let mut awarded = Vec::new();
    for b in badges {
        let kind: String = b.get("rule_kind");
        let threshold: i32 = b.get("threshold");
        let reached = match kind.as_str() {
            "points" => totals.points,
            "lifetime_points" => totals.lifetime_points,
            "referrals" => totals.referrals,
            "checkins" => totals.checkins,
            "streak" => totals.streak,
            _ => -1,
        };
        if reached < threshold as i64 {
            continue;
        }
        let badge_id: Uuid = b.get("id");
        let key: String = b.get("key");
        let res = sqlx::query(
            "INSERT INTO member_badges (account_id, campaign_id, contact_id, badge_id, rule_snapshot, reason) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (contact_id, badge_id) DO NOTHING",
        )
        .bind(camp.account_id)
        .bind(camp.id)
        .bind(contact_id)
        .bind(badge_id)
        .bind(json!({"rule_kind": kind, "threshold": threshold, "value": reached}))
        .bind(format!("rule {kind} >= {threshold} (member value {reached})"))
        .execute(&state.db)
        .await?;
        if res.rows_affected() > 0 {
            awarded.push(key);
        }
    }
    Ok(awarded)
}

/// Standings from real balances. Names are shortened (first name + last initial) because this is
/// rendered on a PUBLIC widget as well as in the console.
pub async fn leaderboard(
    pool: &sqlx::PgPool,
    campaign_id: Uuid,
    limit: i64,
) -> Result<Vec<Value>, AppError> {
    let rows = sqlx::query(
        "SELECT cpb.contact_id, cpb.points_balance, cpb.lifetime_points, \
                COALESCE(NULLIF(trim(c.first_name), ''), 'Member') AS first_name, \
                COALESCE(NULLIF(trim(c.last_name), ''), '') AS last_name, \
                (SELECT COUNT(*) FROM member_badges mb WHERE mb.contact_id = cpb.contact_id \
                   AND (mb.campaign_id = cpb.campaign_id OR mb.campaign_id IS NULL)) AS badges \
         FROM campaign_points_balance cpb \
         LEFT JOIN contacts c ON c.id = cpb.contact_id \
         WHERE cpb.campaign_id = $1 AND cpb.points_balance > 0 \
         ORDER BY cpb.points_balance DESC, cpb.lifetime_points DESC, cpb.contact_id \
         LIMIT $2",
    )
    .bind(campaign_id)
    .bind(limit.clamp(1, 100))
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            let first: String = r.get("first_name");
            let last: String = r.get("last_name");
            let display = if last.is_empty() {
                first
            } else {
                format!("{} {}.", first, last.chars().next().unwrap_or(' '))
            };
            json!({
                "rank": i + 1,
                "contact_id": r.get::<Uuid, _>("contact_id"),
                "name": display,
                "points": r.get::<i32, _>("points_balance"),
                "lifetime_points": r.get::<i32, _>("lifetime_points"),
                "badges": r.get::<i64, _>("badges"),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_ladder_keeps_the_old_referrer_number() {
        let l = Ladder::legacy(&json!({"referrer_points": 25}));
        assert_eq!(l.referrer_points, 25);
        assert_eq!(l.referee_points, 0);
        assert_eq!(l.milestone_count, 0);
        assert!(l.block_same_ip);
    }

    #[test]
    fn legacy_ladder_defaults_to_ten_and_no_friend_payout() {
        let l = Ladder::legacy(&json!({}));
        assert_eq!(l.referrer_points, 10);
        assert_eq!(l.referee_points, 0);
    }

    #[test]
    fn a_refusal_pays_nobody_and_names_its_reason() {
        let o = CreditOutcome::refused("same_ip");
        assert_eq!(o.status, "refused");
        assert_eq!(o.referrer_points + o.referee_points + o.milestone_bonus, 0);
        assert_eq!(o.fraud_reason.as_deref(), Some("same_ip"));
    }

    #[test]
    fn every_default_badge_uses_a_known_rule_kind() {
        for (_, _, _, kind, threshold, _) in DEFAULT_BADGES {
            assert!(RULE_KINDS.contains(&kind), "unknown rule kind {kind}");
            assert!(threshold > 0);
        }
    }
}
