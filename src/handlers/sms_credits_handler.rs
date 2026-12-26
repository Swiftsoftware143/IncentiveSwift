//! Texting screen + SMS credit wallet API (kanban t_3695b751, David 2026-12-25).
//!
//! Routes:
//!   GET  /api/v1/sms/credits             — the wallet: mode, this month used, balance, next grant
//!   PUT  /api/v1/sms/mode                — choose "IncentiveSwift credits" or "my own Telnyx key"
//!   PUT  /api/v1/sms/webhook-key         — save (or clear) the workspace's own Telnyx account
//!                                          public key, so its inbound replies verify (t_09bcb6fd)
//!   POST /api/v1/sms/webhook-key/fetch   — read that public key from Telnyx with the stored key
//!   POST /api/v1/admin/sms/credits/run-grants — apply this month's plan grant for every workspace
//!   POST /api/v1/admin/sms/credits/add    — operator adds credits to any account (admin grant)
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
        let grant = sms_wallet::plan_monthly_grant(&state.db, *id).await;
        let comp = sms_wallet::portfolio_comp_for(&state.db, *id).await;
        match (grant, comp) {
            (Ok(g), Ok(c)) if g <= 0 && c <= 0 => skipped += 1,
            (Ok(_), Ok(_)) => match sms_wallet::ensure_grants(&state.db, *id, now).await {
                Ok(added) => {
                    applied += 1;
                    credits_added += added;
                }
                Err(e) => failures.push(format!("{id}: {e}")),
            },
            (Err(e), _) | (_, Err(e)) => failures.push(format!("{id}: {e}")),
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
pub struct AdminGrantInput {
    /// The account to credit (a workspace UUID).
    pub account_id: String,
    /// Whole positive number of credits to add.
    pub amount: i64,
    /// Optional operator note — the "why" recorded on the ledger row.
    #[serde(default)]
    pub note: Option<String>,
}

/// POST /api/v1/admin/sms/credits/add — the operator adds credits to any account by hand.
///
/// Recorded in `credit_transactions` under [`sms_wallet::ADMIN_GRANT_ACTION`] — distinct from the
/// monthly grant and NOT subject to the 2x rollover cap (the operator decided the number, so
/// nothing is silently dropped). Audited: the row carries who (the operator's account id + email),
/// when (`created_at`), why (the note) and how much (`amount`). The `/api/v1/admin/*` surface guard
/// refuses non-admins 403; a zero/negative amount is refused with one plain sentence.
pub async fn admin_add_sms_credits(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<AdminGrantInput>,
) -> Result<Json<Value>, AppError> {
    // Defence in depth: the operator-surface middleware already refuses non-admins, but the write
    // must never rely on the guard alone (the sibling handler beside it checks the role too).
    if !crate::security::auth::is_platform_admin(&auth.role) {
        return Err(AppError::Forbidden("Admin role required".to_string()));
    }
    let account_id = Uuid::parse_str(body.account_id.trim())
        .map_err(|_| AppError::BadRequest("That account does not exist.".to_string()))?;
    if body.amount <= 0 {
        return Err(AppError::BadRequest(
            "Amount must be a whole number greater than zero.".to_string(),
        ));
    }
    if body.amount > 1_000_000 {
        return Err(AppError::BadRequest(
            "Amount must be 1,000,000 credits or fewer.".to_string(),
        ));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM accounts WHERE id = $1)")
        .bind(account_id)
        .fetch_one(&state.db)
        .await?;
    if !exists {
        return Err(AppError::BadRequest(
            "That account does not exist.".to_string(),
        ));
    }

    let admin_account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::Forbidden("Admin role required".to_string()))?;
    let note = body.note.unwrap_or_default();
    // Bound the note so an accidental paste cannot bloat the ledger row.
    let note: String = note.trim().chars().take(500).collect();
    let new_balance = sms_wallet::admin_grant_credits(
        &state.db,
        account_id,
        body.amount as i32,
        admin_account_id,
        &auth.email,
        &note,
    )
    .await
    .map_err(AppError::Internal)?;

    Ok(Json(json!({
        "success": true,
        "account_id": account_id.to_string(),
        "amount": body.amount,
        "balance_after": new_balance,
        "action": sms_wallet::ADMIN_GRANT_ACTION,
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

#[derive(Debug, Deserialize)]
pub struct ThresholdInput {
    /// `null` clears the override (back to the default); an integer sets the workspace's own level.
    pub threshold: Option<i64>,
}

/// PUT /api/v1/sms/credits/threshold — {"threshold": 15 | null}. The owner's own low-balance alert
/// level. `null` (or an absent key) clears it back to the default (20% of the monthly grant, or 10
/// credits when the plan grants none).
pub async fn set_sms_alert_threshold(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<ThresholdInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    if let Some(v) = body.threshold {
        if !(0..=1_000_000).contains(&v) {
            return Err(AppError::BadRequest(
                "Alert threshold must be between 0 and 1,000,000 credits.".to_string(),
            ));
        }
    }
    sqlx::query("UPDATE accounts SET sms_alert_threshold = $1, updated_at = now() WHERE id = $2")
        .bind(body.threshold.map(|v| v as i32))
        .bind(account_id)
        .execute(&state.db)
        .await?;
    Ok(Json(summary_json(&state, account_id).await?))
}

#[derive(Debug, Deserialize)]
pub struct WebhookKeyInput {
    /// The workspace's Telnyx account Ed25519 public key (base64, 32 bytes) — the key Telnyx
    /// signs that account's inbound deliveries with. `null`/blank clears it.
    pub public_key: Option<String>,
}

/// PUT /api/v1/sms/webhook-key — {"public_key": "<base64 32-byte Ed25519 public key> | null"}.
///
/// Stores the workspace's OWN Telnyx account public key in `provider_keys.metadata.public_key`
/// (kanban t_09bcb6fd), so inbound replies on its own number verify. Validated at save: base64
/// decoding to 32 bytes, or a 400 with a plain sentence. `null`/blank clears it. The value is a
/// public key — public by nature — and only that one metadata field is written, so `from_number`
/// is never touched.
pub async fn put_webhook_key(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<WebhookKeyInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    crate::sms_byok::save_public_key(&state.db, account_id, body.public_key.as_deref())
        .await
        .map_err(AppError::BadRequest)?;
    Ok(Json(summary_json(&state, account_id).await?))
}

/// POST /api/v1/sms/webhook-key/fetch — read the workspace's Telnyx account public key from Telnyx
/// (`GET /v2/public_key`) with the Telnyx API key the workspace already saved, validate it and
/// store it. One click instead of copying from Mission Control.
pub async fn fetch_webhook_key(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = caller_account(&auth)?;
    let key = crate::sms_byok::fetch_public_key_from_telnyx(&state, account_id)
        .await
        .map_err(AppError::BadRequest)?;
    crate::sms_byok::save_public_key(&state.db, account_id, Some(&key))
        .await
        .map_err(AppError::BadRequest)?;
    Ok(Json(summary_json(&state, account_id).await?))
}

/// GET /api/v1/admin/sms/credits — every workspace's SMS credit state (admin): its mode, balance,
/// the monthly grant, the effective alert threshold, and whether it is below it. The grant is read
/// from the entitlement model the Admin console writes (`tier_features.limit_value` for
/// `credits_monthly`), the same table `sms_wallet::plan_monthly_grant` reads — never `plans`.
pub async fn admin_list_sms_credits(
    State(state): State<AppState>,
    _auth: AuthenticatedUser,
) -> Json<Value> {
    use sqlx::Row;
    let comp_setting = sms_wallet::portfolio_comp_setting(&state.db)
        .await
        .unwrap_or_default();
    let rows = sqlx::query(
        "SELECT a.id, a.name, a.email,
                COALESCE(pt.name, (SELECT dt.name FROM plan_tiers dt
                                    WHERE dt.slug = 'free' AND dt.is_active
                                    ORDER BY dt.created_at LIMIT 1), 'Free') AS plan_name,
                a.sms_mode, a.credits_balance, a.sms_alert_threshold,
                EXISTS(SELECT 1 FROM portfolio_companies pc WHERE pc.account_id = a.id) AS is_portfolio,
                COALESCE((SELECT tf.limit_value
                            FROM tier_features tf JOIN features f ON f.id = tf.feature_id
                           WHERE tf.tier_id = a.plan_tier_id AND tf.enabled
                             AND f.key = 'credits_monthly'
                           LIMIT 1), 0) AS monthly_grant
           FROM accounts a
           LEFT JOIN plan_tiers pt ON pt.id = a.plan_tier_id
          ORDER BY a.credits_balance ASC, a.created_at DESC",
    )
    .fetch_all(&state.db)
    .await;

    match rows {
        Ok(rows) => {
            let accounts: Vec<Value> = rows
                .iter()
                .map(|row| {
                    let grant = row.get::<i32, _>("monthly_grant") as i64;
                    let balance = row.get::<i32, _>("credits_balance") as i64;
                    let mode = row.get::<String, _>("sms_mode");
                    let overridden = row.get::<Option<i32>, _>("sms_alert_threshold");
                    let threshold = overridden
                        .map(i64::from)
                        .unwrap_or_else(|| sms_wallet::default_alert_threshold(grant));
                    let below_threshold =
                        mode == "credits" && grant >= 0 && balance >= 1 && balance <= threshold;
                    let is_portfolio = row.get::<bool, _>("is_portfolio");
                    let portfolio_comp = if is_portfolio && comp_setting.enabled {
                        comp_setting.credits_per_month
                    } else {
                        0
                    };
                    json!({
                        "id": row.get::<Uuid, _>("id").to_string(),
                        "name": row.get::<Option<String>, _>("name").unwrap_or_default(),
                        "email": row.get::<String, _>("email"),
                        "plan_name": row.get::<String, _>("plan_name"),
                        "sms_mode": mode,
                        "credits_balance": row.get::<i32, _>("credits_balance"),
                        "monthly_grant": grant,
                        "is_portfolio": is_portfolio,
                        "portfolio_comp": portfolio_comp,
                        "alert_threshold": threshold,
                        "alert_threshold_override": overridden,
                        "below_threshold": below_threshold,
                    })
                })
                .collect();

            let below = accounts
                .iter()
                .filter(|c| c["below_threshold"] == json!(true))
                .count();
            Json(json!({
                "success": true,
                "total_accounts": accounts.len(),
                "accounts_below_threshold": below,
                "portfolio_comp_enabled": comp_setting.enabled,
                "portfolio_comp_credits": comp_setting.credits_per_month,
                "accounts": accounts,
            }))
        }
        Err(e) => Json(json!({"success": false, "error": e.to_string()})),
    }
}

// ── the portfolio comp setting (kanban t_90368bb5) ──────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct PortfolioCompInput {
    /// Whether the automatic monthly comp grant is switched on.
    pub enabled: bool,
    /// Whole credits each portfolio company gets per month, on top of its plan grant.
    pub credits_per_month: i64,
}

/// The setting plus the accounts it applies to: every portfolio company
/// (`portfolio_companies.account_id`), its balance, and whether this month's comp row exists.
async fn portfolio_comp_json(state: &AppState) -> Result<Json<Value>, AppError> {
    use sqlx::Row;
    let setting = sms_wallet::portfolio_comp_setting(&state.db)
        .await
        .map_err(AppError::Internal)?;
    let period = sms_wallet::period_of(Utc::now());
    let rows = sqlx::query(
        "SELECT a.id, a.name, a.email, a.credits_balance,
                COALESCE((SELECT SUM(ct.amount) FROM credit_transactions ct
                           WHERE ct.account_id = a.id AND ct.action = 'sms_credit_comp'
                             AND ct.reference_id = $1), 0)::bigint AS comp_this_period,
                COALESCE((SELECT max(ct.reference_id) FROM credit_transactions ct
                           WHERE ct.account_id = a.id AND ct.action = 'sms_credit_comp'), '') AS last_comp_period
           FROM portfolio_companies pc
           JOIN accounts a ON a.id = pc.account_id
          ORDER BY a.name",
    )
    .bind(&period)
    .fetch_all(&state.db)
    .await?;

    let accounts: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "id": row.get::<Uuid, _>("id").to_string(),
                "name": row.get::<Option<String>, _>("name").unwrap_or_default(),
                "email": row.get::<Option<String>, _>("email").unwrap_or_default(),
                "credits_balance": row.get::<i32, _>("credits_balance"),
                "comp_this_period": row.get::<i64, _>("comp_this_period"),
                "last_comp_period": row.get::<String, _>("last_comp_period"),
            })
        })
        .collect();

    Ok(Json(json!({
        "success": true,
        "enabled": setting.enabled,
        "credits_per_month": setting.credits_per_month,
        "period": period,
        "eligible_count": accounts.len(),
        "eligible_accounts": accounts,
    })))
}

/// GET /api/v1/admin/sms/credits/portfolio-comp — the portfolio comp setting and the accounts it
/// reaches. Operator-only (the `/api/v1/admin/*` surface guard + the role check here).
pub async fn get_portfolio_comp(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    if !crate::security::auth::is_platform_admin(&auth.role) {
        return Err(AppError::Forbidden("Admin role required".to_string()));
    }
    portfolio_comp_json(&state).await
}

/// PUT /api/v1/admin/sms/credits/portfolio-comp — {"enabled": bool, "credits_per_month": N}.
///
/// The setting lives in `admin_settings.sms_portfolio_comp` — DATA, never code — so an operator can
/// change the amount or switch the comp off on the Texting screen. The grant itself is lazy and
/// idempotent per month (`credit_transactions_sms_comp_uidx`), so a change applies from the next
/// wallet read and never re-credits a month that already has its comp row.
pub async fn set_portfolio_comp(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<PortfolioCompInput>,
) -> Result<Json<Value>, AppError> {
    if !crate::security::auth::is_platform_admin(&auth.role) {
        return Err(AppError::Forbidden("Admin role required".to_string()));
    }
    if !(0..=1_000_000).contains(&body.credits_per_month) {
        return Err(AppError::BadRequest(
            "Portfolio credit must be between 0 and 1,000,000 credits a month.".to_string(),
        ));
    }
    if body.enabled && body.credits_per_month <= 0 {
        return Err(AppError::BadRequest(
            "Enter how many credits the portfolio companies get each month (a whole number above zero), or switch the portfolio credit off.".to_string(),
        ));
    }
    let value = json!({
        "enabled": body.enabled,
        "credits_per_month": body.credits_per_month,
    });
    let admin_account_id = Uuid::parse_str(&auth.account_id).ok();
    sqlx::query(
        "INSERT INTO admin_settings (key, value, description, updated_at, updated_by)
         VALUES ($1, $2, $3, NOW(), $4)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = NOW(), updated_by = EXCLUDED.updated_by",
    )
    .bind(sms_wallet::PORTFOLIO_COMP_KEY)
    .bind(&value)
    .bind("Automatic monthly comp text-message credits for the portfolio companies (portfolio_companies.account_id), granted on top of each plan's monthly grant and counted in the rollover cap. {enabled, credits_per_month} — set by an operator on the Texting screen.")
    .bind(admin_account_id)
    .execute(&state.db)
    .await?;
    portfolio_comp_json(&state).await
}
