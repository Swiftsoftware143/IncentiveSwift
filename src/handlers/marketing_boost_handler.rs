//! Marketing Boost configuration & send handler.
//!
//! This module manages the per-campaign Marketing Boost configuration stored in
//! `campaigns.config['marketing_boost']` and provides the API to:
//!   - Fetch destination list from Marketing Boost API
//!   - Send incentives (dining voucher, hotel savings card, vacation incentive)
//!     when a contact wins or redeems a prize
//!
//! Routes:
//!   GET  /api/v1/marketing-boost/destinations      (AUTHENTICATED; per-tenant credential — the
//!                                                  destination catalogue of the CALLER'S account,
//!                                                  resolved by `account_credentials` below)
//!   PUT  /api/v1/campaigns/:slug/marketing-boost   (in campaign_integrations.rs)
//!   GET  /api/v1/campaigns/:slug/marketing-boost   (in campaign_integrations.rs)
//!
//! NOTE (kanban t_0fc42946): a second, older sender lived in this module —
//! `send_marketing_boost_incentive(state, campaign_id, campaign_name, first/last name, email,
//! phone, countrycode)`. It had ZERO callers (`grep -rn` across `src/` returned only its own
//! definition) and was a strict SUBSET of
//! `campaign_integrations::fire_marketing_boost_with_override`, which is what the win/redeem
//! flows actually call (handlers/loyalty_v2.rs:274/887/1759, handlers/spin_handler.rs:517).
//! The live path also carries the per-prize `per_item_boost` override, `trigger_events`
//! filtering, stored `provider_keys` credential resolution and legacy webhook mode. The dead
//! duplicate was DELETED rather than wired: two senders for one incentive is how the config a
//! prize actually carries stops being the config that fires.

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

/// Sender id used when the tenant's own stored metadata names none.
const DEFAULT_SENDER: &str = "3822-4706";

/// GET /api/v1/marketing-boost/destinations
/// Fetch the destination list from the Marketing Boost API for the CALLING ACCOUNT.
///
/// The credential is the caller's own. This route used to read a server-wide `MB_API_KEY`
/// environment variable and fall back to "the first campaign in the whole table that carries a
/// marketing_boost config" (`LIMIT 1`, no tenant predicate) — gate rule 5c (class 8), kanban
/// t_017517a9. MEASURED at HEAD: it answered **200 to an anonymous caller** (the handler took no
/// `AuthenticatedUser`) while spending the fleet's vendor key. It is authenticated now and the key
/// comes from the caller's own Integration Center row / own campaign config; there is no
/// server-wide fallback. `fetch_destinations` still caches the vendor response for 1 hour.
pub async fn get_destinations(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    tracing::info!("get_destinations called");

    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    let (api_key, sender) = account_credentials(&state, account_id).await?;

    let client = &state.http_client;
    let destinations =
        crate::delivery::direct_api::marketing_boost::fetch_destinations(client, &api_key, &sender)
            .await?;

    Ok(Json(json!({
        "sender": sender,
        "destinations": destinations,
    })))
}

/// Resolve ONE account's Marketing Boost credential from that account's own two stores, in order:
///   1. its Integration Center row — `provider_keys(provider='marketing_boost')`, ciphertext at
///      rest, decrypted here (the same store the live win/redeem send path resolves);
///   2. a `marketing_boost` config on one of the account's OWN campaigns
///      (`campaigns.config['marketing_boost']`, written by PUT /api/v1/campaigns/:slug/marketing-boost).
/// An account with neither is told to configure one instead of silently borrowing another tenant's
/// key or a fleet-owned env var.
async fn account_credentials(
    state: &AppState,
    account_id: Uuid,
) -> Result<(String, String), AppError> {
    let stored = sqlx::query_as::<_, (String, Option<Value>)>(
        "SELECT api_key, metadata FROM provider_keys WHERE account_id = $1 AND provider = 'marketing_boost' AND is_active = true LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| AppError::Internal(format!("DB error: {}", e)))?;

    if let Some((ciphertext, metadata)) = stored {
        // provider_keys.api_key is CIPHERTEXT at rest (src/security/provider_key_crypto.rs), so the
        // value handed to the vendor is the DECRYPTED one; a row that cannot be decrypted is a hard
        // error rather than an empty key sent upstream.
        let plain = crate::security::provider_key_crypto::decrypt_from_storage(
            &state.db,
            ciphertext.trim(),
        )
        .await?;
        if !plain.trim().is_empty() {
            let sender = metadata
                .as_ref()
                .and_then(|m| m.get("sender"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(DEFAULT_SENDER)
                .to_string();
            return Ok((plain, sender));
        }
    }

    let row = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(config, '{}'::jsonb) FROM campaigns WHERE account_id = $1 AND config ? 'marketing_boost' LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| AppError::Internal(format!("DB error: {}", e)))?;

    let boost = row.as_ref().and_then(|c| c.get("marketing_boost"));
    let api_key = boost
        .and_then(|b| b.get("api_key"))
        .and_then(|v| v.as_str())
        .filter(|k| !k.trim().is_empty());
    if let Some(api_key) = api_key {
        let sender = boost
            .and_then(|b| b.get("sender"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_SENDER)
            .to_string();
        return Ok((api_key.to_string(), sender));
    }

    Err(AppError::BadRequest(
        "Reward delivery is not configured for this account. Add your Dining Advantage / \
         RedeemVacations API key in Settings -> Integration Center -> Reward delivery, or on a \
         campaign's Reward delivery panel. It is a per-tenant credential: there is no server-wide fallback."
            .to_string(),
    ))
}

// ---------------------------------------------------------------------------
// Reward-bank connection config (Integration Center -> Marketing Boost)
// ---------------------------------------------------------------------------
//
// The console screen reads/writes ONE account-scoped row (marketing_boost_config) plus the
// encrypted key in provider_keys. The key is never echoed: the read returns only whether a key
// is set and a last-4 hint, so pasting a new key is the only way to change it.

#[derive(Deserialize)]
pub struct MarketingBoostConfigInput {
    /// The account's Marketing Boost business number (digits only).
    pub business_number: Option<String>,
    /// Rotate the key. Empty or mask-like ("…") means "leave the stored key alone".
    pub api_key: Option<String>,
}

fn parse_account(user: &AuthenticatedUser) -> Result<Uuid, AppError> {
    Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))
}

/// Read the account's connection WITHOUT the key: portfolio flag, the company name (the label the
/// screen puts on the business number), the sender, the business number, and whether a key is set.
async fn read_config(state: &AppState, account_id: Uuid) -> Result<Value, AppError> {
    let acct = sqlx::query("SELECT name, is_portfolio FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_optional(&state.db)
        .await?;
    let (business_label, is_portfolio) = match acct {
        Some(r) => (
            r.get::<Option<String>, _>("name").unwrap_or_default(),
            r.get::<bool, _>("is_portfolio"),
        ),
        None => (String::new(), false),
    };

    let cfg = crate::rewards::marketing_boost::resolve_config(state, account_id).await?;
    let key_hint = if cfg.key_set {
        let k = cfg.api_key.trim();
        let tail = if k.len() > 4 { &k[k.len() - 4..] } else { k };
        Some(format!("…{tail}"))
    } else {
        None
    };

    Ok(json!({
        "is_portfolio": is_portfolio,
        "business_label": business_label,
        "sender": cfg.sender,
        "business_number": cfg.business_number,
        "key_set": cfg.key_set,
        "key_hint": key_hint,
    }))
}

/// GET /api/v1/marketing-boost/config — the connection state (never the key).
pub async fn get_config(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = parse_account(&user)?;
    Ok(Json(read_config(&state, account_id).await?))
}

/// PUT /api/v1/marketing-boost/config — set the business number and/or rotate the key.
pub async fn set_config(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<MarketingBoostConfigInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = parse_account(&user)?;
    // Portfolio-only, same sentence as create/edit/send.
    crate::rewards::ensure_marketing_boost_portfolio(&state, account_id, "marketing_boost").await?;

    if let Some(bn) = body.business_number {
        let bn = bn.trim().to_string();
        if bn.is_empty() || !bn.chars().all(|c| c.is_ascii_digit()) || bn.len() < 3 || bn.len() > 8
        {
            return Err(AppError::BadRequest(
                "The business number must be 3 to 8 digits.".to_string(),
            ));
        }
        sqlx::query(
            "INSERT INTO marketing_boost_config (account_id, business_number) VALUES ($1, $2) \
             ON CONFLICT (account_id) DO UPDATE SET business_number = EXCLUDED.business_number, \
             updated_at = now()",
        )
        .bind(account_id)
        .bind(&bn)
        .execute(&state.db)
        .await?;
    }

    if let Some(key) = body.api_key {
        let key = key.trim().to_string();
        // A mask-like value means "the screen kept the stored key, don't overwrite it with a mask".
        if !key.is_empty() && !crate::security::provider_key_crypto::is_mask_like(&key) {
            let sealed =
                crate::security::provider_key_crypto::encrypt_for_storage(&state.db, &key).await?;
            sqlx::query(
                "INSERT INTO provider_keys (account_id, provider, api_key, is_active, scope, secrets) \
                 VALUES ($1, 'marketing_boost', $2, true, 'tenant', '{}'::jsonb) \
                 ON CONFLICT (account_id, provider) DO UPDATE SET api_key = EXCLUDED.api_key, \
                 is_active = true, updated_at = now()",
            )
            .bind(account_id)
            .bind(&sealed)
            .execute(&state.db)
            .await?;
        }
    }

    Ok(Json(read_config(&state, account_id).await?))
}

/// POST /api/v1/marketing-boost/config/test — prove the stored key works (reads the destination
/// list; it issues no voucher). Refuses cleanly when no key is stored.
pub async fn test_config(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = parse_account(&user)?;
    crate::rewards::ensure_marketing_boost_portfolio(&state, account_id, "marketing_boost").await?;

    let cfg = crate::rewards::marketing_boost::resolve_config(&state, account_id).await?;
    if !cfg.key_set {
        return Err(AppError::BadRequest(
            crate::rewards::marketing_boost::NO_KEY_SENTENCE.to_string(),
        ));
    }

    let destinations = crate::delivery::direct_api::marketing_boost::fetch_destinations(
        &state.http_client,
        &cfg.api_key,
        &cfg.sender,
    )
    .await?;
    Ok(Json(json!({
        "ok": true,
        "message": "The reward service answered — the key works.",
        "destinations": destinations,
    })))
}
