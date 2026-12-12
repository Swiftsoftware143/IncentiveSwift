//! HTTP surface for the generic action -> reward engine (kanban t_570d3193).
//!
//! Admin (operator, campaign-scoped):
//!   GET    /api/v1/campaigns/:slug/actions
//!   POST   /api/v1/campaigns/:slug/actions
//!   PATCH  /api/v1/campaigns/:slug/actions/:action_id
//!   DELETE /api/v1/campaigns/:slug/actions/:action_id
//!   GET    /api/v1/campaigns/:slug/reward-tiers
//!   POST   /api/v1/campaigns/:slug/reward-tiers
//!   POST   /api/v1/campaigns/:slug/reward-tiers/:tier_id/coupons
//!   GET    /api/v1/campaigns/:slug/reward-claims
//!   GET    /api/v1/campaigns/:slug/abuse-events
//!   POST   /api/v1/campaigns/:slug/abuse-events/:event_id/resolve
//!   GET    /api/v1/campaigns/:slug/embed-snippet
//!
//! Public:
//!   POST   /api/v1/play/:slug/actions/:action_id/complete
//!
//! Every admin write resolves the campaign under the caller FIRST and binds `campaign_id` in the
//! SQL itself, so a tenant naming its own campaign cannot reach another tenant's rows (the same
//! rule the milestone routes learned the hard way).

use crate::actions::{self, CompleteInput};
use crate::error::AppError;
use crate::handlers::campaigns::campaign_for_caller;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

const DEFAULT_COUPON_BATCH: usize = 5000;

// ---------------------------------------------------------------------------
// actions
// ---------------------------------------------------------------------------

pub async fn list_actions(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let rows = sqlx::query(
        "SELECT a.id, a.action_type, a.label, a.description, a.points, a.cooldown_seconds,
                a.max_completions, a.config, a.is_active, a.created_at,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.status = 'awarded') AS completions,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.status = 'pending_review') AS pending_review
           FROM campaign_actions a
          WHERE a.campaign_id = $1
          ORDER BY a.created_at",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "action_type": r.get::<String, _>("action_type"),
                "label": r.get::<String, _>("label"),
                "description": r.get::<String, _>("description"),
                "points": r.get::<i32, _>("points"),
                "cooldown_seconds": r.get::<i32, _>("cooldown_seconds"),
                "max_completions": r.get::<i32, _>("max_completions"),
                "config": r.get::<Value, _>("config"),
                "is_active": r.get::<bool, _>("is_active"),
                "completions": r.get::<i64, _>("completions"),
                "pending_review": r.get::<i64, _>("pending_review"),
            })
        })
        .collect();
    Ok(Json(json!({
        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
        "actions": items,
        "action_types": actions::ACTION_TYPES,
        "count": items.len(),
    })))
}

#[derive(Deserialize)]
pub struct ActionBody {
    pub action_type: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub points: i32,
    #[serde(default)]
    pub cooldown_seconds: i32,
    #[serde(default = "one")]
    pub max_completions: i32,
    #[serde(default)]
    pub config: Value,
    #[serde(default = "yes")]
    pub is_active: bool,
}

fn one() -> i32 {
    1
}
fn yes() -> bool {
    true
}

pub async fn create_action(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<ActionBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    validate_action(&body)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO campaign_actions
             (campaign_id, action_type, label, description, points, cooldown_seconds,
              max_completions, config, is_active)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING id",
    )
    .bind(campaign.id)
    .bind(&body.action_type)
    .bind(body.label.trim())
    .bind(&body.description)
    .bind(body.points)
    .bind(body.cooldown_seconds)
    .bind(body.max_completions)
    .bind(if body.config.is_null() {
        json!({})
    } else {
        body.config.clone()
    })
    .bind(body.is_active)
    .fetch_one(&state.db)
    .await
    .map_err(duplicate_label)?;
    Ok(Json(json!({ "id": id, "created": true })))
}

pub async fn update_action(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((slug, action_id)): Path<(String, Uuid)>,
    Json(body): Json<ActionBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    validate_action(&body)?;
    let changed = sqlx::query(
        "UPDATE campaign_actions
            SET action_type = $3, label = $4, description = $5, points = $6,
                cooldown_seconds = $7, max_completions = $8, config = $9, is_active = $10,
                updated_at = now()
          WHERE id = $1 AND campaign_id = $2",
    )
    .bind(action_id)
    .bind(campaign.id)
    .bind(&body.action_type)
    .bind(body.label.trim())
    .bind(&body.description)
    .bind(body.points)
    .bind(body.cooldown_seconds)
    .bind(body.max_completions)
    .bind(if body.config.is_null() {
        json!({})
    } else {
        body.config.clone()
    })
    .bind(body.is_active)
    .execute(&state.db)
    .await
    .map_err(duplicate_label)?
    .rows_affected();
    if changed == 0 {
        return Err(AppError::NotFound(
            "Action not found on this campaign".to_string(),
        ));
    }
    Ok(Json(json!({ "id": action_id, "updated": true })))
}

pub async fn delete_action(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((slug, action_id)): Path<(String, Uuid)>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let changed = sqlx::query("DELETE FROM campaign_actions WHERE id = $1 AND campaign_id = $2")
        .bind(action_id)
        .bind(campaign.id)
        .execute(&state.db)
        .await?
        .rows_affected();
    if changed == 0 {
        return Err(AppError::NotFound(
            "Action not found on this campaign".to_string(),
        ));
    }
    Ok(Json(json!({ "deleted": true })))
}

fn validate_action(body: &ActionBody) -> Result<(), AppError> {
    if !actions::is_action_type(&body.action_type) {
        return Err(AppError::BadRequest(format!(
            "action_type must be one of: {}",
            actions::ACTION_TYPES.join(", ")
        )));
    }
    if body.label.trim().is_empty() {
        return Err(AppError::BadRequest("label is required".to_string()));
    }
    if body.points < 0 {
        return Err(AppError::BadRequest(
            "points cannot be negative".to_string(),
        ));
    }
    if body.cooldown_seconds < 0 {
        return Err(AppError::BadRequest(
            "cooldown_seconds cannot be negative".to_string(),
        ));
    }
    if body.max_completions < 1 {
        return Err(AppError::BadRequest(
            "max_completions must be at least 1".to_string(),
        ));
    }
    Ok(())
}

/// A label is unique per campaign. The unique index is the guard; this turns its 23505 into the
/// sentence an operator can act on.
fn duplicate_label(e: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db) = &e {
        if db.code().as_deref() == Some("23505") {
            return AppError::Duplicate(
                "This campaign already has an action with that name.".to_string(),
            );
        }
    }
    AppError::from(e)
}

// ---------------------------------------------------------------------------
// reward tiers + coupon pools
// ---------------------------------------------------------------------------

pub async fn list_tiers(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let rows = sqlx::query(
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
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "name": r.get::<String, _>("name"),
                "reward_label": r.get::<String, _>("reward_label"),
                "threshold_points": r.get::<i32, _>("threshold_points"),
                "delivery": r.get::<String, _>("delivery"),
                "fallback_code": r.get::<Option<String>, _>("fallback_code"),
                "is_active": r.get::<bool, _>("is_active"),
                "reward_id": r.get::<Option<Uuid>, _>("reward_id"),
                "reward_name": r.get::<Option<String>, _>("reward_name"),
                "pool_total": r.get::<i64, _>("pool_total"),
                "pool_free": r.get::<i64, _>("pool_free"),
                "claims": r.get::<i64, _>("claims"),
                "pending_manual": r.get::<i64, _>("pending_manual"),
            })
        })
        .collect();
    Ok(Json(json!({ "tiers": items, "count": items.len() })))
}

#[derive(Deserialize)]
pub struct TierBody {
    pub name: String,
    #[serde(default)]
    pub reward_label: String,
    pub threshold_points: i32,
    #[serde(default = "coupon_pool")]
    pub delivery: String,
    #[serde(default)]
    pub fallback_code: Option<String>,
    #[serde(default = "yes")]
    pub is_active: bool,
    /// A bank reward this tier pays (kanban t_bdb1eb18). Absent = old behaviour.
    #[serde(default)]
    pub reward_id: Option<String>,
}

fn coupon_pool() -> String {
    "coupon_pool".to_string()
}

pub async fn create_tier(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<TierBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    if body.name.trim().is_empty() {
        return Err(AppError::BadRequest("name is required".to_string()));
    }
    if body.threshold_points <= 0 {
        return Err(AppError::BadRequest(
            "threshold_points must be greater than zero".to_string(),
        ));
    }
    if !["coupon_pool", "manual", "static_code"].contains(&body.delivery.as_str()) {
        return Err(AppError::BadRequest(
            "delivery must be coupon_pool, manual or static_code".to_string(),
        ));
    }
    if body.delivery == "static_code"
        && body
            .fallback_code
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return Err(AppError::BadRequest(
            "a static_code tier needs the code in fallback_code".to_string(),
        ));
    }
    let reward_id = body
        .reward_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            Uuid::parse_str(s)
                .map_err(|_| AppError::BadRequest("reward_id must be a uuid or blank".to_string()))
        })
        .transpose()?;
    if let Some(rid) = reward_id {
        // The reward must be ACTIVE in the SAME workspace as this campaign — a reward never crosses.
        let ok: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM rewards r JOIN campaigns c ON c.id = $1 \
             WHERE r.id = $2 AND r.workspace_id = c.workspace_id AND r.is_active = true",
        )
        .bind(campaign.id)
        .bind(rid)
        .fetch_one(&state.db)
        .await?;
        if ok == 0 {
            return Err(AppError::BadRequest(
                "That reward is not active in this campaign's workspace.".to_string(),
            ));
        }
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO campaign_reward_tiers
             (campaign_id, name, reward_label, threshold_points, delivery, fallback_code, is_active, reward_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id",
    )
    .bind(campaign.id)
    .bind(body.name.trim())
    .bind(body.reward_label.trim())
    .bind(body.threshold_points)
    .bind(&body.delivery)
    .bind(
        body.fallback_code
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty()),
    )
    .bind(body.is_active)
    .bind(reward_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::Duplicate("This campaign already has a tier with that name.".to_string())
        }
        _ => AppError::from(e),
    })?;
    Ok(Json(json!({ "id": id, "created": true })))
}

#[derive(Deserialize)]
pub struct CouponBatch {
    /// Either a list of codes or the whole pasted block (one code per line).
    #[serde(default)]
    pub codes: Vec<String>,
    #[serde(default)]
    pub text: String,
}

pub async fn add_coupons(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((slug, tier_id)): Path<(String, Uuid)>,
    Json(body): Json<CouponBatch>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    // The tier must belong to this campaign — the campaign is part of the write, not just a gate.
    let exists: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM campaign_reward_tiers WHERE id = $1 AND campaign_id = $2",
    )
    .bind(tier_id)
    .bind(campaign.id)
    .fetch_optional(&state.db)
    .await?;
    if exists.is_none() {
        return Err(AppError::NotFound(
            "Reward tier not found on this campaign".to_string(),
        ));
    }

    let mut codes: Vec<String> = body
        .codes
        .iter()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect();
    if codes.is_empty() && !body.text.trim().is_empty() {
        codes = body
            .text
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
    }
    codes.sort();
    codes.dedup();
    if codes.is_empty() {
        return Err(AppError::BadRequest("Paste at least one code.".to_string()));
    }
    if codes.len() > DEFAULT_COUPON_BATCH {
        return Err(AppError::BadRequest(format!(
            "A batch is limited to {DEFAULT_COUPON_BATCH} codes; split it."
        )));
    }

    let mut inserted = 0usize;
    let mut tx = state.db.begin().await?;
    for code in &codes {
        let n = sqlx::query(
            "INSERT INTO reward_coupon_pool (tier_id, campaign_id, code) VALUES ($1, $2, $3)
             ON CONFLICT (tier_id, code) DO NOTHING",
        )
        .bind(tier_id)
        .bind(campaign.id)
        .bind(code)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        inserted += n as usize;
    }
    tx.commit().await?;
    Ok(Json(json!({
        "added": inserted,
        "duplicates_skipped": codes.len() - inserted,
        "batch": codes.len(),
    })))
}

pub async fn list_claims(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let rows = sqlx::query(
        "SELECT c.id, t.name AS tier, c.status, c.code, c.note, c.created_at,
                ct.email AS contact_email, ct.first_name, ct.last_name
           FROM reward_claims c
           JOIN campaign_reward_tiers t ON t.id = c.tier_id
           LEFT JOIN contacts ct ON ct.id = c.contact_id
          WHERE c.campaign_id = $1
          ORDER BY c.created_at DESC
          LIMIT 500",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "tier": r.get::<String, _>("tier"),
                "status": r.get::<String, _>("status"),
                "code": r.get::<Option<String>, _>("code"),
                "note": r.get::<String, _>("note"),
                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                "contact_email": r.get::<Option<String>, _>("contact_email"),
                "contact_name": format!(
                    "{} {}",
                    r.get::<Option<String>, _>("first_name").unwrap_or_default(),
                    r.get::<Option<String>, _>("last_name").unwrap_or_default()
                ).trim().to_string(),
            })
        })
        .collect();
    Ok(Json(json!({ "claims": items, "count": items.len() })))
}

// ---------------------------------------------------------------------------
// abuse evidence
// ---------------------------------------------------------------------------

pub async fn list_abuse_events(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let rows = sqlx::query(
        "SELECT e.id, e.kind, e.ip_hash, e.email_domain, e.detail, e.created_at, e.contact_id,
                ct.email AS contact_email
           FROM campaign_abuse_events e
           LEFT JOIN contacts ct ON ct.id = e.contact_id
          WHERE e.campaign_id = $1
          ORDER BY e.created_at DESC
          LIMIT 200",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<Uuid, _>("id"),
                "kind": r.get::<String, _>("kind"),
                // The hash is an identifier for counting, never a location: the raw address is
                // not stored (GDPR), so the console can only show a short prefix.
                "ip_hint": r.get::<Option<String>, _>("ip_hash").map(|h| h.chars().take(10).collect::<String>()),
                "email_domain": r.get::<Option<String>, _>("email_domain"),
                "detail": r.get::<Value, _>("detail"),
                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                "contact_id": r.get::<Option<Uuid>, _>("contact_id"),
                "contact_email": r.get::<Option<String>, _>("contact_email"),
            })
        })
        .collect();
    Ok(Json(json!({ "events": items, "count": items.len() })))
}

#[derive(Deserialize)]
pub struct ResolveAbuse {
    /// `approve` pays the points the completion was holding; `reject` closes it unpaid.
    pub decision: String,
}

pub async fn resolve_abuse_event(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((slug, event_id)): Path<(String, Uuid)>,
    Json(body): Json<ResolveAbuse>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    if body.decision != "approve" && body.decision != "reject" {
        return Err(AppError::BadRequest(
            "decision must be approve or reject".to_string(),
        ));
    }
    let row = sqlx::query(
        "SELECT e.contact_id, e.detail FROM campaign_abuse_events e
          WHERE e.id = $1 AND e.campaign_id = $2",
    )
    .bind(event_id)
    .bind(campaign.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Review item not found".to_string()))?;
    let detail: Value = row.get("detail");
    let completion_id: Option<Uuid> = detail
        .get("completion_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok());
    let Some(completion_id) = completion_id else {
        return Err(AppError::BadRequest(
            "This review item is not tied to a held completion.".to_string(),
        ));
    };
    let contact_id: Option<Uuid> = row.get("contact_id");

    let mut tx = state.db.begin().await?;
    // Lock the completion so two operators cannot both approve it.
    let completion = sqlx::query(
        "SELECT action_id, contact_id, points, status, idempotency_key
           FROM campaign_action_completions
          WHERE id = $1 AND campaign_id = $2
          FOR UPDATE",
    )
    .bind(completion_id)
    .bind(campaign.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Held completion not found".to_string()))?;
    let action_id: Uuid = completion.get("action_id");
    let holder: Uuid = completion
        .try_get("contact_id")
        .unwrap_or_else(|_| contact_id.unwrap_or_default());
    let points: i32 = completion.get("points");
    let key: String = completion.get("idempotency_key");

    if body.decision == "reject" {
        sqlx::query(
            "UPDATE campaign_action_completions SET status = 'rejected'
              WHERE id = $1 AND status = 'pending_review'",
        )
        .bind(completion_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(Json(json!({ "status": "rejected" })));
    }

    // Approve: flip the completion, then append the ledger row. The unique key already exists on
    // the completion, so the ledger key must be distinct from it — and still deterministic, so a
    // double approve cannot pay twice.
    let approved: Option<Uuid> = sqlx::query_scalar(
        "UPDATE campaign_action_completions SET status = 'awarded'
          WHERE id = $1 AND status = 'pending_review' RETURNING id",
    )
    .bind(completion_id)
    .fetch_optional(&mut *tx)
    .await?;
    if approved.is_none() {
        tx.rollback().await.ok();
        return Err(AppError::Duplicate(
            "This item was already decided.".to_string(),
        ));
    }
    let ledger_key = format!("approved:{key}");
    let appended: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO campaign_points_ledger
             (campaign_id, contact_id, action_id, delta, source, idempotency_key, detail)
         VALUES ($1, $2, $3, $4, 'manual', $5, 'approved after abuse review')
         ON CONFLICT (campaign_id, idempotency_key) DO NOTHING RETURNING id",
    )
    .bind(campaign.id)
    .bind(holder)
    .bind(action_id)
    .bind(points)
    .bind(&ledger_key)
    .fetch_optional(&mut *tx)
    .await?;
    if appended.is_none() {
        tx.rollback().await.ok();
        return Err(AppError::Duplicate(
            "These points were already paid.".to_string(),
        ));
    }
    let derived: i32 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(delta), 0)::int FROM campaign_points_ledger
          WHERE campaign_id = $1 AND contact_id = $2",
    )
    .bind(campaign.id)
    .bind(holder)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO campaign_points_balance
             (campaign_id, contact_id, points_balance, lifetime_points)
         VALUES ($1, $2, $3, GREATEST($4, 0))
         ON CONFLICT (campaign_id, contact_id) DO UPDATE SET
             points_balance = EXCLUDED.points_balance,
             lifetime_points = campaign_points_balance.lifetime_points + GREATEST($4, 0),
             updated_at = now()",
    )
    .bind(campaign.id)
    .bind(holder)
    .bind(derived)
    .bind(points)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({ "status": "approved", "points_awarded": points, "new_balance": derived }),
    ))
}

// ---------------------------------------------------------------------------
// public completion door
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct TasksQuery {
    /// The email the visitor typed. Omitted = an anonymous read: the tasks are shown, progress is
    /// not (there is nobody to show it for).
    #[serde(default)]
    pub email: Option<String>,
}

/// `GET /api/v1/play/:slug/tasks` — what a participant can earn on this campaign.
///
/// The play page must be able to LIST a campaign's generic actions: without this read the only
/// door was the completion POST, so the adopted action model existed on the server and nowhere a
/// participant could see it (kanban t_570d3193, front-door rule). It exposes nothing an operator
/// owns — the campaign's own labels/points, and the visitor's OWN progress for the email they
/// typed. `can_complete` is computed from the same counters the completion door enforces, so the
/// button is disabled for the reason the server would refuse with.
pub async fn public_tasks(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    axum::extract::Query(q): axum::extract::Query<TasksQuery>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::db::campaigns::get_campaign_by_slug(&state.db, &slug).await?;
    if campaign.status != "active" {
        return Err(AppError::BadRequest(
            "This campaign is not live, so its points tasks cannot be shown.".to_string(),
        ));
    }
    let email = q.email.as_deref().map(str::trim).filter(|e| !e.is_empty());
    let contact_id: Option<Uuid> = match email {
        Some(e) => {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT c.id FROM contacts c JOIN contact_tenants ct ON ct.contact_id = c.id
                  WHERE lower(c.email) = lower($1) AND ct.account_id = $2 LIMIT 1",
            )
            .bind(e)
            .bind(campaign.account_id)
            .fetch_optional(&state.db)
            .await?
        }
        None => None,
    };

    let rows = sqlx::query(
        "SELECT a.id, a.action_type, a.label, a.description, a.points, a.cooldown_seconds,
                a.max_completions, a.config,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.contact_id = $2 AND c.status = 'awarded')
                    AS my_awarded,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.contact_id = $2 AND c.status = 'pending_review')
                    AS my_pending,
                (SELECT MAX(c.created_at) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.contact_id = $2) AS my_last
           FROM campaign_actions a
          WHERE a.campaign_id = $1 AND a.is_active = true
          ORDER BY a.points DESC, a.created_at",
    )
    .bind(campaign.id)
    .bind(contact_id)
    .fetch_all(&state.db)
    .await?;

    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            let awarded: i64 = r.get("my_awarded");
            let pending: i64 = r.get("my_pending");
            let max: i32 = r.get("max_completions");
            let cooldown: i32 = r.get("cooldown_seconds");
            let last: Option<chrono::DateTime<chrono::Utc>> = r.get("my_last");
            let cooling = match (cooldown, last) {
                (0, _) | (_, None) => false,
                (secs, Some(t)) => {
                    (chrono::Utc::now() - t).num_seconds() < i64::from(secs)
                }
            };
            let exhausted = awarded >= i64::from(max);
            json!({
                "id": r.get::<Uuid, _>("id"),
                "action_type": r.get::<String, _>("action_type"),
                "label": r.get::<String, _>("label"),
                "description": r.get::<String, _>("description"),
                "points": r.get::<i32, _>("points"),
                "cooldown_seconds": cooldown,
                "max_completions": max,
                "config": r.get::<Value, _>("config"),
                "mine_awarded": awarded,
                "mine_pending": pending,
                "can_complete": !exhausted && !cooling,
                "blocked_reason": if exhausted { "done" } else if cooling { "cooldown" } else { "" },
            })
        })
        .collect();

    let balance: i32 = match contact_id {
        Some(cid) => sqlx::query_scalar(
            "SELECT COALESCE(SUM(delta), 0)::int FROM campaign_points_ledger
              WHERE campaign_id = $1 AND contact_id = $2",
        )
        .bind(campaign.id)
        .bind(cid)
        .fetch_one(&state.db)
        .await
        .unwrap_or(0),
        None => 0,
    };

    // The threshold rewards on offer, so the player sees what the points are FOR (never the codes
    // themselves — a code is only ever revealed by a claim).
    let tiers = sqlx::query(
        "SELECT name, reward_label, threshold_points
           FROM campaign_reward_tiers
          WHERE campaign_id = $1 AND is_active = true
          ORDER BY threshold_points ASC",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;
    let rewards: Vec<Value> = tiers
        .iter()
        .map(|r| {
            json!({
                "name": r.get::<String, _>("name"),
                "reward": r.get::<String, _>("reward_label"),
                "threshold_points": r.get::<i32, _>("threshold_points"),
            })
        })
        .collect();

    Ok(Json(json!({
        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
        "known_player": contact_id.is_some(),
        "balance": balance,
        "tasks": items,
        "rewards": rewards,
        "count": items.len(),
    })))
}

#[derive(Deserialize)]
pub struct CompleteBody {
    #[serde(default)]
    pub contact_id: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    /// Cloudflare Turnstile token, required by a campaign whose config asks for one.
    #[serde(default)]
    pub turnstile_token: Option<String>,
    /// Type-specific evidence: a purchase id, a quiz id, a redirect nonce.
    #[serde(default)]
    pub evidence: Value,
}

pub async fn public_complete(
    State(state): State<AppState>,
    Path((slug, action_id)): Path<(String, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<CompleteBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::db::campaigns::get_campaign_by_slug(&state.db, &slug).await?;
    if campaign.status != "active" {
        return Err(AppError::BadRequest(
            "This campaign is not live, so actions cannot be completed.".to_string(),
        ));
    }

    // Resolve the participant exactly like the earn door: a contact id wins, else the email the
    // play form carries, resolved WITHIN this campaign's account only.
    let contact_id: Uuid = match body
        .contact_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Uuid::parse_str(raw)
            .map_err(|_| AppError::BadRequest("Invalid contact ID".to_string()))?,
        None => {
            let email = body.email.as_deref().map(str::trim).unwrap_or("");
            if email.is_empty() {
                return Err(AppError::BadRequest(
                    "Enter the email you used for this campaign, then press the action again."
                        .to_string(),
                ));
            }
            sqlx::query_scalar::<_, Uuid>(
                "SELECT c.id FROM contacts c JOIN contact_tenants ct ON ct.contact_id = c.id
                  WHERE lower(c.email) = lower($1) AND ct.account_id = $2 LIMIT 1",
            )
            .bind(email)
            .bind(campaign.account_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| {
                AppError::NotFound(
                    "We do not have that email for this campaign yet — enter it in the form and play once."
                        .to_string(),
                )
            })?
        }
    };

    // 4. CAPTCHA on the public door, when this campaign asks for one.
    if crate::captcha::required_for(&campaign.config) {
        let ip = crate::anti_fraud::client_ip(&headers);
        crate::captcha::verify(
            &state.http_client,
            body.turnstile_token.as_deref(),
            Some(ip.as_str()),
        )
        .await?;
    }

    let ip = crate::anti_fraud::client_ip(&headers);
    let outcome = actions::complete(
        &state,
        CompleteInput {
            campaign_id: campaign.id,
            action_id,
            contact_id,
            idempotency_key: body.idempotency_key.as_deref(),
            raw_ip: Some(ip.as_str()),
            email: body.email.as_deref(),
            evidence: if body.evidence.is_null() {
                json!({})
            } else {
                body.evidence.clone()
            },
        },
    )
    .await?;

    Ok(Json(outcome.to_json()))
}

// ---------------------------------------------------------------------------
// signed embed snippet
// ---------------------------------------------------------------------------

pub async fn embed_snippet(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let workspace_id = campaign.workspace_id.ok_or_else(|| {
        AppError::BadRequest(
            "This campaign has no workspace, so it cannot be embedded.".to_string(),
        )
    })?;
    let address = crate::subdomains::address_for_workspace(&state.db, workspace_id).await?;
    let label = address
        .as_ref()
        .and_then(|a| a.subdomain.clone())
        .ok_or_else(|| {
            AppError::BadRequest(
                "Give this workspace an address first — an embed has to point at your own page."
                    .to_string(),
            )
        })?;
    let token = crate::embed::sign(&campaign.slug, 30 * 24 * 3600)?;
    let url = crate::embed::embed_url(&label, &campaign.slug, &token);
    let iframe = format!(
        "<iframe src=\"{url}\" title=\"{} campaign\" width=\"100%\" height=\"720\" \
         style=\"border:0;max-width:720px\" loading=\"lazy\" referrerpolicy=\"no-referrer-when-downgrade\"></iframe>",
        campaign.name.replace('"', "&quot;")
    );
    Ok(Json(json!({
        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
        "url": url,
        "token": token,
        "expires_in_seconds": 30 * 24 * 3600,
        "iframe": iframe,
        "note": "The token is signed and expires in 30 days; regenerate it before it lapses. The page runs on your own workspace address, never on the platform domain.",
    })))
}
