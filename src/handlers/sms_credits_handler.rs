//! Texting screen + SMS credit wallet API (kanban t_3695b751, David 2026-12-25).
//!
//! Routes:
//!   GET  /api/v1/sms/credits             — the wallet: mode, this month used, balance, next grant
//!   PUT  /api/v1/sms/mode                — choose "IncentiveSwift credits" or "my own Telnyx key"
//!   POST /api/v1/admin/sms/credits/run-grants — apply this month's plan grant for every workspace
//!
//! All the arithmetic lives in `crate::sms_wallet` (the one send path charges from there too), so
//! the screen can never show a balance the sender would not honour.

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::sms_wallet;
use crate::state::AppState;
use axum::{extract::State, Json};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

fn caller_account(auth: &AuthenticatedUser) -> Result<Uuid, AppError> {
    Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID format".to_string()))
}

async fn summary_json(state: &AppState, account_id: Uuid) -> Result<Value, AppError> {
    let summary = sms_wallet::wallet_summary(&state.db, account_id, Utc::now())
        .await
        .map_err(AppError::Internal)?;
    let mut v = serde_json::to_value(&summary).map_err(|e| AppError::Internal(e.to_string()))?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("success".to_string(), json!(true));
    }
    Ok(v)
}

/// GET /api/v1/sms/credits
pub async fn get_sms_credits(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    Ok(Json(summary_json(&state, account_id).await?))
}

#[derive(Debug, Deserialize)]
pub struct ModeInput {
    pub mode: String,
}

/// PUT /api/v1/sms/mode — {"mode": "credits" | "own_key"}.
///
/// "own_key" is only accepted once the workspace has actually stored its Telnyx key: switching to a
/// mode that cannot send would only make the next text fail with a setup sentence.
pub async fn set_sms_mode(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<ModeInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    let mode = body.mode.trim().to_ascii_lowercase();
    if mode != "credits" && mode != "own_key" {
        return Err(AppError::BadRequest(
            "Pick either IncentiveSwift credits or your own Telnyx account.".to_string(),
        ));
    }
    let has_key = sms_wallet::has_own_key(&state.db, account_id)
        .await
        .map_err(AppError::Internal)?;
    if mode == "own_key" && !has_key {
        return Err(AppError::BadRequest(
            sms_wallet::NO_KEY_SENTENCE.to_string(),
        ));
    }
    sqlx::query("UPDATE accounts SET sms_mode = $1, updated_at = now() WHERE id = $2")
        .bind(&mode)
        .bind(account_id)
        .execute(&state.db)
        .await?;
    Ok(Json(summary_json(&state, account_id).await?))
}

/// POST /api/v1/admin/sms/credits/run-grants — apply the monthly grant for every workspace.
///
/// A convenience for a monthly scheduler: the grant is lazy and catches up on its own (on the
/// Texting screen read and before any send), so a missed month is never lost. Idempotent.
pub async fn admin_run_sms_grants(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    if auth.role != "admin" && auth.role != "super_admin" {
        return Err(AppError::Forbidden(
            "Only an operator can run the monthly text-message grant.".to_string(),
        ));
    }
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM accounts ORDER BY created_at ASC")
        .fetch_all(&state.db)
        .await?;
    let now = Utc::now();
    let mut applied = 0i64;
    let mut credits_added = 0i64;
    let mut skipped = 0i64;
    let mut failures: Vec<String> = Vec::new();

    for id in &ids {
        match sms_wallet::plan_monthly_grant(&state.db, *id).await {
            Ok(g) if g <= 0 => skipped += 1,
            Ok(_) => match sms_wallet::ensure_monthly_grant(&state.db, *id, now).await {
                Ok(added) => {
                    applied += 1;
                    credits_added += added;
                }
                Err(e) => failures.push(format!("{id}: {e}")),
            },
            Err(e) => failures.push(format!("{id}: {e}")),
        }
    }

    Ok(Json(json!({
        "success": failures.is_empty(),
        "period": sms_wallet::period_of(now),
        "accounts": ids.len(),
        "accounts_with_a_grant": applied,
        "accounts_skipped_no_grant": skipped,
        "credits_added": credits_added,
        "failures": failures,
    })))
}

#[derive(Debug, Deserialize)]
pub struct CheckoutInput {
    pub pack_id: String,
}

/// GET /api/v1/sms/credits/packs — the credit packs offered on the Texting screen, plus whether a
/// payment provider is configured to actually take a payment.
pub async fn get_credit_packs(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    let packs = sms_wallet::credit_packs(&state.db)
        .await
        .map_err(AppError::Internal)?;
    let payment_ready = crate::billing::checkout::resolve_plan_provider(&state, account_id)
        .await
        .map(|r| r.is_some())
        .unwrap_or(false);
    Ok(Json(json!({
        "success": true,
        "packs": packs,
        "payment_ready": payment_ready,
    })))
}

/// POST /api/v1/sms/credits/packs/checkout — create a one-off Stripe checkout for a credit pack.
/// Returns `checkout_url` (the workspace is redirected to Stripe), or an `error` sentence — a 200
/// with no URL, matching the loyalty-plan till — when no provider is configured or Stripe refuses.
pub async fn checkout_credit_pack(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<CheckoutInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    let out =
        sms_wallet::create_credit_pack_checkout(&state, account_id, body.pack_id.trim()).await?;
    Ok(Json(out))
}
