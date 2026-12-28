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
//!   POST   /api/v1/rewards/:id/award              give this reward to this person (one door)
//!   GET    /api/v1/rewards/deliveries             the ledger (approvals + sends)
//!   POST   /api/v1/rewards/deliveries/:id/approve approve (flips the SAME job to queued)
//!   POST   /api/v1/rewards/deliveries/:id/deny    decline
//!   POST   /api/v1/rewards/deliveries/:id/retry   re-queue a FAILED row (same row, once)
//!   GET    /api/v1/rewards/settings               approval threshold
//!   PUT    /api/v1/rewards/settings               set it
//!   GET    /api/v1/rewards/integrations           delivery destinations to pick from
//!   GET    /api/v1/rewards/tiers                  points tiers of this workspace's campaigns
//!   POST   /api/v1/rewards/tiers                  attach a reward to a tier (idempotent set)
//!
//! Every write is additive to the old model: a tier or wheel segment with no `reward_id` behaves
//! exactly as it did before this module existed.

pub mod award;
pub mod delivery;
pub mod limits;
pub mod marketing_boost;
pub mod terms;

use crate::access::claims::{claims_middleware, Claims};
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    middleware,
    routing::{get, patch, post, put},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{FromRow, Row};
use std::collections::HashMap;
use uuid::Uuid;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/", get(list_rewards).post(create_reward))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/deliveries", get(list_deliveries))
        .route("/deliveries/:id/approve", post(approve_delivery))
        .route("/deliveries/:id/deny", post(deny_delivery))
        .route("/deliveries/:id/retry", post(retry_delivery))
        .route("/integrations", get(list_integrations))
        .route("/tiers", get(list_tiers).post(attach_tier))
        .route("/terms", get(terms::list_terms))
        .route("/terms/:type", put(terms::put_terms))
        .route("/destinations", get(list_destinations))
        .route(
            "/:id/image",
            post(terms::upload_reward_image).delete(terms::delete_reward_image),
        )
        .route("/:id", patch(update_reward).delete(delete_reward))
        .route("/:id/test", post(test_delivery))
        .route("/:id/award", post(award::award_reward))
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
    let id: Uuid = r.get("id");
    let name: String = r.get("name");
    let has_image: bool = r.get("has_image");
    json!({
        "id": id,
        "account_id": r.get::<Uuid, _>("account_id"),
        "name": name,
        "kind": r.get::<String, _>("kind"),
        "value_cents": r.get::<i32, _>("value_cents"),
        "points_price": r.get::<Option<i32>, _>("points_price"),
        "delivery_kind": r.get::<String, _>("delivery_kind"),
        "delivery_integration_id": r.get::<Option<Uuid>, _>("delivery_integration_id"),
        "integration_name": r.get::<Option<String>, _>("integration_name"),
        "delivery_template_id": r.get::<Option<Uuid>, _>("delivery_template_id"),
        "delivery_subject": r.get::<Option<String>, _>("delivery_subject"),
        "delivery_body": r.get::<Option<String>, _>("delivery_body"),
        "fee_amount": r.get::<Option<String>, _>("fee_amount"),
        "destination_label": r.get::<Option<String>, _>("destination_label"),
        "claim_link_path": r.get::<Option<String>, _>("claim_link_path"),
        "inventory_cap": r.get::<Option<i32>, _>("inventory_cap"),
        "inventory_used": r.get::<i32, _>("inventory_used"),
        "auto_deliver": r.get::<bool, _>("auto_deliver"),
        "is_active": r.get::<bool, _>("is_active"),
        "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
        "reward_type": terms::reward_type_of(&name).unwrap_or(""),
        "has_image": has_image,
        "image_url": has_image.then(|| terms::image_url(id)),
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
        "SELECT r.id, r.account_id, r.name, r.kind, r.value_cents, r.points_price, r.delivery_kind, \
         r.delivery_integration_id, it.name AS integration_name, r.delivery_template_id, \
         r.delivery_subject, r.delivery_body, r.fee_amount, r.destination_label, r.claim_link_path, r.inventory_cap, r.inventory_used, \
         r.auto_deliver, r.is_active, r.created_at, \
         (ri.reward_id IS NOT NULL) AS has_image \
         FROM rewards r \
         LEFT JOIN integration_targets it ON it.id = r.delivery_integration_id \
         LEFT JOIN reward_images ri ON ri.reward_id = r.id \
         WHERE r.id = $1 AND r.account_id = $2",
    )
    .bind(id)
    .bind(tid)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Reward not found".into()))
}

/// One destination from the catalogue, rendered for a picker / reward edit. US destinations already
/// carry the state ("Las Vegas, NV"); international ones read "City, Country" so the city reads
/// without geography homework.
pub(crate) fn destination_json(r: &sqlx::postgres::PgRow) -> Value {
    let id: String = r.get("destination_id");
    let name: String = r.get("destination_name");
    let country: String = r.get("country_name");
    // The Engine reward-bank wording David already approved: "Las Vegas, NV — United States",
    // "Cancun — Mexico" — city first, country after an em dash (one label, always both).
    let label = format!("{name} — {country}");
    json!({
        "id": id,
        "city": name,
        "country": country,
        "label": label,
        "status": r.get::<String, _>("status"),
        "days": r.get::<Option<i32>, _>("days"),
        "nights": r.get::<Option<String>, _>("nights"),
        "nightly_fee": r.get::<Option<f64>, _>("nightly_fee"),
        "total_fee": r.get::<Option<f64>, _>("total_fee"),
    })
}

/// A reward's curated destination set (travel incentives). Empty for every other reward.
pub(crate) async fn reward_destinations(pool: &sqlx::PgPool, reward_id: Uuid) -> Vec<Value> {
    let rows = sqlx::query(
        "SELECT td.destination_id, td.destination_name, td.country_name, td.status, td.days, \
                td.nights, td.nightly_fee::float8 AS nightly_fee, td.total_fee::float8 AS total_fee \
         FROM reward_travel_destinations rtd \
         JOIN travel_destinations td ON td.destination_id = rtd.destination_id \
         WHERE rtd.reward_id = $1 ORDER BY td.country_name, td.destination_name",
    )
    .bind(reward_id)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    rows.iter().map(destination_json).collect()
}

/// Replace a reward's curated destination set with the given ids (validated against the
/// catalogue). An empty list clears the set. Only catalogue ids are stored — an invented id is
/// refused, never persisted.
async fn set_reward_destinations(
    state: &AppState,
    reward_id: Uuid,
    destination_ids: &[String],
) -> Result<(), AppError> {
    // A stay needs a destination (Engine parity, David 2026-12-28): a travel incentive that ends
    // up with no destination is refused here, not left to fail at send time.
    let (name, delivery_kind): (String, String) =
        sqlx::query_as("SELECT name, delivery_kind FROM rewards WHERE id = $1")
            .bind(reward_id)
            .fetch_one(&state.db)
            .await?;
    let is_travel = marketing_boost::classify(&name) == Some(marketing_boost::CardType::Travel)
        && delivery_kind == "marketing_boost";
    let ids: Vec<String> = destination_ids
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if is_travel && ids.is_empty() {
        return Err(AppError::BadRequest(
            "A travel incentive needs at least one destination — pick one from the list.".into(),
        ));
    }
    if !ids.is_empty() {
        let found: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM travel_destinations WHERE destination_id = ANY($1)",
        )
        .bind(&ids)
        .fetch_one(&state.db)
        .await?;
        if found != ids.len() as i64 {
            return Err(AppError::BadRequest(
                "One of those destinations is not in the catalogue — refresh the list and try again."
                    .into(),
            ));
        }
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM reward_travel_destinations WHERE reward_id = $1")
        .bind(reward_id)
        .execute(&mut *tx)
        .await?;
    for did in &ids {
        sqlx::query(
            "INSERT INTO reward_travel_destinations (reward_id, destination_id) \
             VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(reward_id)
        .bind(did)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// GET /api/v1/rewards/destinations — the Marketing Boost destination catalogue for the travel
/// picker. Portfolio accounts only (the same 403 sentence the create/edit/send doors use). The
/// catalogue is refreshed from the provider when it is empty or older than a day; a refresh that
/// fails (no key / provider down) still serves what is stored, with a note.
pub async fn list_destinations(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    ensure_marketing_boost_portfolio(&state, tid, "marketing_boost").await?;

    let row =
        sqlx::query("SELECT COUNT(*) AS n, max(updated_at) AS newest FROM travel_destinations")
            .fetch_one(&state.db)
            .await?;
    let count: i64 = row.get("n");
    let newest: Option<chrono::DateTime<chrono::Utc>> = row.get("newest");
    let stale = count == 0
        || newest.map_or(true, |n| {
            n < chrono::Utc::now() - chrono::Duration::hours(24)
        });
    let mut note: Option<String> = None;
    let mut refreshed = false;
    if stale {
        match marketing_boost::refresh_destinations(&state, tid).await {
            Ok(n) => {
                refreshed = true;
                note = Some(format!("refreshed {n} destinations from Marketing Boost"));
            }
            Err(e) => note = Some(format!("refresh skipped: {e}")),
        }
    }

    let rows = sqlx::query(
        "SELECT destination_id, destination_name, country_name, status, days, nights, \
                nightly_fee::float8 AS nightly_fee, total_fee::float8 AS total_fee \
         FROM travel_destinations ORDER BY country_name, destination_name",
    )
    .fetch_all(&state.db)
    .await?;

    let mut countries: serde_json::Map<String, Value> = serde_json::Map::new();
    let mut flat = Vec::with_capacity(rows.len());
    for row in &rows {
        let d = destination_json(row);
        let country = d
            .get("country")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        countries
            .entry(country)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(d.clone());
        flat.push(d);
    }
    Ok(Json(json!({
        "refreshed": refreshed,
        "note": note,
        "count": flat.len(),
        "destinations": flat,
        "countries": countries,
    })))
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
    seed_standard(&state, tid).await?;

    let threshold: i32 =
        sqlx::query_scalar("SELECT reward_approval_threshold_cents FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(&state.db)
            .await?;
    let travel_cooldown: i32 = sqlx::query_scalar(
        "SELECT travel_redemption_cooldown_months FROM workspaces WHERE id = $1",
    )
    .bind(workspace_id)
    .fetch_one(&state.db)
    .await?;

    let rows = sqlx::query(
        "SELECT r.id, r.account_id, r.name, r.kind, r.value_cents, r.points_price, r.delivery_kind, \
         r.delivery_integration_id, it.name AS integration_name, r.delivery_template_id, \
         r.delivery_subject, r.delivery_body, r.fee_amount, r.destination_label, r.claim_link_path, r.inventory_cap, r.inventory_used, \
         r.auto_deliver, r.is_active, r.created_at, \
         (ri.reward_id IS NOT NULL) AS has_image \
         FROM rewards r \
         LEFT JOIN integration_targets it ON it.id = r.delivery_integration_id \
         LEFT JOIN reward_images ri ON ri.reward_id = r.id \
         WHERE r.account_id = $1 ORDER BY r.is_active DESC, lower(r.name)",
    )
    .bind(tid)
    .fetch_all(&state.db)
    .await?;
    let mut rewards: Vec<Value> = rows.iter().map(reward_json).collect();

    // Every travel reward's own curated destination set, attached in one query so the editor and
    // the bank both read it. A card/voucher reward has none.
    let dest_rows = sqlx::query(
        "SELECT rtd.reward_id, td.destination_id, td.destination_name, td.country_name, \
                td.status, td.days, td.nights, td.nightly_fee::float8 AS nightly_fee, \
                td.total_fee::float8 AS total_fee \
         FROM reward_travel_destinations rtd \
         JOIN travel_destinations td ON td.destination_id = rtd.destination_id \
         JOIN rewards r ON r.id = rtd.reward_id \
         WHERE r.account_id = $1 ORDER BY td.country_name, td.destination_name",
    )
    .bind(tid)
    .fetch_all(&state.db)
    .await?;
    let mut dest_map: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for row in &dest_rows {
        let rid: Uuid = row.get("reward_id");
        dest_map.entry(rid).or_default().push(destination_json(row));
    }
    for r in rewards.iter_mut() {
        if let Some(id) = r
            .get("id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())
        {
            if let Some(dests) = dest_map.get(&id) {
                r["destinations"] = json!(dests);
            }
        }
    }

    let account_name: String =
        sqlx::query_scalar("SELECT COALESCE(name, email) FROM accounts WHERE id = $1")
            .bind(tid)
            .fetch_optional(&state.db)
            .await?
            .unwrap_or_else(|| "Your account".to_string());
    let hotel = rewards
        .iter()
        .filter(|r| {
            r.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.to_ascii_lowercase().starts_with("hotel savings card"))
                .unwrap_or(false)
        })
        .count();
    let dining = rewards
        .iter()
        .filter(|r| {
            r.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.to_ascii_lowercase().starts_with("dining voucher"))
                .unwrap_or(false)
        })
        .count();
    let travel = rewards
        .iter()
        .filter(|r| {
            r.get("name")
                .and_then(|n| n.as_str())
                .map(|n| terms::reward_type_of(n) == Some("vacation_incentive"))
                .unwrap_or(false)
        })
        .count();
    let account_line = format!(
        "{account_name} — {} rewards ({hotel} hotel, {dining} dining, {travel} travel)",
        rewards.len()
    );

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
        "account": { "id": tid, "name": account_name },
        "account_line": account_line,
        "reward_count": rewards.len(),
        "counts": { "hotel": hotel, "dining": dining, "travel": travel },
        "threshold_cents": threshold,
        "threshold_sentence": crate::rewards::threshold_sentence(threshold),
        "travel_redemption_cooldown_months": travel_cooldown,
        "travel_cooldown_sentence": crate::rewards::travel_cooldown_sentence(travel_cooldown),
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

/// The plain sentence the console shows beside the travel-incentive cooldown (one copy,
/// server-side). 0 means no limit.
pub fn travel_cooldown_sentence(months: i32) -> String {
    if months <= 0 {
        "Travel incentives have no per-customer limit — the same customer may receive another at any time.".to_string()
    } else {
        format!("Travel incentives: one per customer email every {months} months (0 = no limit).")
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

/// The three travel incentives every portfolio account's bank starts with (David 2026-12-28):
/// Las Vegas (domestic), Nashville (second domestic), and Cancún, Mexico (international). Each is
/// one destination id from the Marketing Boost catalogue (one destination per voucher). The fee
/// amount is LEFT EMPTY — the provider sets the taxes-and-fees per destination at activation and
/// David will give the figures later; the field stays editable and shown in the console.
pub const TRAVEL_REWARDS: [(&str, &str); 3] = [
    ("Travel Incentive — Las Vegas, NV", "41"),
    ("Travel Incentive — Nashville, TN", "5355"),
    ("Travel Incentive — Cancún, Mexico", "10"),
];

/// Give an ACCOUNT its eight standard rewards if it has not got them. Safe to call on every read.
/// The bank is account-scoped (David, 2026-12-12): only a portfolio account — one with the
/// Marketing Boost connection — gets the standard set, once, shared by every workspace inside it.
pub async fn seed_standard(state: &AppState, tid: Uuid) -> Result<(), AppError> {
    let is_portfolio: bool = sqlx::query_scalar("SELECT is_portfolio FROM accounts WHERE id = $1")
        .bind(tid)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or(false);
    if !is_portfolio {
        return Ok(());
    }
    for (name, cents) in STANDARD_REWARDS {
        // The exact fee/taxes amount is per-reward data (owner 2026-12-15, is70): a new account's
        // eight standard rewards start with the default their name carries in
        // `reward_fee_defaults` (platform data, is79) — no dollar figure lives in this file. An
        // existing row is never touched (ON CONFLICT DO NOTHING), so an owner edit sticks.
        sqlx::query(
            "INSERT INTO rewards (tenant_id, account_id, name, kind, value_cents, delivery_kind, \
                                  auto_deliver, fee_amount) \
             VALUES ($1, $1, $2, 'certificate', $3, 'marketing_boost', true, \
                     (SELECT fee_amount FROM reward_fee_defaults WHERE lower(reward_name) = lower($2))) \
             ON CONFLICT DO NOTHING",
        )
        .bind(tid)
        .bind(name)
        .bind(cents)
        .execute(&state.db)
        .await?;
    }
    // The three travel incentives: same account-scoped bank, seeded once per portfolio account.
    // Each carries ONE destination id (its own curated set) and an EMPTY fee_amount — no dollar
    // figure is invented here; the provider sets taxes-and-fees per destination and David will
    // give the figures later.
    for (name, destination_id) in TRAVEL_REWARDS {
        sqlx::query(
            "INSERT INTO rewards (tenant_id, account_id, name, kind, value_cents, delivery_kind, \
                                  auto_deliver, fee_amount) \
             VALUES ($1, $1, $2, 'certificate', 0, 'marketing_boost', true, NULL) \
             ON CONFLICT DO NOTHING",
        )
        .bind(tid)
        .bind(name)
        .execute(&state.db)
        .await?;
        // Attach the reward's own destination set (the trigger fills tenant_id from the parent
        // reward row, exactly like reward_images). A re-run only fills a missing link.
        let reward_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM rewards WHERE account_id = $1 AND lower(name) = lower($2)",
        )
        .bind(tid)
        .bind(name)
        .fetch_optional(&state.db)
        .await?;
        if let Some(reward_id) = reward_id {
            sqlx::query(
                "INSERT INTO reward_travel_destinations (reward_id, destination_id) \
                 VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(reward_id)
            .bind(destination_id)
            .execute(&state.db)
            .await?;
        }
    }
    seed_standard_artwork(state, tid).await?;
    Ok(())
}

/// Official card artwork for each standard reward, embedded so every account's seeded bank carries
/// the real Dining Advantage / Hotel Savings Card art instead of a placeholder icon (David
/// 2026-12-25). These are the same JPEG bytes the live reward_images rows hold.
mod standard_art {
    pub const DINING_25: &[u8] = include_bytes!("../../assets/reward-cards/dining-voucher-25.jpg");
    pub const DINING_50: &[u8] = include_bytes!("../../assets/reward-cards/dining-voucher-50.jpg");
    pub const DINING_100: &[u8] =
        include_bytes!("../../assets/reward-cards/dining-voucher-100.jpg");
    pub const DINING_200: &[u8] =
        include_bytes!("../../assets/reward-cards/dining-voucher-200.jpg");
    pub const HOTEL_100: &[u8] = include_bytes!("../../assets/reward-cards/hotel-savings-100.jpg");
    pub const HOTEL_200: &[u8] = include_bytes!("../../assets/reward-cards/hotel-savings-200.jpg");
    pub const HOTEL_300: &[u8] = include_bytes!("../../assets/reward-cards/hotel-savings-300.jpg");
    pub const HOTEL_500: &[u8] = include_bytes!("../../assets/reward-cards/hotel-savings-500.jpg");
}

/// The embedded card artwork for one standard reward name (an owner-renamed reward has none).
fn standard_image(name: &str) -> Option<&'static [u8]> {
    match name {
        "Hotel Savings Card — $100" => Some(standard_art::HOTEL_100),
        "Hotel Savings Card — $200" => Some(standard_art::HOTEL_200),
        "Hotel Savings Card — $300" => Some(standard_art::HOTEL_300),
        "Hotel Savings Card — $500" => Some(standard_art::HOTEL_500),
        "Dining Voucher — $25" => Some(standard_art::DINING_25),
        "Dining Voucher — $50" => Some(standard_art::DINING_50),
        "Dining Voucher — $100" => Some(standard_art::DINING_100),
        "Dining Voucher — $200" => Some(standard_art::DINING_200),
        _ => None,
    }
}

/// Attach the official card art to any standard reward of this account that has NO image yet —
/// the state a bank is in the moment `seed_standard` creates its eight rewards. An image an owner
/// uploaded or removed is never overwritten here: only a missing row is filled, and the lookup
/// returns at most that one reward.
async fn seed_standard_artwork(state: &AppState, tid: Uuid) -> Result<(), AppError> {
    for (name, _) in STANDARD_REWARDS {
        let Some(bytes) = standard_image(name) else {
            continue;
        };
        let missing: Option<Uuid> = sqlx::query_scalar(
            "SELECT r.id FROM rewards r \
             LEFT JOIN reward_images ri ON ri.reward_id = r.id \
             WHERE r.account_id = $1 AND lower(r.name) = lower($2) AND ri.reward_id IS NULL",
        )
        .bind(tid)
        .bind(name)
        .fetch_optional(&state.db)
        .await?;
        if let Some(reward_id) = missing {
            sqlx::query(
                "INSERT INTO reward_images (reward_id, content_type, bytes, updated_at) \
                 VALUES ($1, 'image/jpeg', $2, now()) \
                 ON CONFLICT (reward_id) DO NOTHING",
            )
            .bind(reward_id)
            .bind(bytes)
            .execute(&state.db)
            .await?;
        }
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
    /// The exact fee/taxes amount this reward charges, as the customer-facing text it should show
    /// at redemption (e.g. "Taxes and Fees"). NULL = no fee shown. The RULE lives in the
    /// terms; the EXACT number lives here, per reward (owner 2026-12-15).
    pub fee_amount: Option<String>,
    pub claim_link_path: Option<String>,
    pub inventory_cap: Option<i64>,
    /// Points a member spends to redeem this reward. `None` = not redeemable for points.
    /// The DOUBLE Option distinguishes "absent" (leave the stored value alone on PATCH) from
    /// "explicitly null" (clear the price, making the reward not redeemable for points).
    pub points_price: Option<Option<i64>>,
    pub auto_deliver: Option<bool>,
    pub is_active: Option<bool>,
    /// Travel incentives: the curated destination ids this reward offers (the customer picks one).
    /// `None` = leave the set alone (PATCH); `Some(list)` = replace it with exactly this list.
    #[serde(default)]
    pub destinations: Option<Vec<String>>,
    /// Travel incentives: an optional free-text label shown beside the destination (e.g. "Orlando
    /// resorts"). Empty clears it.
    #[serde(default)]
    pub destination_label: Option<String>,
}

fn blank_to_none(v: &Option<String>) -> Option<String> {
    v.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A points price is a positive integer, or NULL (not redeemable for points). A non-positive
/// number is refused with the sentence the owner reads.
fn checked_points_price(v: Option<i64>) -> Result<Option<i32>, AppError> {
    match v {
        None => Ok(None),
        Some(n) if n > 0 => Ok(Some(n as i32)),
        Some(_) => Err(AppError::BadRequest(
            "A points price must be at least 1 point — leave it blank to make the reward not redeemable for points."
                .into(),
        )),
    }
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
            "Reward delivery is only available on portfolio accounts.".to_string(),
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
    let points_price = checked_points_price(body.points_price.flatten())?;

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO rewards (tenant_id, account_id, name, kind, value_cents, delivery_kind, \
             delivery_integration_id, delivery_template_id, delivery_subject, delivery_body, \
             claim_link_path, inventory_cap, auto_deliver, points_price, fee_amount, destination_label) \
         VALUES ($1,$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) RETURNING id",
    )
    .bind(tid)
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
    .bind(points_price)
    .bind(blank_to_none(&body.fee_amount))
    .bind(blank_to_none(&body.destination_label))
    .fetch_one(&state.db)
    .await?;

    if let Some(dests) = body.destinations.as_deref() {
        set_reward_destinations(&state, id, dests).await?;
    }
    let row = reward_row(&state, tid, id).await?;
    let mut reward = reward_json(&row);
    reward["destinations"] = json!(reward_destinations(&state.db, id).await);
    Ok(Json(json!({ "reward": reward })))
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

    // Absent = leave alone; an explicit null clears the price (not redeemable for points);
    // a number sets it. Non-positive numbers are refused by the shared validator.
    let points_price: Option<i32> = match body.points_price {
        Some(inner) => checked_points_price(inner)?,
        None => current.get::<Option<i32>, _>("points_price"),
    };

    // Fee amount: absent leaves the stored value alone; an explicit value (even empty) wins, so the
    // editor can clear a fee to nothing.
    let fee_amount = match &body.fee_amount {
        Some(s) => blank_to_none(&Some(s.clone())),
        None => current.get::<Option<String>, _>("fee_amount"),
    };

    // Destination label (travel incentives, optional): absent leaves the stored value alone; an
    // explicit value (even empty) wins, so the editor can clear it.
    let destination_label = match &body.destination_label {
        Some(s) => blank_to_none(&Some(s.clone())),
        None => current.get::<Option<String>, _>("destination_label"),
    };

    sqlx::query(
        "UPDATE rewards SET name = $2, kind = $3, value_cents = $4, delivery_kind = $5, \
             delivery_integration_id = $6, delivery_template_id = $7, delivery_subject = $8, \
             delivery_body = $9, claim_link_path = $10, inventory_cap = $11, \
             auto_deliver = $12, is_active = $13, points_price = $14, fee_amount = $15, \
             destination_label = $16, updated_at = now() \
         WHERE id = $1 AND tenant_id = $17",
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
    .bind(points_price)
    .bind(fee_amount)
    .bind(destination_label)
    .bind(tid)
    .execute(&state.db)
    .await?;

    if let Some(dests) = body.destinations.as_deref() {
        set_reward_destinations(&state, id, dests).await?;
    }
    let row = reward_row(&state, tid, id).await?;
    let mut reward = reward_json(&row);
    reward["destinations"] = json!(reward_destinations(&state.db, id).await);
    Ok(Json(json!({ "reward": reward })))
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
    let (threshold, travel_cooldown): (i32, i32) = sqlx::query_as(
        "SELECT reward_approval_threshold_cents, travel_redemption_cooldown_months \
         FROM workspaces WHERE id = $1",
    )
    .bind(workspace_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "threshold_cents": threshold,
        "threshold_sentence": threshold_sentence(threshold),
        "travel_redemption_cooldown_months": travel_cooldown,
        "travel_cooldown_sentence": travel_cooldown_sentence(travel_cooldown),
    })))
}

#[derive(Deserialize)]
pub struct SettingsInput {
    #[serde(default)]
    pub threshold_cents: Option<i32>,
    /// Travel incentives: one per customer email every N months (0 = no limit). Optional so the
    /// two save buttons on the screen (threshold vs cooldown) each PUT only their own field.
    #[serde(default)]
    pub travel_redemption_cooldown_months: Option<i32>,
}

pub async fn put_settings(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(body): Json<SettingsInput>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    if let Some(threshold_cents) = body.threshold_cents {
        if threshold_cents < 0 {
            return Err(AppError::BadRequest(
                "A threshold cannot be negative — use 0 to send every reward instantly.".into(),
            ));
        }
        sqlx::query(
            "UPDATE workspaces SET reward_approval_threshold_cents = $2, updated_at = now() \
             WHERE id = $1",
        )
        .bind(workspace_id)
        .bind(threshold_cents)
        .execute(&state.db)
        .await?;
    }
    if let Some(months) = body.travel_redemption_cooldown_months {
        if months < 0 {
            return Err(AppError::BadRequest(
                "A travel-incentive cooldown cannot be negative — use 0 for no limit.".into(),
            ));
        }
        sqlx::query(
            "UPDATE workspaces SET travel_redemption_cooldown_months = $2, updated_at = now() \
             WHERE id = $1",
        )
        .bind(workspace_id)
        .bind(months)
        .execute(&state.db)
        .await?;
    }
    let (threshold, travel_cooldown): (i32, i32) = sqlx::query_as(
        "SELECT reward_approval_threshold_cents, travel_redemption_cooldown_months \
         FROM workspaces WHERE id = $1",
    )
    .bind(workspace_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "threshold_cents": threshold,
        "threshold_sentence": threshold_sentence(threshold),
        "travel_redemption_cooldown_months": travel_cooldown,
        "travel_cooldown_sentence": travel_cooldown_sentence(travel_cooldown),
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
        // …and the reward must belong to the SAME account as the campaign — the bank is
        // account-scoped, so every workspace inside the account draws from the same rewards.
        let ok: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM rewards r JOIN campaign_reward_tiers t ON t.id = $1 \
             JOIN campaigns c ON c.id = t.campaign_id \
             WHERE r.id = $2 AND r.account_id = c.account_id AND r.is_active = true",
        )
        .bind(body.tier_id)
        .bind(rid)
        .fetch_one(&state.db)
        .await?;
        if ok == 0 {
            return Err(AppError::BadRequest(
                "That reward is not active in this account's reward bank.".into(),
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
    /// Preview only — render the message and the payload, make no provider or mail call.
    #[serde(default)]
    pub dry_run: bool,
    /// Travel incentives only: the destination id the send is for (one per voucher).
    #[serde(default)]
    pub destination_id: Option<String>,
}

/// POST /api/v1/rewards/:id/test — the SAME arm that a win takes, run once for real
/// (`dry_run: true` renders the preview and sends nothing).
pub async fn test_delivery(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    body: Option<Json<TestInput>>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    reward_row(&state, tid, id).await?;
    let (to, dry_run, destination_id) = body
        .map(|Json(b)| {
            (
                b.to.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                b.dry_run,
                b.destination_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            )
        })
        .unwrap_or((None, false, None));
    let result = delivery::send_test(
        &state,
        tid,
        id,
        to.as_deref(),
        dry_run,
        destination_id.as_deref(),
    )
    .await?;
    Ok(Json(result))
}

/// POST /api/v1/rewards/deliveries/:id/retry — put a FAILED delivery back in the ONE queue
/// (kanban t_dac169c6). It is the SAME row with the SAME code, and the send takes the same atomic
/// `WHERE status = 'queued'` claim, so it can never deliver twice. Attempts reset so the row gets a
/// full retry cycle again; who retried it is recorded in `approved_by`.
pub async fn retry_delivery(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tid = tenant(&claims)?;
    let (workspace_id, _) = active_workspace(&state, &claims, tid).await?;
    let flipped: Option<Uuid> = sqlx::query_scalar(
        "UPDATE reward_deliveries SET status = 'queued', attempts = 0, last_error = NULL, \
             approved_by = $3, updated_at = now() \
         WHERE id = $1 AND workspace_id = $2 AND status = 'failed' RETURNING id",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(&claims.email)
    .fetch_optional(&state.db)
    .await?;
    let Some(id) = flipped else {
        return Err(AppError::Conflict(
            "Only a failed reward delivery can be retried — this one is already queued or sent."
                .into(),
        ));
    };
    // Send now instead of waiting for the next tick; the atomic claim means this cannot double-send.
    let outcome = delivery::claim_and_send(&state, id).await;
    let status: String = sqlx::query_scalar("SELECT status FROM reward_deliveries WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await?;
    match outcome {
        Ok(()) => Ok(Json(json!({ "retried": true, "status": status }))),
        Err(e) => Ok(Json(
            json!({ "retried": true, "status": status, "note": e.to_string() }),
        )),
    }
}

// ---------------------------------------------------------------------------
// Points redemption — a member buys a bank reward with loyalty points
// ---------------------------------------------------------------------------
//
// A member's points live in `loyalty_members.points_balance` (the check-in engine writes them).
// Redemption is ONE transaction: lock the reward (stock is serialised), check the balance, deduct
// the points once, increment `inventory_used` once, write one `reward_deliveries` outbox row (the
// SAME queue a campaign win uses), and write one `point_redemptions` claim row. The
// UNIQUE(tenant_id, claim_key) on that claim row is the idempotency backstop: a repeated claim
// answers the first claim, never a second deduction and never a second delivery.

/// A bank reward as the points-redeemable list shows it. `points_price` is non-null by the WHERE
/// clause of the ONE query that builds these.
#[derive(FromRow)]
pub struct PointsReward {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub value_cents: i32,
    pub points_price: i32,
    pub inventory_cap: Option<i32>,
    pub inventory_used: i32,
    pub is_active: bool,
    /// Whether the reward carries card artwork (`reward_images` row) — the member list shows the
    /// same real card image the console and the result page show.
    pub has_image: bool,
}

/// The ONE seam the member-facing list and the MCP tool both call: the account's default workspace
/// and the active rewards in it that carry a points price. No second implementation exists.
pub async fn points_redeemable(
    pool: &sqlx::PgPool,
    account_id: Uuid,
) -> Result<(Uuid, Vec<PointsReward>), AppError> {
    let workspace = crate::subdomains::default_workspace(pool, account_id)
        .await?
        .ok_or_else(|| {
            AppError::Conflict(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string())
        })?;
    let rewards = sqlx::query_as::<_, PointsReward>(
        "SELECT r.id, r.name, r.kind, r.value_cents, r.points_price, r.inventory_cap, \
                r.inventory_used, r.is_active, (ri.reward_id IS NOT NULL) AS has_image \
           FROM rewards r \
           LEFT JOIN reward_images ri ON ri.reward_id = r.id \
          WHERE r.account_id = $1 \
            AND r.is_active = true AND r.points_price IS NOT NULL \
          ORDER BY r.points_price ASC, lower(r.name)",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;
    Ok((workspace, rewards))
}

/// The account (tenant) that owns a loyalty programme — the explicit owner, else the account its
/// campaign belongs to. The same three-arm owner shape the rest of the app resolves with.
async fn program_account(pool: &sqlx::PgPool, program_id: Uuid) -> Result<Uuid, AppError> {
    let account: Option<Uuid> = sqlx::query_scalar(
        "SELECT COALESCE(lp.account_id, c.account_id) \
           FROM loyalty_programs lp \
           LEFT JOIN campaigns c ON c.id = lp.campaign_id \
          WHERE lp.id = $1",
    )
    .bind(program_id)
    .fetch_optional(pool)
    .await?
    .flatten();
    account.ok_or_else(|| AppError::NotFound("Loyalty programme not found.".into()))
}

#[derive(Deserialize)]
pub struct PointsRewardsQuery {
    pub referral_code: String,
}

/// GET /api/v1/loyalty/points/rewards?referral_code=<code> — the member portal's redeemable list.
/// Public, scoped by the member's own referral handle (the same handle online stats/visit resolve).
pub async fn member_points_rewards(
    State(state): State<AppState>,
    Query(q): Query<PointsRewardsQuery>,
) -> Result<Json<Value>, AppError> {
    let member: (Uuid, Uuid, i32) = sqlx::query_as(
        "SELECT id, program_id, COALESCE(points_balance, 0) \
           FROM loyalty_members WHERE referral_code = $1",
    )
    .bind(q.referral_code.trim())
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Member not found for that code.".into()))?;
    let (member_id, program_id, balance) = member;

    let account = program_account(&state.db, program_id).await?;
    let (workspace_id, rewards) = points_redeemable(&state.db, account).await?;

    let currency: String = sqlx::query_scalar(
        "SELECT COALESCE(lp.currency_name, 'Points') FROM loyalty_programs lp WHERE lp.id = $1",
    )
    .bind(program_id)
    .fetch_optional(&state.db)
    .await?
    .unwrap_or_else(|| "Points".to_string());

    let items: Vec<Value> = rewards
        .iter()
        .map(|r| {
            let sold_out = r
                .inventory_cap
                .map(|cap| r.inventory_used >= cap)
                .unwrap_or(false);
            let short = (r.points_price - balance).max(0);
            json!({
                "id": r.id,
                "name": r.name,
                "kind": r.kind,
                "value_cents": r.value_cents,
                "value_label": money(r.value_cents),
                "points_price": r.points_price,
                "inventory_cap": r.inventory_cap,
                "inventory_used": r.inventory_used,
                "sold_out": sold_out,
                "image_url": r.has_image.then(|| terms::image_url(r.id)),
                "points_short": short,
            })
        })
        .collect();

    Ok(Json(json!({
        "member_id": member_id,
        "balance": balance,
        "currency": currency,
        "workspace_id": workspace_id,
        "rewards": items,
    })))
}

#[derive(Deserialize)]
pub struct RedeemPointsBody {
    pub referral_code: String,
    pub reward_id: Uuid,
    pub claim_key: String,
}

/// POST /api/v1/loyalty/points/redeem — public, scoped by the member's referral code.
pub async fn redeem_points(
    State(state): State<AppState>,
    Json(body): Json<RedeemPointsBody>,
) -> Result<Json<Value>, AppError> {
    let claim_key = body.claim_key.trim().to_string();
    if claim_key.is_empty() {
        return Err(AppError::BadRequest(
            "A claim key is required to redeem.".into(),
        ));
    }
    if claim_key.len() > 128 {
        return Err(AppError::BadRequest("That claim key is too long.".into()));
    }

    // Resolve the member and the account that owns their programme.
    let member: (Uuid, Uuid, Uuid, i32) = sqlx::query_as(
        "SELECT id, program_id, contact_id, COALESCE(points_balance, 0) \
           FROM loyalty_members WHERE referral_code = $1",
    )
    .bind(body.referral_code.trim())
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Member not found for that code.".into()))?;
    let (member_id, program_id, contact_id, _balance) = member;

    let account = program_account(&state.db, program_id).await?;
    let workspace = crate::subdomains::default_workspace(&state.db, account)
        .await?
        .ok_or_else(|| {
            AppError::Conflict(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string())
        })?;

    let mut tx = state.db.begin().await?;

    // Lock the reward row first: redemptions on one reward are serialised, so the stock gate can
    // never oversell under concurrency.
    let reward = sqlx::query(
        "SELECT name, kind, value_cents, points_price, auto_deliver, inventory_cap, inventory_used \
           FROM rewards \
          WHERE id = $1 AND account_id = $2 AND is_active = true \
          FOR UPDATE",
    )
    .bind(body.reward_id)
    .bind(account)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(reward_row) = reward else {
        return Err(AppError::NotFound(
            "That reward is not available in your reward bank.".into(),
        ));
    };

    let price: i32 = match reward_row.get::<Option<i32>, _>("points_price") {
        Some(price) => price,
        None => {
            return Err(AppError::Conflict(
                "This reward cannot be redeemed with points.".into(),
            ));
        }
    };

    // Stock gate (cap vs used), BEFORE any deduction. Plain sentence, customer-readable.
    let cap: Option<i32> = reward_row.get("inventory_cap");
    let used: i32 = reward_row.get("inventory_used");
    if let Some(cap) = cap {
        if used >= cap {
            return Err(AppError::Conflict(
                "Sold out — this reward has no stock left.".into(),
            ));
        }
    }

    // Idempotency fast path: a repeated claim_key answers the first claim.
    if let Some(existing) = sqlx::query(
        "SELECT pr.id, pr.points_spent, pr.delivery_id, COALESCE(lm.points_balance, 0) AS balance \
           FROM point_redemptions pr \
           JOIN loyalty_members lm ON lm.id = pr.member_id \
          WHERE pr.tenant_id = $1 AND pr.claim_key = $2",
    )
    .bind(account)
    .bind(&claim_key)
    .fetch_optional(&mut *tx)
    .await?
    {
        let delivery_id: Option<Uuid> = existing.get("delivery_id");
        let replayed = json!({
            "status": "already_redeemed",
            "replayed": true,
            "redemption_id": existing.get::<Uuid, _>("id"),
            "reward_id": body.reward_id,
            "points_spent": existing.get::<i32, _>("points_spent"),
            "new_balance": existing.get::<i32, _>("balance"),
            "delivery_id": delivery_id,
            "message": "This reward was already redeemed for that claim.",
        });
        tx.commit().await?;
        return Ok(Json(replayed));
    }

    // Lock the member row and re-read the balance.
    let balance: i32 = sqlx::query_scalar(
        "SELECT COALESCE(points_balance, 0) FROM loyalty_members WHERE id = $1 FOR UPDATE",
    )
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await?;

    if balance < price {
        let short = price - balance;
        return Err(AppError::Conflict(format!(
            "You need {short} more points to redeem this reward."
        )));
    }

    // The idempotency anchor: write the claim row FIRST, so a concurrent duplicate key cannot have
    // deducted anything yet — the loser's whole transaction rolls back on the unique violation.
    let redemption_result = sqlx::query_scalar(
        "INSERT INTO point_redemptions (workspace_id, reward_id, member_id, points_spent, claim_key) \
         VALUES ($1,$2,$3,$4,$5) RETURNING id",
    )
    .bind(workspace)
    .bind(body.reward_id)
    .bind(member_id)
    .bind(price)
    .bind(&claim_key)
    .fetch_one(&mut *tx)
    .await;

    let redemption_id: Uuid = match redemption_result {
        Ok(id) => id,
        Err(sqlx::Error::Database(db)) if db.code().as_deref() == Some("23505") => {
            // Lost the race on the same claim_key: roll back (nothing was written) and answer the
            // winner's claim.
            tx.rollback().await?;
            let existing = sqlx::query(
                "SELECT pr.id, pr.points_spent, pr.delivery_id, COALESCE(lm.points_balance, 0) AS balance \
                   FROM point_redemptions pr \
                   JOIN loyalty_members lm ON lm.id = pr.member_id \
                  WHERE pr.tenant_id = $1 AND pr.claim_key = $2",
            )
            .bind(account)
            .bind(&claim_key)
            .fetch_one(&state.db)
            .await?;
            return Ok(Json(json!({
                "status": "already_redeemed",
                "replayed": true,
                "redemption_id": existing.get::<Uuid, _>("id"),
                "reward_id": body.reward_id,
                "points_spent": existing.get::<i32, _>("points_spent"),
                "new_balance": existing.get::<i32, _>("balance"),
                "delivery_id": existing.get::<Option<Uuid>, _>("delivery_id"),
                "message": "This reward was already redeemed for that claim.",
            })));
        }
        Err(e) => return Err(e.into()),
    };

    // One Hotel Savings Card per email address per 12 months (owner decision 2026-12-23) — the SAME
    // rule a campaign win carries (`rewards::limits`). Checked AFTER the idempotency replay above
    // (a repeated claim_key must still answer its first claim) and BEFORE any points move: a member
    // who already holds a card is refused and nothing is deducted.
    let guard_name: String = reward_row.get("name");
    if limits::is_hotel_card(&guard_name) {
        let member_email: Option<String> =
            sqlx::query_scalar("SELECT email FROM contacts WHERE id = $1")
                .bind(contact_id)
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
        if let Some(email) = member_email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
        {
            limits::lock_email(&mut tx, email).await?;
            if let Some(prior) = limits::prior_hotel_card(&state.db, email).await? {
                tx.rollback().await?;
                return Err(AppError::Conflict(limits::already_received_message(
                    &guard_name,
                    &prior,
                )));
            }
        }
    }

    // One deduction.
    let new_balance: i32 = sqlx::query_scalar(
        "UPDATE loyalty_members SET points_balance = points_balance - $1, last_activity_date = now() \
          WHERE id = $2 RETURNING COALESCE(points_balance, 0)",
    )
    .bind(price)
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await?;

    // One inventory increment (guarded again by the cap; the FOR UPDATE lock already serialises).
    sqlx::query(
        "UPDATE rewards SET inventory_used = inventory_used + 1, updated_at = now() \
          WHERE id = $1 AND (inventory_cap IS NULL OR inventory_used < inventory_cap)",
    )
    .bind(body.reward_id)
    .execute(&mut *tx)
    .await?;

    // The delivery job — the SAME outbox the campaign-win worker drains. `delivery_kind none` is
    // on-screen only, so nothing leaves the building for a none reward.
    let code = delivery::mint_code();
    let reward_name: String = reward_row.get("name");
    let value_cents: i32 = reward_row.get("value_cents");
    let auto_deliver: bool = reward_row.get("auto_deliver");
    let threshold: i32 =
        sqlx::query_scalar("SELECT reward_approval_threshold_cents FROM workspaces WHERE id = $1")
            .bind(workspace)
            .fetch_one(&mut *tx)
            .await?;
    let requires_approval = !auto_deliver || (threshold > 0 && value_cents > threshold);
    let status = if requires_approval {
        "awaiting_approval"
    } else {
        "queued"
    };
    let recipient_email: Option<String> =
        sqlx::query_scalar("SELECT email FROM contacts WHERE id = $1")
            .bind(contact_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();

    let delivery_id: Uuid = sqlx::query_scalar(
        "INSERT INTO reward_deliveries (tenant_id, workspace_id, reward_id, campaign_id, \
             contact_id, entry_id, value_cents, code, recipient_email, status, requires_approval) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) RETURNING id",
    )
    .bind(account)
    .bind(workspace)
    .bind(body.reward_id)
    .bind(None::<Uuid>)
    .bind(contact_id)
    .bind(None::<Uuid>)
    .bind(value_cents)
    .bind(&code)
    .bind(&recipient_email)
    .bind(status)
    .bind(requires_approval)
    .fetch_one(&mut *tx)
    .await?;

    // Point the claim row at its delivery (the anchor was written before the job existed).
    sqlx::query("UPDATE point_redemptions SET delivery_id = $2 WHERE id = $1")
        .bind(redemption_id)
        .bind(delivery_id)
        .execute(&mut *tx)
        .await?;

    // Reuse the EXISTING points ledger (the treasury float/burn row) — never a second ledger. The
    // tenant trigger derives tenant_id from the programme via `program_id`.
    sqlx::query(
        "INSERT INTO point_redemption_log (redeeming_business_id, business_name, member_id, \
             points_redeemed, transaction_id, program_id) \
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(account)
    .bind(reward_name.as_str())
    .bind(member_id)
    .bind(price)
    .bind(redemption_id)
    .bind(program_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Json(json!({
        "status": "redeemed",
        "redemption_id": redemption_id,
        "delivery_id": delivery_id,
        "reward_id": body.reward_id,
        "reward_name": reward_name,
        "points_spent": price,
        "new_balance": new_balance,
        "delivery_status": status,
        "code": code,
        "message": if status == "queued" {
            "Your reward is on its way."
        } else {
            "Your prize is being confirmed — the team has been asked to approve it."
        },
    })))
}
