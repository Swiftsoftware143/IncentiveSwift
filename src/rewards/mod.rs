//! The workspace REWARD BANK (kanban t_bdb1eb18) — define a reward ONCE, deliver it everywhere.
//!
//! David's model (2026-12-12): a reward is defined once in a workspace-level bank — name, value,
//! stock and HOW IT IS DELIVERED (integration destination + mapping + message) — and every campaign
//! refers to it by `reward_id`. Delivery is implemented and tested ONCE per reward, never per
//! campaign, so editing a campaign cannot break delivery.
//!
//! The ONE outbox job is `reward_deliveries`. Approval flips the SAME row from `awaiting_approval`
//! to `queued` (never a second job) and exactly one worker — [`delivery::spawn_worker`] — sends it.
//! A queued row may also be sent inline (same atomic claim) so a spin can show its claim link on
//! screen immediately; the claim is a single `UPDATE … WHERE status = 'queued'`, so a row can never
//! be sent twice.
//!
//! API (all inside the caller's own account, on the ACTIVE workspace):
//!   GET    /api/v1/rewards                        bank + settings + pickers
//!   POST   /api/v1/rewards                        create a reward
//!   PATCH  /api/v1/rewards/:id                    edit it
//!   DELETE /api/v1/rewards/:id                    delete, or deactivate when it has history
//!   POST   /api/v1/rewards/:id/test               "Test delivery" — same arm, real call
//!   GET    /api/v1/rewards/deliveries             the ledger (approvals + sends)
//!   POST   /api/v1/rewards/deliveries/:id/approve approve (flips the SAME job to queued)
//!   POST   /api/v1/rewards/deliveries/:id/deny    decline
//!   GET    /api/v1/rewards/settings               approval threshold
//!   PUT    /api/v1/rewards/settings               set it
//!   GET    /api/v1/rewards/integrations           delivery destinations to pick from
//!   GET    /api/v1/rewards/tiers                  points tiers of this workspace's campaigns
//!   POST   /api/v1/rewards/tiers                  attach a reward to a tier (idempotent set)
//!
//! Every write is additive to the old model: a tier or wheel segment with no `reward_id` behaves
//! exactly as it did before this module existed.

pub mod delivery;
pub mod marketing_boost;

use crate::access::claims::{claims_middleware, Claims};
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    middleware,
    routing::{get, patch, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/", get(list_rewards).post(create_reward))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/deliveries", get(list_deliveries))
        .route("/deliveries/:id/approve", post(approve_delivery))
        .route("/deliveries/:id/deny", post(deny_delivery))
        .route("/integrations", get(list_integrations))
        .route("/tiers", get(list_tiers).post(attach_tier))
        .route("/:id", patch(update_reward).delete(delete_reward))
        .route("/:id/test", post(test_delivery))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            claims_middleware,
        ))
}

fn tenant(claims: &Claims) -> Result<Uuid, AppError> {
    Uuid::parse_str(&claims.aid).map_err(|_| AppError::Unauthorized("Invalid session".into()))
}

/// The workspace this session is working in, always inside the caller's own account.
async fn active_workspace(
    state: &AppState,
    claims: &Claims,
    tid: Uuid,
) -> Result<(Uuid, String), AppError> {
    if let Some(raw) = claims.wsid.as_deref() {
        if let Ok(id) = Uuid::parse_str(raw) {
            let found: Option<String> =
                sqlx::query_scalar("SELECT name FROM workspaces WHERE id = $1 AND tenant_id = $2")
                    .bind(id)
                    .bind(tid)
                    .fetch_optional(&state.db)
                    .await?;
            if let Some(name) = found {
                return Ok((id, name));
            }
        }
    }
    let row = sqlx::query(
        "SELECT id, name FROM workspaces WHERE tenant_id = $1 ORDER BY is_default DESC, created_at LIMIT 1",
    )
    .bind(tid)
    .fetch_optional(&state.db)
    .await?;
    match row {
        Some(ws_row) => Ok((ws_row.get("id"), ws_row.get("name"))),
        None => Err(AppError::Conflict(
            crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string(),
        )),
    }
}

fn reward_json(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": r.get::<Uuid, _>("id"),
        "workspace_id": r.get::<Uuid, _>("workspace_id"),
        "name": r.get::<String, _>("name"),
        "kind": r.get::<String, _>("kind"),
        "value_cents": r.get::<i32, _>("value_cents"),
        "delivery_kind": r.get::<String, _>("delivery_kind"),
        "delivery_integration_id": r.get::<Option<Uuid>, _>("delivery_integration_id"),
        "integration_name": r.get::<Option<String>, _>("integration_name"),
        "delivery_template_id": r.get::<Option<Uuid>, _>("delivery_template_id"),
        "delivery_subject": r.get::<Option<String>, _>("delivery_subject"),
        "delivery_body": r.get::<Option<String>, _>("delivery_body"),
        "claim_link_path": r.get::<Option<String>, _>("claim_link_path"),
        "inventory_cap": r.get::<Option<i32>, _>("inventory_cap"),
        "inventory_used": r.get::<i32, _>("inventory_used"),
        "auto_deliver": r.get::<bool, _>("auto_deliver"),
        "is_active": r.get::<bool, _>("is_active"),
        "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
    })
}

// Gate 5d/5e: each statement below lists its columns in full. Keep the column list identical to
// `reward_json`'s reads; the row census reads the literal, not a projection constant.

async fn reward_row(
    state: &AppState,
    tid: Uuid,
    id: Uuid,
) -> Result<sqlx::postgres::PgRow, AppError> {
    sqlx::query(
        "SELECT r.id, r.workspace_id, r.name, r.kind, r.value_cents, r.delivery_kind, \
         r.delivery_integration_id, it.name AS integration_name, r.delivery_template_id, \
         r.delivery_subject, r.delivery_body, r.claim_link_path, r.inventory_cap, r.inventory_used, \
         r.auto_deliver, r.is_active, r.created_at \
         FROM rewards r \
         LEFT JOIN integration_targets it ON it.id = r.delivery_integration_id \
         WHERE r.id = $1 AND r.tenant_id = $2",
    )
    .bind(id)
    .bind(tid)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Reward not found".into()))
}

// ---------------------------------------------------------------------------
// Bank
// ---------------------------------------------------------------------------

/// GET /api/v1/rewards — the bank for the active workspace, plus everything its screen needs.
pub async fn list_rewards(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, workspace_name) = active_workspace(&state, &claims, tid).await?;
    seed_standard(&state, tid, workspace_id).await?;

    let threshold: i32 =
        sqlx::query_scalar("SELECT reward_approval_threshold_cents FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(&state.db)
            .await?;

    let rows = sqlx::query(
        "SELECT r.id, r.workspace_id, r.name, r.kind, r.value_cents, r.delivery_kind, \
         r.delivery_integration_id, it.name AS integration_name, r.delivery_template_id, \
         r.delivery_subject, r.delivery_body, r.claim_link_path, r.inventory_cap, r.inventory_used, \
         r.auto_deliver, r.is_active, r.created_at \
         FROM rewards r \
         LEFT JOIN integration_targets it ON it.id = r.delivery_integration_id \
         WHERE r.workspace_id = $1 ORDER BY r.is_active DESC, lower(r.name)",
    )
    .bind(workspace_id)
    .fetch_all(&state.db)
    .await?;
    let rewards: Vec<Value> = rows.iter().map(reward_json).collect();

    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM reward_deliveries \
         WHERE workspace_id = $1 AND status = 'awaiting_approval'",
    )
    .bind(workspace_id)
    .fetch_one(&state.db)
    .await?;

    // Campaigns of this workspace, for the "attach to a campaign" pickers.
    let campaigns = sqlx::query(
        "SELECT id, name, slug FROM campaigns WHERE workspace_id = $1 AND account_id = $2 \
         ORDER BY lower(name)",
    )
    .bind(workspace_id)
    .bind(tid)
    .fetch_all(&state.db)
    .await?;
    let campaigns: Vec<Value> = campaigns
        .iter()
        .map(|c| {
            json!({
                "id": c.get::<Uuid, _>("id"),
                "name": c.get::<String, _>("name"),
                "slug": c.get::<String, _>("slug"),
            })
        })
        .collect();

    Ok(Json(json!({
        "workspace": { "id": workspace_id, "name": workspace_name },
        "threshold_cents": threshold,
        "threshold_sentence": crate::rewards::threshold_sentence(threshold),
        "pending_approvals": pending,
        "rewards": rewards,
        "campaigns": campaigns,
    })))
}

/// The plain sentence the console shows beside the threshold (one copy, server-side).
pub fn threshold_sentence(threshold_cents: i32) -> String {
    if threshold_cents <= 0 {
        "Every reward is sent as soon as it is won — nothing waits for approval.".to_string()
    } else {
        format!(
            "Rewards over {} need your approval before they are sent.",
            money(threshold_cents)
        )
    }
}

pub fn money(cents: i32) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

/// Where the owner opens the bank/approvals (one place, used by the approval email).
pub fn console_url() -> String {
    "https://admin.incentiveswift.com/console#reward-bank".to_string()
}

/// The eight standard rewards every workspace starts with — four hotel cards, four
/// dining vouchers. Marketing Boost's two ladders are fixed, so these are the only
/// amounts that exist; each insert is guarded by the same name, which is what stops a
/// workspace ending up with two $200 cards.
pub const STANDARD_REWARDS: [(&str, i32); 8] = [
    ("Hotel Savings Card — $100", 10_000),
    ("Hotel Savings Card — $200", 20_000),
    ("Hotel Savings Card — $300", 30_000),
    ("Hotel Savings Card — $500", 50_000),
    ("Dining Voucher — $25", 2_500),
    ("Dining Voucher — $50", 5_000),
    ("Dining Voucher — $100", 10_000),
    ("Dining Voucher — $200", 20_000),
];

/// Give a workspace its eight if it has not got them. Safe to call on every read.
pub async fn seed_standard(
    state: &AppState,
    tid: Uuid,
    workspace_id: Uuid,
) -> Result<(), AppError> {
    // A portfolio account's eight standard hotel/dining rewards are delivered by Marketing Boost;
    // every other account keeps them on-screen only ('none'). The connection is per-account, so
    // the seed reads the account's own flag once and stamps the whole set.
    let is_portfolio: bool = sqlx::query_scalar("SELECT is_portfolio FROM accounts WHERE id = $1")
        .bind(tid)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or(false);
    let delivery_kind = if is_portfolio {
        "marketing_boost"
    } else {
        "none"
    };
    for (name, cents) in STANDARD_REWARDS {
        sqlx::query(
            "INSERT INTO rewards (tenant_id, workspace_id, name, kind, value_cents, delivery_kind, auto_deliver) \
             SELECT $1,$2,$3,'certificate',$4,$5,true \
             WHERE NOT EXISTS ( \
                 SELECT 1 FROM rewards WHERE workspace_id = $2 AND lower(name) = lower($3) \
             )",
        )
        .bind(tid)
        .bind(workspace_id)
        .bind(name)
        .bind(cents)
        .bind(delivery_kind)
        .execute(&state.db)
        .await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct RewardInput {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub value_cents: Option<i32>,
    pub delivery_kind: Option<String>,
    pub delivery_integration_id: Option<String>,
    pub delivery_template_id: Option<String>,
    pub delivery_subject: Option<String>,
    pub delivery_body: Option<String>,
    pub claim_link_path: Option<String>,
    pub inventory_cap: Option<i64>,
    pub auto_deliver: Option<bool>,
    pub is_active: Option<bool>,
}

fn blank_to_none(v: &Option<String>) -> Option<String> {
    v.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A `delivery_kind` that asks for Marketing Boost reward delivery, in any spelling the
/// bank has accepted over time. Normalised so `marketing-boost`, `marketing_boost` and
/// `marketingboost` all match.
pub fn is_marketing_boost_kind(kind: &str) -> bool {
    let norm: String = kind
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    norm == "marketingboost"
}

/// Refuse a marketing-boost `delivery_kind` for any account that is not portfolio. The
/// sentence is the one a customer reads; it is the SAME sentence at create, edit and send,
/// so the three doors can never disagree.
pub(crate) async fn ensure_marketing_boost_portfolio(
    state: &AppState,
    tid: Uuid,
    kind: &str,
) -> Result<(), AppError> {
    if !is_marketing_boost_kind(kind) {
        return Ok(());
    }
    let is_portfolio: bool = sqlx::query_scalar("SELECT is_portfolio FROM accounts WHERE id = $1")
        .bind(tid)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or(false);
    if !is_portfolio {
        return Err(AppError::Forbidden(
            "Marketing Boost is only available on portfolio accounts.".to_string(),
        ));
    }
    Ok(())
}

async fn validate_delivery(
    state: &AppState,
    tid: Uuid,
    kind: &str,
    integration: Option<Uuid>,
    template: Option<Uuid>,
) -> Result<(), AppError> {
    ensure_marketing_boost_portfolio(state, tid, kind).await?;
    if !["email", "claim_link", "webhook", "none", "marketing_boost"].contains(&kind) {
        return Err(AppError::BadRequest(
            "Delivery must be email, claim_link, webhook, none or marketing_boost.".into(),
        ));
    }
    if kind == "claim_link" || kind == "webhook" {
        let id = integration.ok_or_else(|| {
            AppError::BadRequest(
                "Pick the integration this reward is delivered through — the bank calls it once per win."
                    .into(),
            )
        })?;
        let owned: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM integration_targets WHERE id = $1 AND tenant_id = $2",
        )
        .bind(id)
        .bind(tid)
        .fetch_one(&state.db)
        .await?;
        if owned == 0 {
            return Err(AppError::BadRequest(
                "That integration is not in your workspace.".into(),
            ));
        }
    }
    if let Some(t) = template {
        let owned: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM email_templates WHERE id = $1 AND (aid = $2 OR aid IS NULL)",
        )
        .bind(t)
        .bind(tid)
        .fetch_one(&state.db)
        .await?;
        if owned == 0 {
            return Err(AppError::BadRequest(
                "That email template is not available to your workspace.".into(),
            ));
        }
    }
    Ok(())
}

/// POST /api/v1/rewards — define one reward in the bank.
pub async fn create_reward(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(body): Json<RewardInput>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _name) = active_workspace(&state, &claims, tid).await?;
    let name = blank_to_none(&body.name)
        .ok_or_else(|| AppError::BadRequest("Give the reward a name.".into()))?;
    let kind = body.kind.unwrap_or_else(|| "certificate".into());
    if !["certificate", "coupon", "points", "custom"].contains(&kind.as_str()) {
        return Err(AppError::BadRequest(
            "Kind must be certificate, coupon, points or custom.".into(),
        ));
    }
    let delivery_kind = body.delivery_kind.unwrap_or_else(|| "none".into());
    let integration = body
        .delivery_integration_id
        .as_deref()
        .and_then(|s| Uuid::parse_str(s.trim()).ok());
    let template = body
        .delivery_template_id
        .as_deref()
        .and_then(|s| Uuid::parse_str(s.trim()).ok());
    validate_delivery(&state, tid, &delivery_kind, integration, template).await?;

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO rewards (tenant_id, workspace_id, name, kind, value_cents, delivery_kind, \
             delivery_integration_id, delivery_template_id, delivery_subject, delivery_body, \
             claim_link_path, inventory_cap, auto_deliver) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING id",
    )
    .bind(tid)
    .bind(workspace_id)
    .bind(&name)
    .bind(&kind)
    .bind(body.value_cents.unwrap_or(0).max(0))
    .bind(&delivery_kind)
    .bind(integration)
    .bind(template)
    .bind(blank_to_none(&body.delivery_subject))
    .bind(blank_to_none(&body.delivery_body))
    .bind(blank_to_none(&body.claim_link_path))
    .bind(body.inventory_cap.map(|v| v as i32))
    .bind(body.auto_deliver.unwrap_or(true))
    .fetch_one(&state.db)
    .await?;

    let row = reward_row(&state, tid, id).await?;
    Ok(Json(json!({ "reward": reward_json(&row) })))
}

/// PATCH /api/v1/rewards/:id — edit a reward. Absent fields are left alone.
pub async fn update_reward(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    Json(body): Json<RewardInput>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let current = reward_row(&state, tid, id).await?;
    let kind = body
        .kind
        .clone()
        .unwrap_or_else(|| current.get::<String, _>("kind"));
    let delivery_kind = body
        .delivery_kind
        .clone()
        .unwrap_or_else(|| current.get::<String, _>("delivery_kind"));
    let integration = match body.delivery_integration_id.as_deref() {
        Some(s) if s.trim().is_empty() => None,
        Some(s) => Some(Uuid::parse_str(s.trim()).map_err(|_| {
            AppError::BadRequest("delivery_integration_id must be a uuid or blank".into())
        })?),
        None => current.get::<Option<Uuid>, _>("delivery_integration_id"),
    };
    let template = match body.delivery_template_id.as_deref() {
        Some(s) if s.trim().is_empty() => None,
        Some(s) => Some(Uuid::parse_str(s.trim()).map_err(|_| {
            AppError::BadRequest("delivery_template_id must be a uuid or blank".into())
        })?),
        None => current.get::<Option<Uuid>, _>("delivery_template_id"),
    };
    validate_delivery(&state, tid, &delivery_kind, integration, template).await?;

    sqlx::query(
        "UPDATE rewards SET name = $2, kind = $3, value_cents = $4, delivery_kind = $5, \
             delivery_integration_id = $6, delivery_template_id = $7, delivery_subject = $8, \
             delivery_body = $9, claim_link_path = $10, inventory_cap = $11, \
             auto_deliver = $12, is_active = $13, updated_at = now() \
         WHERE id = $1 AND tenant_id = $14",
    )
    .bind(id)
    .bind(blank_to_none(&body.name).unwrap_or_else(|| current.get::<String, _>("name")))
    .bind(&kind)
    .bind(
        body.value_cents
            .unwrap_or_else(|| current.get::<i32, _>("value_cents")),
    )
    .bind(&delivery_kind)
    .bind(integration)
    .bind(template)
    .bind(
        body.delivery_subject
            .clone()
            .map(|s| s.trim().to_string())
            .or_else(|| current.get::<Option<String>, _>("delivery_subject")),
    )
    .bind(
        body.delivery_body
            .clone()
            .map(|s| s.trim().to_string())
            .or_else(|| current.get::<Option<String>, _>("delivery_body")),
    )
    .bind(
        body.claim_link_path
            .clone()
            .map(|s| s.trim().to_string())
            .or_else(|| current.get::<Option<String>, _>("claim_link_path")),
    )
    .bind(
        body.inventory_cap
            .map(|v| v as i32)
            .or_else(|| current.get::<Option<i32>, _>("inventory_cap")),
    )
    .bind(
        body.auto_deliver
            .unwrap_or_else(|| current.get::<bool, _>("auto_deliver")),
    )
    .bind(
        body.is_active
            .unwrap_or_else(|| current.get::<bool, _>("is_active")),
    )
    .bind(tid)
    .execute(&state.db)
    .await?;

    let row = reward_row(&state, tid, id).await?;
    Ok(Json(json!({ "reward": reward_json(&row) })))
}

/// DELETE /api/v1/rewards/:id — delete it if it has no history; otherwise deactivate it.
pub async fn delete_reward(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    reward_row(&state, tid, id).await?;
    let used: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM reward_deliveries WHERE reward_id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
    if used > 0 {
        sqlx::query("UPDATE rewards SET is_active = false, updated_at = now() WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(tid)
            .execute(&state.db)
            .await?;
        return Ok(Json(json!({
            "deleted": false,
            "deactivated": true,
            "message": "This reward already has deliveries, so its history is kept. It is now inactive and cannot be used by a campaign."
        })));
    }
    sqlx::query("DELETE FROM rewards WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(tid)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Settings, destinations, tiers
// ---------------------------------------------------------------------------

pub async fn get_settings(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    let threshold: i32 =
        sqlx::query_scalar("SELECT reward_approval_threshold_cents FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({
        "threshold_cents": threshold,
        "threshold_sentence": threshold_sentence(threshold),
    })))
}

#[derive(Deserialize)]
pub struct SettingsInput {
    pub threshold_cents: i32,
}

pub async fn put_settings(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(body): Json<SettingsInput>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    if body.threshold_cents < 0 {
        return Err(AppError::BadRequest(
            "A threshold cannot be negative — use 0 to send every reward instantly.".into(),
        ));
    }
    sqlx::query(
        "UPDATE workspaces SET reward_approval_threshold_cents = $2, updated_at = now() \
         WHERE id = $1",
    )
    .bind(workspace_id)
    .bind(body.threshold_cents)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({
        "threshold_cents": body.threshold_cents,
        "threshold_sentence": threshold_sentence(body.threshold_cents),
    })))
}

pub async fn list_integrations(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let rows = sqlx::query(
        "SELECT id, name, provider, webhook_url FROM integration_targets \
         WHERE tenant_id = $1 AND is_active = true ORDER BY lower(name)",
    )
    .bind(tid)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "name": r.get::<String, _>("name"),
                "provider": r.get::<String, _>("provider"),
                "webhook_url": r.get::<Option<String>, _>("webhook_url"),
            })
        })
        .collect();
    Ok(Json(json!({ "integrations": items })))
}

/// GET /api/v1/rewards/tiers — the points tiers of this workspace's campaigns, with the reward
/// attached to each (if any). This is also the first SCREEN the tier API has ever had.
pub async fn list_tiers(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    let rows = sqlx::query(
        "SELECT t.id, t.name, t.reward_label, t.threshold_points, t.delivery, t.is_active, \
                c.id AS campaign_id, c.name AS campaign_name, c.slug, \
                t.reward_id, r.name AS reward_name \
           FROM campaign_reward_tiers t \
           JOIN campaigns c ON c.id = t.campaign_id \
           LEFT JOIN rewards r ON r.id = t.reward_id \
          WHERE c.workspace_id = $1 AND c.account_id = $2 \
          ORDER BY lower(c.name), t.threshold_points",
    )
    .bind(workspace_id)
    .bind(tid)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                "campaign_name": r.get::<String, _>("campaign_name"),
                "slug": r.get::<String, _>("slug"),
                "name": r.get::<String, _>("name"),
                "reward_label": r.get::<String, _>("reward_label"),
                "threshold_points": r.get::<i32, _>("threshold_points"),
                "delivery": r.get::<String, _>("delivery"),
                "is_active": r.get::<bool, _>("is_active"),
                "reward_id": r.get::<Option<Uuid>, _>("reward_id"),
                "reward_name": r.get::<Option<String>, _>("reward_name"),
            })
        })
        .collect();
    Ok(Json(json!({ "tiers": items })))
}

#[derive(Deserialize)]
pub struct AttachTierInput {
    pub tier_id: Uuid,
    /// Blank/null detaches the reward (the tier goes back to its coupon_pool/static_code arms).
    pub reward_id: Option<String>,
}

pub async fn attach_tier(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(body): Json<AttachTierInput>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let reward_id = match body.reward_id.as_deref().map(str::trim) {
        Some("") | None => None,
        Some(s) => Some(
            Uuid::parse_str(s)
                .map_err(|_| AppError::BadRequest("reward_id must be a uuid or blank".into()))?,
        ),
    };
    // The tier must belong to a campaign in the caller's account.
    let owned: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM campaign_reward_tiers t JOIN campaigns c ON c.id = t.campaign_id \
         WHERE t.id = $1 AND c.account_id = $2",
    )
    .bind(body.tier_id)
    .bind(tid)
    .fetch_one(&state.db)
    .await?;
    if owned == 0 {
        return Err(AppError::NotFound("Reward tier not found".into()));
    }
    if let Some(rid) = reward_id {
        // …and the reward must be in the SAME workspace as the campaign (a reward never crosses).
        let ok: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM rewards r JOIN campaign_reward_tiers t ON t.id = $1 \
             JOIN campaigns c ON c.id = t.campaign_id \
             WHERE r.id = $2 AND r.workspace_id = c.workspace_id AND r.is_active = true",
        )
        .bind(body.tier_id)
        .bind(rid)
        .fetch_one(&state.db)
        .await?;
        if ok == 0 {
            return Err(AppError::BadRequest(
                "That reward is not active in this workspace.".into(),
            ));
        }
    }
    sqlx::query(
        "UPDATE campaign_reward_tiers SET reward_id = $2, updated_at = now() WHERE id = $1",
    )
    .bind(body.tier_id)
    .bind(reward_id)
    .execute(&state.db)
    .await?;
    Ok(Json(
        json!({ "tier_id": body.tier_id, "reward_id": reward_id }),
    ))
}

// ---------------------------------------------------------------------------
// Deliveries: ledger, approval, test
// ---------------------------------------------------------------------------

pub async fn list_deliveries(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    let rows = sqlx::query(
        "SELECT d.id, d.reward_id, r.name AS reward_name, d.campaign_id, c.name AS campaign_name, \
                d.value_cents, d.code, d.recipient_email, d.status, d.requires_approval, \
                d.claim_url, d.attempts, d.last_error, d.sent_at, d.created_at, d.approved_by \
           FROM reward_deliveries d \
           JOIN rewards r ON r.id = d.reward_id \
           LEFT JOIN campaigns c ON c.id = d.campaign_id \
          WHERE d.workspace_id = $1 ORDER BY d.created_at DESC LIMIT 200",
    )
    .bind(workspace_id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|d| {
            json!({
                "id": d.get::<Uuid, _>("id"),
                "reward_id": d.get::<Uuid, _>("reward_id"),
                "reward_name": d.get::<String, _>("reward_name"),
                "campaign_id": d.get::<Option<Uuid>, _>("campaign_id"),
                "campaign_name": d.get::<Option<String>, _>("campaign_name"),
                "value_cents": d.get::<i32, _>("value_cents"),
                "value_label": money(d.get::<i32, _>("value_cents")),
                "code": d.get::<String, _>("code"),
                "recipient_email": d.get::<Option<String>, _>("recipient_email"),
                "status": d.get::<String, _>("status"),
                "requires_approval": d.get::<bool, _>("requires_approval"),
                "claim_url": d.get::<Option<String>, _>("claim_url"),
                "attempts": d.get::<i32, _>("attempts"),
                "last_error": d.get::<Option<String>, _>("last_error"),
                "sent_at": d.get::<Option<chrono::DateTime<chrono::Utc>>, _>("sent_at"),
                "approved_by": d.get::<Option<String>, _>("approved_by"),
                "created_at": d.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            })
        })
        .collect();
    let pending = items
        .iter()
        .filter(|d| d["status"] == "awaiting_approval")
        .count();
    Ok(Json(
        json!({ "deliveries": items, "pending_approvals": pending }),
    ))
}

pub async fn approve_delivery(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    // The SAME row is flipped — no second outbox job is ever created.
    let flipped: Option<Uuid> = sqlx::query_scalar(
        "UPDATE reward_deliveries SET status = 'queued', approved_at = now(), approved_by = $3, \
             updated_at = now() \
         WHERE id = $1 AND workspace_id = $2 AND status = 'awaiting_approval' RETURNING id",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(&claims.email)
    .fetch_optional(&state.db)
    .await?;
    let Some(id) = flipped else {
        return Err(AppError::Conflict(
            "That reward is not waiting for approval anymore.".into(),
        ));
    };
    // Send it now instead of waiting for the next tick; the atomic claim means this cannot double-send.
    let outcome = delivery::claim_and_send(&state, id).await;
    match outcome {
        Ok(()) => {
            let status: String =
                sqlx::query_scalar("SELECT status FROM reward_deliveries WHERE id = $1")
                    .bind(id)
                    .fetch_one(&state.db)
                    .await?;
            Ok(Json(json!({ "approved": true, "status": status })))
        }
        Err(e) => Ok(Json(
            json!({ "approved": true, "status": "queued", "note": e.to_string() }),
        )),
    }
}

pub async fn deny_delivery(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    let flipped: Option<Uuid> = sqlx::query_scalar(
        "UPDATE reward_deliveries SET status = 'denied', approved_by = $3, updated_at = now() \
         WHERE id = $1 AND workspace_id = $2 AND status = 'awaiting_approval' RETURNING id",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(&claims.email)
    .fetch_optional(&state.db)
    .await?;
    if flipped.is_none() {
        return Err(AppError::Conflict(
            "That reward is not waiting for approval anymore.".into(),
        ));
    }
    Ok(Json(json!({ "denied": true })))
}

#[derive(Deserialize, Default)]
pub struct TestInput {
    #[serde(default)]
    pub to: Option<String>,
}

/// POST /api/v1/rewards/:id/test — the SAME arm that a win takes, run once for real.
pub async fn test_delivery(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    body: Option<Json<TestInput>>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    reward_row(&state, tid, id).await?;
    let to = body
        .and_then(|Json(b)| b.to)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let result = delivery::send_test(&state, tid, id, to.as_deref()).await?;
    Ok(Json(result))
}
