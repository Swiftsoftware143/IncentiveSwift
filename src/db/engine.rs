//! Reads for the generic action -> reward engine, in ONE place for BOTH doors.
//!
//! The console handler (`handlers::actions_handler`) and the app's MCP door (`mcp.rs`) serve the
//! same facts to two different callers. Every statement here is called by both, so the two arms can
//! never drift — measured failure class: an MCP tool that carried its own SELECT scoped the caller
//! differently and answered `count: 0` while the console showed rows (kanban t_570d3193 follow-up,
//! t_4b1f7cf2).
//!
//! All four reads bind `campaign_id`, and the caller resolves that campaign under its own identity
//! first (console: `campaign_for_caller`; MCP: `WHERE account_id = $1`). Nothing here scopes by
//! itself, so there is exactly one place that decides who may ask.

use serde_json::{json, Value};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

/// The console's own cap on a claims/abuse read. The MCP tool narrows further per call.
pub const CLAIM_READ_CAP: i64 = 500;
/// The console's cap on abuse evidence rows.
pub const ABUSE_READ_CAP: i64 = 200;

// ─────────────────────────────────────────────────────────────────────────────
// actions (adopted gap 1)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, FromRow)]
pub struct CampaignAction {
    pub id: Uuid,
    pub action_type: String,
    pub label: String,
    pub description: String,
    pub points: i32,
    pub cooldown_seconds: i32,
    pub max_completions: i32,
    pub config: Value,
    pub is_active: bool,
    pub completions: i64,
    pub pending_review: i64,
}

impl CampaignAction {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "action_type": self.action_type,
            "label": self.label,
            "description": self.description,
            "points": self.points,
            "cooldown_seconds": self.cooldown_seconds,
            "max_completions": self.max_completions,
            "config": self.config,
            "is_active": self.is_active,
            "completions": self.completions,
            "pending_review": self.pending_review,
        })
    }
}

/// Every action on one campaign, with how many completions were paid and how many wait for a human.
pub async fn actions(pool: &PgPool, campaign_id: Uuid) -> sqlx::Result<Vec<CampaignAction>> {
    sqlx::query_as::<_, CampaignAction>(
        "SELECT a.id, a.action_type, a.label, a.description, a.points, a.cooldown_seconds,
                a.max_completions, a.config, a.is_active,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.status = 'awarded') AS completions,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.status = 'pending_review') AS pending_review
           FROM campaign_actions a
          WHERE a.campaign_id = $1
          ORDER BY a.created_at",
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await
}

// ─────────────────────────────────────────────────────────────────────────────
// reward tiers + atomic coupon pools (adopted gap 2)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, FromRow)]
pub struct RewardTier {
    pub id: Uuid,
    pub name: String,
    pub reward_label: String,
    pub threshold_points: i32,
    pub delivery: String,
    pub fallback_code: Option<String>,
    pub is_active: bool,
    pub reward_id: Option<Uuid>,
    pub reward_name: Option<String>,
    pub pool_total: i64,
    pub pool_free: i64,
    pub claims: i64,
    pub pending_manual: i64,
}

impl RewardTier {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "reward_label": self.reward_label,
            "threshold_points": self.threshold_points,
            "delivery": self.delivery,
            "fallback_code": self.fallback_code,
            "is_active": self.is_active,
            "reward_id": self.reward_id,
            "reward_name": self.reward_name,
            "pool_total": self.pool_total,
            "pool_free": self.pool_free,
            "claims": self.claims,
            "pending_manual": self.pending_manual,
        })
    }
}

/// Thresholds on one campaign: how many codes the pool holds, how many are still free, and how
/// many claims each tier has taken. `pool_free == 0` with `delivery == "coupon_pool"` is the tier
/// that holds new winners instead of showing an empty "delivered".
pub async fn tiers(pool: &PgPool, campaign_id: Uuid) -> sqlx::Result<Vec<RewardTier>> {
    sqlx::query_as::<_, RewardTier>(
        "SELECT t.id, t.name, t.reward_label, t.threshold_points, t.delivery, t.fallback_code,
                t.is_active, t.reward_id, r.name AS reward_name,
                (SELECT COUNT(*) FROM reward_coupon_pool p WHERE p.tier_id = t.id) AS pool_total,
                (SELECT COUNT(*) FROM reward_coupon_pool p WHERE p.tier_id = t.id AND p.claimed_by IS NULL) AS pool_free,
                (SELECT COUNT(*) FROM reward_claims c WHERE c.tier_id = t.id) AS claims,
                (SELECT COUNT(*) FROM reward_claims c WHERE c.tier_id = t.id AND c.status = 'pending_manual') AS pending_manual
           FROM campaign_reward_tiers t
           LEFT JOIN rewards r ON r.id = t.reward_id
          WHERE t.campaign_id = $1
          ORDER BY t.threshold_points ASC",
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await
}

// ─────────────────────────────────────────────────────────────────────────────
// claims — who won what, and which code left the pool
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, FromRow)]
pub struct RewardClaim {
    pub id: Uuid,
    pub tier: String,
    pub status: String,
    pub code: Option<String>,
    pub note: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub contact_email: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
}

impl RewardClaim {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "tier": self.tier,
            "status": self.status,
            "code": self.code,
            "note": self.note,
            "created_at": self.created_at,
            "contact_email": self.contact_email,
            "contact_name": format!(
                "{} {}",
                self.first_name.clone().unwrap_or_default(),
                self.last_name.clone().unwrap_or_default()
            ).trim().to_string(),
        })
    }
}

/// Who reached a threshold, newest first, with the code that left the pool.
pub async fn claims(
    pool: &PgPool,
    campaign_id: Uuid,
    limit: i64,
) -> sqlx::Result<Vec<RewardClaim>> {
    sqlx::query_as::<_, RewardClaim>(
        "SELECT c.id, t.name AS tier, c.status, c.code, c.note, c.created_at,
                ct.email AS contact_email, ct.first_name, ct.last_name
           FROM reward_claims c
           JOIN campaign_reward_tiers t ON t.id = c.tier_id
           LEFT JOIN contacts ct ON ct.id = c.contact_id
          WHERE c.campaign_id = $1
          ORDER BY c.created_at DESC
          LIMIT $2",
    )
    .bind(campaign_id)
    .bind(limit)
    .fetch_all(pool)
    .await
}

// ─────────────────────────────────────────────────────────────────────────────
// abuse evidence (adopted gap 3)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, FromRow)]
pub struct AbuseEvent {
    pub id: Uuid,
    pub kind: String,
    pub ip_hash: Option<String>,
    pub email_domain: Option<String>,
    pub detail: Value,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub contact_id: Option<Uuid>,
    pub contact_email: Option<String>,
}

impl AbuseEvent {
    /// The hash is an identifier for counting, never a location: the raw address is not stored
    /// (GDPR), so a reader can only ever see a short prefix of the hash.
    pub fn ip_hint(&self) -> Option<String> {
        self.ip_hash
            .as_ref()
            .map(|h| h.chars().take(10).collect::<String>())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "ip_hint": self.ip_hint(),
            "email_domain": self.email_domain,
            "detail": self.detail,
            "created_at": self.created_at,
            "contact_id": self.contact_id,
            "contact_email": self.contact_email,
        })
    }
}

/// What the abuse checks wrote down for one campaign: the rule that fired and the evidence.
pub async fn abuse_events(
    pool: &PgPool,
    campaign_id: Uuid,
    limit: i64,
) -> sqlx::Result<Vec<AbuseEvent>> {
    sqlx::query_as::<_, AbuseEvent>(
        "SELECT e.id, e.kind, e.ip_hash, e.email_domain, e.detail, e.created_at, e.contact_id,
                ct.email AS contact_email
           FROM campaign_abuse_events e
           LEFT JOIN contacts ct ON ct.id = e.contact_id
          WHERE e.campaign_id = $1
          ORDER BY e.created_at DESC
          LIMIT $2",
    )
    .bind(campaign_id)
    .bind(limit)
    .fetch_all(pool)
    .await
}
