//! Provider Keys handler - manage per-account third-party API keys.
//!
//! Endpoints:
//!   GET  /api/v1/provider-keys          - list keys for current account
//!   POST /api/v1/provider-keys          - upsert a key
//!   DELETE /api/v1/provider-keys/:provider - delete a key by provider name
//!   GET  /api/v1/available-providers    - list all available provider types

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::delivery::coreswift_external::ConnError;
use crate::security::provider_key_crypto::mask;

/// Mask the companion credentials stored in `provider_keys.secrets` (one `enc:v1:` value per field,
/// kanban t_0ad5f2d3). The ciphertext never leaves the process; each value is decrypted and masked
/// exactly like `api_key`.
async fn mask_secrets(
    state: &AppState,
    stored: Option<serde_json::Value>,
) -> Result<serde_json::Value, AppError> {
    let mut out = serde_json::Map::new();
    if let Some(serde_json::Value::Object(map)) = stored {
        for (field, value) in map {
            let Some(sealed) = value.as_str() else {
                continue;
            };
            if sealed.trim().is_empty() {
                continue;
            }
            let plain = crate::security::provider_key_crypto::decrypt_from_storage(
                &state.db,
                sealed.trim(),
            )
            .await
            .unwrap_or_default();
            if !plain.trim().is_empty() {
                out.insert(field, json!(mask(&plain)));
            }
        }
    }
    Ok(serde_json::Value::Object(out))
}

/// GET /api/v1/provider-keys
pub async fn list_provider_keys(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    let rows = sqlx::query(
        r#"
        SELECT pk.id, pk.account_id, pk.provider, pk.api_key, pk.base_url,
               pk.metadata, pk.is_active, pk.scope, pk.secrets, pk.created_at, pk.updated_at,
               ap.name AS provider_name, ap.description AS provider_description
        FROM provider_keys pk
        LEFT JOIN available_providers ap ON ap.key = pk.provider
        WHERE pk.account_id = $1
        ORDER BY pk.provider
        "#,
    )
    .bind(account_id)
    .fetch_all(&state.db)
    .await?;

    // provider_keys.api_key is CIPHERTEXT at rest (src/security/provider_key_crypto.rs), so
    // the read-back mask is computed from the DECRYPTED value. The ciphertext is never
    // returned to a client, and a row that cannot be decrypted is a hard error rather than a
    // silent "***" mask.
    let mut items: Vec<Value> = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        let raw_key: String = row.get("api_key");
        let plain =
            crate::security::provider_key_crypto::decrypt_from_storage(&state.db, raw_key.trim())
                .await?;
        items.push(json!({
            "id": row.get::<Uuid, _>("id"),
            "account_id": row.get::<Uuid, _>("account_id"),
            "provider": row.get::<String, _>("provider"),
            "api_key_masked": mask(&plain),
            "secrets_masked": mask_secrets(&state, row.get::<Option<serde_json::Value>, _>("secrets")).await?,
            "base_url": row.get::<Option<String>, _>("base_url"),
            "metadata": row.get::<Option<serde_json::Value>, _>("metadata"),
            "is_active": row.get::<bool, _>("is_active"),
            "scope": row.get::<String, _>("scope"),
            "provider_name": row.get::<Option<String>, _>("provider_name"),
            "provider_description": row.get::<Option<String>, _>("provider_description"),
            "created_at": row.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            "updated_at": row.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        }));
    }

    Ok(Json(json!({ "items": items, "count": items.len() })))
}

/// GET /api/v1/provider-keys/:provider — one key, masked (the single-slot read the console uses,
/// kanban t_0ad5f2d3). Mirrors `list_provider_keys` for exactly one provider.
pub async fn get_provider_key(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(provider): Path<String>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;
    let provider = provider.trim().to_ascii_lowercase();

    let row = sqlx::query(
        r#"
        SELECT pk.id, pk.account_id, pk.provider, pk.api_key, pk.base_url,
               pk.metadata, pk.is_active, pk.scope, pk.secrets, pk.created_at, pk.updated_at,
               ap.name AS provider_name, ap.description AS provider_description
        FROM provider_keys pk
        LEFT JOIN available_providers ap ON ap.key = pk.provider
        WHERE pk.account_id = $1 AND pk.provider = $2
        "#,
    )
    .bind(account_id)
    .bind(&provider)
    .fetch_optional(&state.db)
    .await?;

    let Some(row) = row else {
        return Err(AppError::NotFound(format!(
            "No credential stored for '{}' on this workspace.",
            provider
        )));
    };

    let raw_key: String = row.get("api_key");
    let plain =
        crate::security::provider_key_crypto::decrypt_from_storage(&state.db, raw_key.trim())
            .await?;

    Ok(Json(json!({
        "id": row.get::<Uuid, _>("id"),
        "account_id": row.get::<Uuid, _>("account_id"),
        "provider": row.get::<String, _>("provider"),
        "api_key_masked": mask(&plain),
        "secrets_masked": mask_secrets(&state, row.get::<Option<serde_json::Value>, _>("secrets")).await?,
        "base_url": row.get::<Option<String>, _>("base_url"),
        "metadata": row.get::<Option<serde_json::Value>, _>("metadata"),
        "is_active": row.get::<bool, _>("is_active"),
        "scope": row.get::<String, _>("scope"),
        "provider_name": row.get::<Option<String>, _>("provider_name"),
        "provider_description": row.get::<Option<String>, _>("provider_description"),
        "created_at": row.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
        "updated_at": row.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
    })))
}

/// POST /api/v1/provider-keys
pub async fn upsert_provider_key(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(mut body): Json<UpsertInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    // CATALOGUE GATE (kanban t_289bc8b0). Until now this route stored a credential for ANY string
    // the caller sent, and the catalogue carried rows that NO code path in this app can spend - so a
    // customer could paste a real key, get 200, and nothing would ever read it. Two refusals, both
    // 400, both naming the cause:
    //   * a provider that is not in `available_providers` at all;
    //   * a catalogue row flagged `coming_soon`, which is what migration
    //     20261011_provider_coming_soon.sql sets on the five zero-reader rows (convertkit,
    //     letterman, mailchimp, nexweave, sam_gov).
    let catalogue: Option<(String, bool)> = sqlx::query_as(
        "SELECT name, COALESCE(coming_soon, false) FROM available_providers WHERE key = $1",
    )
    .bind(&body.provider)
    .fetch_optional(&state.db)
    .await?;

    match catalogue {
        None => {
            return Err(AppError::BadRequest(format!(
                "Unknown provider: '{}'. Must be one of the available providers.",
                body.provider
            )));
        }
        Some((name, true)) => {
            return Err(AppError::BadRequest(format!(
                "{name} is Coming Soon and cannot be connected yet - nothing in IncentiveSwift reads its key."
            )));
        }
        Some((_, false)) => {}
    }

    // Encrypt BEFORE the write so the column only ever holds 'enc:v1:' ciphertext. This
    // FAILS CLOSED (500) when PROVIDER_KEY_ENC_SECRET is missing — a plaintext credential is
    // never stored as a fallback. A blank/omitted api_key stays '' so the ON CONFLICT CASE
    // below keeps the previously stored ciphertext untouched.
    let plaintext_raw = body.api_key.as_deref().unwrap_or("").trim().to_string();
    // THE MASKED ROUND-TRIP (see provider_key_crypto::is_mask_like). A value that is really the
    // preview this app displays for a saved key means what a blank value means here — keep the
    // stored credential — and a preview with nothing stored is refused instead of creating a
    // connection that can never authenticate.
    let plaintext = if crate::security::provider_key_crypto::is_mask_like(&plaintext_raw) {
        let stored: Option<String> = sqlx::query_scalar(
            "SELECT COALESCE(api_key,'') FROM provider_keys WHERE account_id = $1 AND provider = $2",
        )
        .bind(account_id)
        .bind(&body.provider)
        .fetch_optional(&state.db)
        .await?;
        if stored.map(|s| !s.trim().is_empty()).unwrap_or(false) {
            String::new()
        } else {
            return Err(AppError::BadRequest(
                "That is the masked preview of a saved key, not the key itself — paste the full credential."
                    .to_string(),
            ));
        }
    } else {
        plaintext_raw
    };
    let stored_api_key =
        crate::security::provider_key_crypto::encrypt_for_storage(&state.db, &plaintext).await?;

    // COMPANION CREDENTIALS (kanban t_0ad5f2d3) — sealed one value at a time into
    // `provider_keys.secrets`, like api_key. A value that is really the masked preview of a stored
    // companion keeps the stored ciphertext (the same round-trip api_key handles above); a fresh
    // value is sealed; a field omitted entirely is left untouched by the empty-map CASE below.
    let mut sealed_secrets = serde_json::Map::new();
    if let Some(secrets) = &body.secrets {
        for (field, value) in secrets {
            let Some(plain_val) = value.as_str() else {
                continue;
            };
            let plain_val = plain_val.trim();
            if plain_val.is_empty() {
                continue;
            }
            if crate::security::provider_key_crypto::is_mask_like(plain_val) {
                let stored: Option<String> = sqlx::query_scalar(
                    "SELECT COALESCE(secrets->>$2, '') FROM provider_keys \
                     WHERE account_id = $1 AND provider = $3",
                )
                .bind(account_id)
                .bind(field)
                .bind(&body.provider)
                .fetch_optional(&state.db)
                .await?;
                if let Some(s) = stored.filter(|s| !s.trim().is_empty()) {
                    sealed_secrets.insert(field.clone(), json!(s));
                }
                continue;
            }
            let sealed =
                crate::security::provider_key_crypto::encrypt_for_storage(&state.db, plain_val)
                    .await?;
            sealed_secrets.insert(field.clone(), json!(sealed));
        }
    }
    let secrets_json = serde_json::Value::Object(sealed_secrets);

    // The destination is TENANT-SETTABLE, so it is gated at the source as well as at every use:
    // refuse an internal endpoint here (the platform's own preset for the provider is admitted),
    // instead of storing a destination that would only be refused later. Kanban t_f3c75b2a.
    if let Some(base_url) = body
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        crate::security::webhook_security::gate_provider_endpoint(
            &state.db,
            &body.provider,
            base_url,
        )
        .await
        .map_err(|reason| {
            AppError::BadRequest(format!("base_url refused by security policy: {}", reason))
        })?;
    }

    // BYO-Telnyx-key inbound (kanban t_09bcb6fd): `metadata.public_key` is the workspace's Telnyx
    // account public key — the webhook signing key replies verify against. Validate it at this
    // door too (base64, 32 bytes), drop a blank one, and KEEP a key saved earlier on the Texting
    // screen when this save's metadata does not mention it: the metadata column is replaced whole,
    // so re-saving from the Integrations card must never silently wipe the signing key.
    if body.provider == "telnyx_sms" {
        if let Some(meta) = body.metadata.as_mut().and_then(|m| m.as_object_mut()) {
            match meta
                .get("public_key")
                .and_then(|v| v.as_str())
                .map(str::trim)
            {
                Some("") => {
                    meta.remove("public_key");
                }
                Some(v) => {
                    let checked =
                        crate::sms_byok::validate_public_key(v).map_err(AppError::BadRequest)?;
                    meta.insert("public_key".to_string(), json!(checked));
                }
                None => {}
            }
            if !meta.contains_key("public_key") {
                if let Ok(Some(existing)) =
                    crate::sms_byok::saved_public_key(&state.db, account_id).await
                {
                    meta.insert("public_key".to_string(), json!(existing));
                }
            }
        }
    }

    // Upsert using EXCLUDED pattern
    let row = sqlx::query(
        r#"
        INSERT INTO provider_keys (account_id, provider, api_key, base_url, metadata, is_active, scope, secrets)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        ON CONFLICT (account_id, provider)
        DO UPDATE SET
            api_key = CASE
                WHEN EXCLUDED.api_key IS NOT NULL AND EXCLUDED.api_key != ''
                THEN EXCLUDED.api_key
                ELSE provider_keys.api_key
            END,
            base_url = COALESCE(EXCLUDED.base_url, provider_keys.base_url),
            metadata = CASE
                WHEN EXCLUDED.metadata IS NOT NULL AND EXCLUDED.metadata != '{}'::jsonb
                THEN EXCLUDED.metadata
                ELSE provider_keys.metadata
            END,
            is_active = EXCLUDED.is_active,
            scope = EXCLUDED.scope,
            secrets = CASE
                WHEN EXCLUDED.secrets IS NOT NULL AND EXCLUDED.secrets != '{}'::jsonb
                THEN EXCLUDED.secrets
                ELSE provider_keys.secrets
            END,
            updated_at = now()
        RETURNING id, account_id, provider, api_key, base_url, metadata, is_active, scope, secrets, created_at, updated_at
        "#
    )
    .bind(account_id)
    .bind(&body.provider)
    .bind(&stored_api_key)
    .bind(&body.base_url)
    .bind(&body.metadata)
    .bind(body.is_active.unwrap_or(true))
    .bind(body.scope.as_deref().unwrap_or("account"))
    .bind(&secrets_json)
    .fetch_one(&state.db)
    .await?;

    // CONNECTING IS ENOUGH (David, 2026-11-28): "once the connection is made it is supposed to push
    // by default — that is not something you fix one by one in each account." The key IS the switch;
    // this only writes an explicit `enabled` when the account has not expressed one, so a deliberate
    // OFF is never reversed behind the account's back. Fires only for provider = `coreswift`.
    crate::delivery::coreswift_external::ensure_coreswift_sync_default(
        &state.db,
        account_id,
        &body.provider,
    )
    .await?;

    let raw_key: String = row.get("api_key");
    // The response masks the credential that is actually in the row: the request value when
    // one was supplied, otherwise the DECRYPTED previously-stored key. Ciphertext is never
    // returned to the client.
    let mask_source = if plaintext.is_empty() {
        crate::security::provider_key_crypto::decrypt_from_storage(&state.db, raw_key.trim())
            .await?
    } else {
        plaintext.clone()
    };
    let item = json!({
        "id": row.get::<Uuid, _>("id"),
        "account_id": row.get::<Uuid, _>("account_id"),
        "provider": row.get::<String, _>("provider"),
        "api_key_masked": mask(&mask_source),
        "secrets_masked": mask_secrets(&state, row.get::<Option<serde_json::Value>, _>("secrets")).await?,
        "base_url": row.get::<Option<String>, _>("base_url"),
        "metadata": row.get::<Option<serde_json::Value>, _>("metadata"),
        "is_active": row.get::<bool, _>("is_active"),
        "scope": row.get::<String, _>("scope"),
        "created_at": row.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
        "updated_at": row.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
    });

    Ok(Json(json!({ "item": item })))
}

/// DELETE /api/v1/provider-keys/:provider
pub async fn delete_provider_key(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(provider): Path<String>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    let result = sqlx::query("DELETE FROM provider_keys WHERE account_id = $1 AND provider = $2")
        .bind(account_id)
        .bind(&provider)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!(
            "Provider key not found for provider '{}'",
            provider
        )));
    }

    Ok(Json(json!({ "status": "deleted", "provider": provider })))
}

/// GET /api/v1/available-providers
pub async fn list_available_providers(
    State(state): State<AppState>,
) -> Result<Json<Value>, AppError> {
    let rows = sqlx::query(
        "SELECT key, name, description, requires_base_url, requires_metadata, requires_secrets, icon, \
                COALESCE(coming_soon, false) AS coming_soon \
           FROM available_providers ORDER BY name",
    )
    .fetch_all(&state.db)
    .await?;

    let items: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "key": row.get::<String, _>("key"),
                "name": row.get::<String, _>("name"),
                "description": row.get::<Option<String>, _>("description"),
                "requires_base_url": row.get::<bool, _>("requires_base_url"),
                "requires_metadata": row.get::<serde_json::Value, _>("requires_metadata"),
                // The companion credentials a payment-processor slot needs beside its primary key
                // (kanban t_0ad5f2d3): the console renders a password input per field.
                "requires_secrets": row.get::<serde_json::Value, _>("requires_secrets"),
                "icon": row.get::<Option<String>, _>("icon"),
                // A catalogue row that no code path in this app can spend (kanban t_289bc8b0):
                // the console renders it as a non-interactive Coming Soon card and
                // `upsert_provider_key` refuses it, so the flag is served and enforced, not
                // decorative.
                "coming_soon": row.get::<bool, _>("coming_soon"),
            })
        })
        .collect();

    Ok(Json(json!({ "items": items, "count": items.len() })))
}

/// GET /api/v1/integration-catalogue
///
/// The Integration Center catalogue — the providers this app actually spends credentials against
/// (owner ruling: no placeholder cards). Rows live in `integration_catalogue` (seeded by migration
/// `zzzz…_is66_integration_catalogue.sql`); this route only returns the static card data
/// (key, name, category, sign-up link, connect screen). Each card's CONNECTED state is read by the
/// console from that provider's own config endpoint, so a catalogue row can never invent a
/// connection.
pub async fn integration_catalogue(
    State(state): State<AppState>,
    _auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let rows = sqlx::query(
        "SELECT key, name, category, signup_url, connect_screen, admin_only \
           FROM integration_catalogue ORDER BY sort_order, name",
    )
    .fetch_all(&state.db)
    .await?;

    let items: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "key": row.get::<String, _>("key"),
                "name": row.get::<String, _>("name"),
                "category": row.get::<Option<String>, _>("category"),
                "signup_url": row.get::<Option<String>, _>("signup_url"),
                "connect_screen": row.get::<Option<String>, _>("connect_screen"),
                "admin_only": row.get::<bool, _>("admin_only"),
            })
        })
        .collect();

    Ok(Json(json!({ "items": items, "count": items.len() })))
}

// ---- Input types ----

#[derive(Deserialize)]
pub struct UpsertInput {
    pub provider: String,
    pub api_key: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
    #[serde(default)]
    pub is_active: Option<bool>,
    #[serde(default)]
    pub scope: Option<String>,
    /// Companion credentials for a payment-processor slot (kanban t_0ad5f2d3): Stripe's publishable
    /// key and webhook signing secret, NMI's tokenization key and signing key, EPI's signing secret.
    /// Each value is sealed into `provider_keys.secrets`, one at a time, like `api_key`.
    #[serde(default)]
    pub secrets: Option<serde_json::Map<String, serde_json::Value>>,
}

// ---- CoreSwift integration proxy (server-side, key stays server-side) ----

pub async fn get_coreswift_conn(
    state: &AppState,
    account_id: &Uuid,
) -> Result<(String, String), AppError> {
    // ONE resolution site for this column: `coreswift_external::resolve_coreswift_connection`
    // (row -> platform preset -> config -> default) plus the provider-endpoint gate, so the
    // routes below cannot drift from the delivery path (kanban t_f3c75b2a).
    match crate::delivery::coreswift_external::resolve_coreswift_connection(state, account_id).await
    {
        Ok(conn) => Ok(conn),
        Err(ConnError::NotConnected) => {
            Err(AppError::NotFound("CoreSwift is not connected".to_string()))
        }
        Err(ConnError::Refused(reason)) => Err(AppError::Forbidden(format!(
            "CoreSwift endpoint refused by security policy: {}",
            reason
        ))),
    }
}

/// GET /api/v1/integrations/coreswift/lists
pub async fn coreswift_lists(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    let (api_key, base_url) = get_coreswift_conn(&state, &account_id).await?;

    let url = format!("{base_url}/api/external/lists");
    let resp = state
        .http_client
        .get(&url)
        .bearer_auth(&api_key)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| AppError::UpstreamRefused(format!("CoreSwift unreachable: {e}")))?;

    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or_else(|_| json!({ "lists": [] }));

    if !status.is_success() {
        let detail = serde_json::to_string(&body).unwrap_or_default();
        tracing::warn!("CoreSwift refused the lists request: {status} {detail}");
        return Err(AppError::UpstreamRefused(format!(
            "CoreSwift returned {status} — the stored key was refused, or the CoreSwift URL is \
             wrong. Hub said: {detail}"
        )));
    }

    Ok(Json(body))
}

/// GET /api/v1/integrations/coreswift/status
pub async fn coreswift_status(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    let sync = crate::delivery::coreswift_external::load_sync_settings(&state.db, account_id).await;
    let mapping = sync
        .mapping
        .iter()
        .map(|m| json!({"from": m.from, "to": m.to}))
        .collect::<Vec<_>>();
    // The console's source picker lists the app's OWN answer fields (a quiz/IQS question's
    // crm_field) so a `field:<key>` rule names a real producer, not a guess (kanban t_274e14af).
    let sources =
        crate::delivery::coreswift_external::answer_field_sources(&state.db, account_id).await;
    match crate::delivery::coreswift_external::get_coreswift_connection(&state, &account_id).await {
        Some((_, base_url)) => Ok(Json(json!({
            "connected": true,
            "base_url": base_url,
            "sources": sources,
            "sync": { "enabled": sync.enabled, "list_id": sync.list_id, "tags": sync.tags, "mapping": mapping },
        }))),
        None => Ok(Json(json!({
            "connected": false,
            "base_url": null,
            "sources": sources,
            "sync": { "enabled": sync.enabled, "list_id": sync.list_id, "tags": sync.tags, "mapping": mapping },
        }))),
    }
}

// ---- Manual push (the documented manual fallback for the inbound path) ----

#[derive(Deserialize)]
pub struct CoreswiftPushInput {
    /// Contact to push. Omitted -> the account's most recently captured contact.
    pub contact_id: Option<Uuid>,
    /// Optional CoreSwift list id (picker value from /integrations/coreswift/lists).
    pub list_id: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Extra data points the caller captured (e.g. `{"company_size": "999"}`). They ride into the
    /// hub as `fields`, which is exactly what a `field:<key>` mapping rule reads (kanban t_25b9a7b8).
    #[serde(default)]
    pub fields: Option<serde_json::Map<String, Value>>,
}

/// POST /api/v1/integrations/coreswift/push
///
/// Same code path as the automatic capture push (`push_lead_to_coreswift`).
/// Unlike the capture path this one is user-triggered, so failures are surfaced.
pub async fn coreswift_push(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(body): Json<CoreswiftPushInput>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    // Contacts are shared across the install, so ownership is proven through the
    // entries -> campaigns -> account chain rather than a contacts.account_id.
    let contact_id = match body.contact_id {
        Some(cid) => {
            let owned: Option<Uuid> = sqlx::query_scalar(
                r#"SELECT c.account_id
                   FROM entries e
                   JOIN campaigns c ON c.id = e.campaign_id
                   WHERE e.contact_id = $1 AND c.account_id = $2
                   ORDER BY e.created_at DESC
                   LIMIT 1"#,
            )
            .bind(cid)
            .bind(account_id)
            .fetch_optional(&state.db)
            .await?;

            if owned.is_none() {
                return Err(AppError::NotFound(
                    "Contact not found for this account".to_string(),
                ));
            }
            cid
        }
        None => sqlx::query_scalar(
            r#"SELECT e.contact_id
               FROM entries e
               JOIN campaigns c ON c.id = e.campaign_id
               WHERE c.account_id = $1 AND e.contact_id IS NOT NULL
               ORDER BY e.created_at DESC
               LIMIT 1"#,
        )
        .bind(account_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("No captured contacts yet".to_string()))?,
    };

    // A reserved (harness/test) address is not a person, so the delivery path skips the push
    // entirely (see `coreswift_external::do_push`). Surface THAT as itself — a 400 saying why —
    // instead of the generic "the hub rejected it" 500, which blamed CoreSwift for a request it
    // never received (measured 2026-10-20 against a probe contact).
    let contact_email: Option<String> =
        sqlx::query_scalar("SELECT email FROM contacts WHERE id = $1")
            .bind(contact_id)
            .fetch_optional(&state.db)
            .await?
            .flatten();
    if let Some(addr) = contact_email.as_deref() {
        if crate::security::email_addr::is_reserved_address(addr) {
            return Err(AppError::BadRequest(format!(
                "{addr} is a reserved test address, so no CRM contact was created"
            )));
        }
    }

    // The endpoint is tenant-settable, so the refusal is surfaced as itself (403 + the gate's
    // reason) rather than as "not connected" (kanban t_f3c75b2a).
    if let Err(e) = get_coreswift_conn(&state, &account_id).await {
        return match e {
            AppError::Forbidden(msg) => Err(AppError::Forbidden(msg)),
            _ => Err(AppError::BadRequest(
                "CoreSwift is not connected — store your CoreSwift key first".to_string(),
            )),
        };
    }

    let pushed = crate::delivery::coreswift_external::push_lead_to_coreswift(
        &state,
        &account_id,
        &contact_id,
        &body.tags,
        body.list_id.clone(),
        body.fields.map(Value::Object).unwrap_or_else(|| json!({})),
        "manual_push",
    )
    .await;

    if !pushed {
        return Err(AppError::Internal(
            "CoreSwift rejected the push — check the server log for the hub response".to_string(),
        ));
    }

    Ok(Json(json!({
        "pushed": true,
        "contact_id": contact_id,
        "list_id": body.list_id,
    })))
}

/// POST /api/v1/provider-keys/:provider/test
///
/// Live probe where the provider supports one (CoreSwift -> hub /api/external/lists).
/// For the rest: honest "credential stored, no live probe" — never a fake green.
pub async fn test_provider_key(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(provider): Path<String>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&auth.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    if provider == "coreswift" {
        return match get_coreswift_conn(&state, &account_id).await {
            Err(AppError::Forbidden(msg)) => Err(AppError::Forbidden(msg)),
            Err(_) => Ok(Json(json!({
                "provider": provider,
                "ok": false,
                "live": false,
                "message": "Not connected — store your CoreSwift API key first",
            }))),
            Ok((api_key, base_url)) => {
                let url = format!("{base_url}/api/external/lists");
                let resp = state
                    .http_client
                    .get(&url)
                    .bearer_auth(&api_key)
                    .timeout(std::time::Duration::from_secs(10))
                    .send()
                    .await;

                match resp {
                    Ok(r) if r.status().is_success() => {
                        let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
                        let n = body
                            .get("lists")
                            .and_then(|l| l.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        Ok(Json(json!({
                            "provider": provider,
                            "ok": true,
                            "live": true,
                            "base_url": base_url,
                            "message": format!("CoreSwift reachable — {n} list(s)"),
                        })))
                    }
                    Ok(r) => {
                        let status = r.status();
                        Ok(Json(json!({
                            "provider": provider,
                            "ok": false,
                            "live": true,
                            "base_url": base_url,
                            "message": format!("CoreSwift returned {status} — key rejected or URL wrong"),
                        })))
                    }
                    Err(e) => Ok(Json(json!({
                        "provider": provider,
                        "ok": false,
                        "live": true,
                        "base_url": base_url,
                        "message": format!("CoreSwift unreachable: {e}"),
                    }))),
                }
            }
        };
    }

    // TELNYX SMS LIVE PROBE (kanban t_9d2e2913). "Test connection" for a stored Telnyx SMS
    // credential used to answer `live:false` ("no live probe for this provider") because none
    // existed, so neither the operator nor a proof run could tell a working credential from a
    // dead one without sending a text. This arm reads the SAME row the send path reads
    // (`provider_keys` provider='telnyx_sms' for this account), decrypts it with the same
    // helper, and calls Telnyx with the same bearer header over a READ-ONLY GET — no SMS leaves
    // the building. With a `messaging_profile_id` in the metadata it reads that profile (name +
    // webhook target, the thing that must not 404); otherwise it reads the account balance.
    // Either way a 200 means Telnyx accepted the credentials the send path would use.
    if provider == "telnyx_sms" {
        let stored: Option<(String, Option<Value>)> = sqlx::query_as(
            "SELECT api_key, metadata FROM provider_keys
             WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(account_id)
        .fetch_optional(&state.db)
        .await?;

        let Some((stored_key, meta)) = stored else {
            return Ok(Json(json!({
                "provider": provider,
                "ok": false,
                "live": false,
                "message": "Not connected — store your Telnyx API key first",
            })));
        };

        // Same decrypt helper the send paths call; a stored value that cannot be decrypted is
        // reported as a broken credential, never as a working one.
        let api_key = match crate::security::provider_key_crypto::decrypt_from_storage(
            &state.db,
            stored_key.trim(),
        )
        .await
        {
            Ok(k) if !k.trim().is_empty() => k,
            _ => {
                return Ok(Json(json!({
                    "provider": provider,
                    "ok": false,
                    "live": true,
                    "message": "Stored Telnyx key could not be decrypted — reconnect it",
                })));
            }
        };

        let field = |name: &str| -> String {
            meta.as_ref()
                .and_then(|m| m.get(name))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string()
        };
        // The profile id is tenant-supplied metadata that lands in a URL path; accept only the
        // shape a Telnyx messaging profile id has (hex + dashes) so it can never rewrite the path.
        let profile_id = field("messaging_profile_id")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>();
        let from_number = field("from_number");
        let url = if profile_id.is_empty() {
            "https://api.telnyx.com/v2/balance".to_string()
        } else {
            format!(
                "https://api.telnyx.com/v2/messaging_profiles/{}",
                profile_id
            )
        };

        let resp = state
            .http_client
            .get(&url)
            .bearer_auth(&api_key)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await;

        return match resp {
            Ok(r) if r.status().is_success() => {
                let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
                let detail = if profile_id.is_empty() {
                    "Telnyx accepted the key".to_string()
                } else {
                    let name = body
                        .pointer("/data/name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let hook = body
                        .pointer("/data/webhook_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    format!(
                        "Telnyx accepted the key — messaging profile '{}', webhook {}",
                        name,
                        if hook.is_empty() { "(none set)" } else { hook }
                    )
                };
                let message = if from_number.is_empty() {
                    format!(
                        "{}. No from_number is stored yet, so the send path refuses until a number is added.",
                        detail
                    )
                } else {
                    detail
                };
                Ok(Json(json!({
                    "provider": provider,
                    "ok": true,
                    "live": true,
                    "message": message,
                })))
            }
            Ok(r) => {
                let status = r.status();
                Ok(Json(json!({
                    "provider": provider,
                    "ok": false,
                    "live": true,
                    "message": format!("Telnyx returned {status} — key rejected or credential wrong"),
                })))
            }
            Err(e) => Ok(Json(json!({
                "provider": provider,
                "ok": false,
                "live": true,
                "message": format!("Telnyx unreachable: {e}"),
            }))),
        };
    }

    let stored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM provider_keys
         WHERE account_id = $1 AND provider = $2 AND is_active = true AND api_key <> ''",
    )
    .bind(account_id)
    .bind(&provider)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "provider": provider,
        "ok": stored > 0,
        "live": false,
        "message": if stored > 0 {
            "Credential stored — no live probe for this provider"
        } else {
            "No credential stored for this provider"
        },
    })))
}
