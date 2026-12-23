//! Automatic PARTICIPATION rewards for judged photo contests (kanban t_5952bfee).
//!
//! WHY (David, 2026-12-23): the operator could give a bank reward to a winner BY HAND (t_3d47ac22)
//! and nothing paid a participant automatically. This module is that arm. Every rule is PER
//! CONTEST because other operators run their contests differently:
//!
//! * **Who gets paid** — a participant who submits a photo AND gives a name + email, ONCE per
//!   participant per contest. A submission without an email still counts; it just pays nothing.
//! * **Which reward** — the reward assigned to the contest (`participation_reward_id`), falling
//!   back to the reward bank's lowest-value active reward (data-driven default, no name hard-coded).
//! * **The switch** — `participation_reward_enabled` turns automatic payouts on or off.
//! * **Ceilings** — the bank's own stock cap (enforced inside `issue`) and an optional per-contest
//!   cap are both respected. When either is empty the attempt is recorded `out_of_stock` and shown,
//!   never silently dropped.
//! * **The grand prize** — still given BY HAND from the ranked tally; this module never touches it.
//!
//! ONE OUTBOX: a payout goes through `rewards::delivery::issue` — the same atomic outbox every win
//! uses (stock cap, approval threshold, one sender). This module never sends anything itself.
//!
//! PROVENANCE: every row this module writes is stamped `rendered->>'award_source' = 'participation'`
//! — the console tells it apart from a hand-given award by that marker, and the once-per-participant
//! guard counts only its own rows.

use crate::error::AppError;
use crate::rewards::delivery;
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Provenance marker on every delivery row this module writes (see the module note).
pub const AWARD_SOURCE: &str = "participation";

/// The contest's participation-reward settings as the console, the MCP door and the pay trigger
/// all read them.
#[derive(Debug, Clone, Default)]
pub struct ParticipationSettings {
    pub enabled: bool,
    pub reward_id: Option<Uuid>,
    pub reward_name: Option<String>,
    pub cap: Option<i32>,
    pub default_reward_id: Option<Uuid>,
    pub default_reward_name: Option<String>,
}

impl ParticipationSettings {
    /// Shape returned by the gallery JSON and the MCP gallery tool.
    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "reward_id": self.reward_id,
            "reward_name": self.reward_name,
            "cap": self.cap,
            "default_reward_id": self.default_reward_id,
            "default_reward_name": self.default_reward_name,
        })
    }
}

/// The account's default participation reward: the lowest-value active reward that is actually
/// delivered to the recipient (`delivery_kind <> 'none'`). Data-driven so a renamed or reordered
/// bank keeps working without a code change.
pub async fn default_reward(
    db: &PgPool,
    account_id: Uuid,
) -> Result<(Option<Uuid>, Option<String>), AppError> {
    let row = sqlx::query(
        "SELECT id, name FROM rewards \
          WHERE account_id = $1 AND is_active = true AND delivery_kind <> 'none' \
          ORDER BY value_cents ASC, name ASC LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await?;
    Ok(match row {
        Some(r) => (Some(r.get("id")), Some(r.get("name"))),
        None => (None, None),
    })
}

/// Read the contest's participation settings. A saved reward that has since been deactivated keeps
/// its id (and its stored name is reported as `None` so the console can show it as unusable); a
/// contest that never picked one falls back to the bank's default.
pub async fn settings(
    db: &PgPool,
    campaign_id: Uuid,
    account_id: Uuid,
) -> Result<ParticipationSettings, AppError> {
    let row = sqlx::query(
        "SELECT participation_reward_enabled, participation_reward_id, participation_reward_cap \
           FROM campaign_gallery_settings WHERE campaign_id = $1",
    )
    .bind(campaign_id)
    .fetch_optional(db)
    .await?;
    let (enabled, reward_id, cap) = match row {
        Some(r) => (
            r.get::<bool, _>("participation_reward_enabled"),
            r.get::<Option<Uuid>, _>("participation_reward_id"),
            r.get::<Option<i32>, _>("participation_reward_cap"),
        ),
        None => (false, None, None),
    };
    let reward_name: Option<String> = match reward_id {
        Some(rid) => {
            sqlx::query_scalar("SELECT name FROM rewards WHERE id = $1 AND account_id = $2")
                .bind(rid)
                .bind(account_id)
                .fetch_optional(db)
                .await?
        }
        None => None,
    };
    let (default_reward_id, default_reward_name) = default_reward(db, account_id).await?;
    Ok(ParticipationSettings {
        enabled,
        reward_id,
        reward_name,
        cap,
        default_reward_id,
        default_reward_name,
    })
}

/// The ONE write of the participation settings — shared by the REST gallery PUT handler and the
/// MCP `set_gallery` tool, so the two doors can never disagree on validation or the row shape.
pub async fn set_participation(
    db: &PgPool,
    campaign_id: Uuid,
    account_id: Uuid,
    enabled: bool,
    reward_id: Option<Uuid>,
    cap: Option<i32>,
) -> Result<(), AppError> {
    if let Some(c) = cap {
        if c < 0 {
            return Err(AppError::BadRequest(
                "The number of participants to reward cannot be negative.".into(),
            ));
        }
    }
    if let Some(rid) = reward_id {
        let found: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM rewards WHERE id = $1 AND account_id = $2")
                .bind(rid)
                .bind(account_id)
                .fetch_optional(db)
                .await?;
        if found.is_none() {
            return Err(AppError::BadRequest(
                "That reward is not in this reward bank.".into(),
            ));
        }
    }
    if enabled && reward_id.is_none() {
        let (default_id, _) = default_reward(db, account_id).await?;
        if default_id.is_none() {
            return Err(AppError::BadRequest(
                "This reward bank has no active reward to give participants — pick a reward or add one first."
                    .into(),
            ));
        }
    }
    sqlx::query(
        "INSERT INTO campaign_gallery_settings \
             (campaign_id, participation_reward_enabled, participation_reward_id, \
              participation_reward_cap, updated_at) \
         VALUES ($1,$2,$3,$4, now()) \
         ON CONFLICT (campaign_id) DO UPDATE SET \
           participation_reward_enabled = EXCLUDED.participation_reward_enabled, \
           participation_reward_id = EXCLUDED.participation_reward_id, \
           participation_reward_cap = EXCLUDED.participation_reward_cap, \
           updated_at = now()",
    )
    .bind(campaign_id)
    .bind(enabled)
    .bind(reward_id)
    .bind(cap)
    .execute(db)
    .await?;
    Ok(())
}

/// Every automatic participation-reward attempt for one contest, newest first, for the operator's
/// ranked tally: `(entry_id, code, status)`.
pub async fn deliveries_by_entry(
    db: &PgPool,
    account_id: Uuid,
    campaign_id: Uuid,
) -> Result<Vec<(Uuid, String, String)>, AppError> {
    let rows = sqlx::query(
        "SELECT entry_id, code, status FROM reward_deliveries \
          WHERE tenant_id = $1 AND campaign_id = $2 AND entry_id IS NOT NULL \
            AND rendered->>'award_source' = $3 \
          ORDER BY created_at DESC",
    )
    .bind(account_id)
    .bind(campaign_id)
    .bind(AWARD_SOURCE)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| (r.get("entry_id"), r.get("code"), r.get("status")))
        .collect())
}

/// Called right after a public photo entry is stored. Pays the contest's participation reward to
/// the entrant when the contest has it switched on, the entrant gave an email, and this contact
/// has not already been paid for this contest. Returns the outcome shown to the entrant (or `None`
/// when nothing applies). NEVER fails the entry: a reward problem is logged and reported, not
/// raised — the photo is already in.
pub async fn on_entry_submitted(
    state: &AppState,
    campaign_id: Uuid,
    account_id: Uuid,
    entry_id: Uuid,
    contact_id: Uuid,
    email: Option<&str>,
) -> Option<Value> {
    let email = email.map(str::trim).filter(|e| !e.is_empty());
    let s = match settings(&state.db, campaign_id, account_id).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, campaign = %campaign_id, "participation reward: could not read the contest settings");
            return None;
        }
    };
    if !s.enabled || s.cap == Some(0) {
        return None;
    }
    // A submission without an email still counts — it just pays nothing automatically (David).
    let email = email?;
    let ws: Result<Option<Option<Uuid>>, _> =
        sqlx::query_scalar("SELECT workspace_id FROM campaigns WHERE id = $1 AND account_id = $2")
            .bind(campaign_id)
            .bind(account_id)
            .fetch_optional(&state.db)
            .await;
    let Some(workspace_id) = ws.ok().flatten().flatten() else {
        tracing::warn!(campaign = %campaign_id, "participation reward: campaign has no workspace");
        return None;
    };

    // Serialise every participant payment for this contest so the once-per-participant guard and
    // the per-contest cap can never be raced by two submissions at the same moment.
    let key = advisory_key(campaign_id);
    let mut conn = match state.db.acquire().await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "participation reward: no database connection");
            return None;
        }
    };
    if let Err(e) = sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(key)
        .execute(&mut *conn)
        .await
    {
        tracing::warn!(error = %e, "participation reward: could not take the contest lock");
        return None;
    }
    let outcome = pay_locked(
        state,
        campaign_id,
        account_id,
        workspace_id,
        entry_id,
        contact_id,
        email,
        &s,
    )
    .await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(key)
        .execute(&mut *conn)
        .await;
    outcome
}

/// The payment decision, run while holding this contest's advisory lock.
#[allow(clippy::too_many_arguments)]
async fn pay_locked(
    state: &AppState,
    campaign_id: Uuid,
    account_id: Uuid,
    workspace_id: Uuid,
    entry_id: Uuid,
    contact_id: Uuid,
    email: &str,
    s: &ParticipationSettings,
) -> Option<Value> {
    // 1. Once per participant per contest: a row already issued (or on its way) for this contact
    //    in this contest ends the attempt — a second photo never pays twice.
    let already: Option<String> = sqlx::query_scalar(
        "SELECT code FROM reward_deliveries \
          WHERE tenant_id = $1 AND campaign_id = $2 AND contact_id = $3 \
            AND rendered->>'award_source' = $4 \
            AND status NOT IN ('out_of_stock','denied','failed') \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(account_id)
    .bind(campaign_id)
    .bind(contact_id)
    .bind(AWARD_SOURCE)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    if already.is_some() {
        return Some(json!({
            "status": "already_rewarded",
            "message": "You have already received the participation reward for this contest.",
        }));
    }

    // 2. Which reward: the contest's own pick, else the bank's lowest-value active reward.
    let reward_id = match s.reward_id.or(s.default_reward_id) {
        Some(id) => id,
        None => {
            return Some(json!({
                "status": "out_of_stock",
                "message": "This contest's participation reward is not set up yet — the organiser has been told.",
            }))
        }
    };
    let active: Option<String> = sqlx::query_scalar(
        "SELECT name FROM rewards WHERE id = $1 AND account_id = $2 AND is_active = true",
    )
    .bind(reward_id)
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let reward_name: String = match active {
        Some(n) => n,
        None => {
            // The assigned reward was switched off (or vanished): record the attempt honestly
            // instead of paying a different card than the operator chose, and never drop it.
            let reason =
                "The reward assigned to this contest is no longer active in the reward bank.";
            let name = sqlx::query_scalar::<_, String>(
                "SELECT name FROM rewards WHERE id = $1 AND account_id = $2",
            )
            .bind(reward_id)
            .bind(account_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| "the contest reward".to_string());
            record_refusal(
                state,
                account_id,
                workspace_id,
                reward_id,
                campaign_id,
                contact_id,
                Some(entry_id),
                Some(email),
                &name,
                reason,
            )
            .await;
            return Some(json!({
                "status": "out_of_stock",
                "message": "This contest's reward is out of stock — the organiser has been told. Your entry still counts.",
            }));
        }
    };

    // 3. The contest's own ceiling. Counts what was actually paid (not refusals).
    if let Some(cap) = s.cap {
        let Ok(paid) = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM reward_deliveries \
              WHERE tenant_id = $1 AND campaign_id = $2 \
                AND rendered->>'award_source' = $3 \
                AND status NOT IN ('out_of_stock','denied','failed')",
        )
        .bind(account_id)
        .bind(campaign_id)
        .bind(AWARD_SOURCE)
        .fetch_one(&state.db)
        .await
        else {
            return None;
        };
        if paid >= i64::from(cap) {
            let reason =
                format!("This contest's participation reward limit ({cap}) has been reached.");
            record_refusal(
                state,
                account_id,
                workspace_id,
                reward_id,
                campaign_id,
                contact_id,
                Some(entry_id),
                Some(email),
                &reward_name,
                &reason,
            )
            .await;
            return Some(json!({
                "status": "out_of_stock",
                "message": "This contest's reward is out of stock — the organiser has been told. Your entry still counts.",
            }));
        }
    }

    // 4. THE SAME OUTBOX every win uses: stock cap, approval threshold, one atomic claim, one sender.
    let issued = match delivery::issue(
        state,
        account_id,
        workspace_id,
        reward_id,
        Some(campaign_id),
        Some(contact_id),
        Some(entry_id),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                error = %e,
                campaign = %campaign_id,
                entry = %entry_id,
                "participation reward: issue failed"
            );
            return Some(json!({
                "status": "failed",
                "message": "Your entry is in. The participation reward could not be sent — the organiser has been told.",
            }));
        }
    };
    let status = issued
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let code = issued.get("code").and_then(Value::as_str);

    // Provenance on the row (the same jsonb stamp the manual award door writes): the tally tells an
    // automatic participation reward from a hand-given grand prize by it, and the once-per-
    // participant guard counts only its own rows. Best effort — the row already exists.
    if let Some(code) = code {
        stamp_provenance(&state.db, account_id, code).await;
    }

    let message = match status.as_str() {
        // `queued` is the outbox row after an immediate send attempt whose provider call did not
        // come back `sent` — the worker keeps retrying it, so the entrant is told it is on its way.
        "sent" | "queued" | "sending" => {
            "Your participation reward is on its way — check your email."
        }
        "awaiting_approval" => {
            "Your participation reward is waiting for the organiser to approve it."
        }
        "out_of_stock" => {
            "This contest's reward is out of stock — the organiser has been told. Your entry still counts."
        }
        "already_received" => issued
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("This email address already received this reward recently."),
        "failed" => {
            "Your participation reward could not be sent — the organiser has been told."
        }
        _ => "Your entry is in.",
    };
    Some(json!({ "status": status, "message": message }))
}

/// Record an out-of-stock / refused attempt for the participation reward, tagged with the
/// participation provenance so the tally shows it beside the entrant. Logged on failure — an
/// accounting row must never turn a stored entry into an error.
#[allow(clippy::too_many_arguments)]
async fn record_refusal(
    state: &AppState,
    account_id: Uuid,
    workspace_id: Uuid,
    reward_id: Uuid,
    campaign_id: Uuid,
    contact_id: Uuid,
    entry_id: Option<Uuid>,
    recipient_email: Option<&str>,
    reward_name: &str,
    reason: &str,
) {
    match delivery::record_out_of_stock(
        &state.db,
        account_id,
        workspace_id,
        reward_id,
        Some(campaign_id),
        Some(contact_id),
        entry_id,
        recipient_email,
        reward_name,
        reason,
    )
    .await
    {
        Ok(code) => stamp_provenance(&state.db, account_id, &code).await,
        Err(e) => tracing::warn!(
            error = %e,
            campaign = %campaign_id,
            "participation reward: could not record the out-of-stock attempt"
        ),
    }
}

async fn stamp_provenance(db: &PgPool, account_id: Uuid, code: &str) {
    let stamp = json!({ "awarded_by": "automatic", "award_source": AWARD_SOURCE });
    if let Err(e) = sqlx::query(
        "UPDATE reward_deliveries SET rendered = rendered || $3::jsonb \
          WHERE tenant_id = $1 AND code = $2",
    )
    .bind(account_id)
    .bind(code)
    .bind(&stamp)
    .execute(db)
    .await
    {
        tracing::warn!(error = %e, code = %code, "participation reward: could not stamp provenance");
    }
}

/// A stable advisory-lock key for one contest, kept in its own 64-bit namespace so it never
/// collides with the reward bank's per-email lock.
fn advisory_key(campaign_id: Uuid) -> i64 {
    let b = campaign_id.as_bytes();
    let mut hi = [0u8; 8];
    let mut lo = [0u8; 8];
    hi.copy_from_slice(&b[0..8]);
    lo.copy_from_slice(&b[8..16]);
    let k = (i64::from_be_bytes(hi) ^ i64::from_be_bytes(lo)) ^ 0x5041_5254_4943_0000;
    if k == 0 {
        1
    } else {
        k
    }
}
