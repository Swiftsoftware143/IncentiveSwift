//! BYO-Telnyx-key inbound (kanban t_09bcb6fd).
//!
//! A workspace in `own_key` mode texts from its OWN Telnyx account. That account's webhook
//! deliveries are signed with the TENANT's account Ed25519 key — not the deployment's key — so the
//! signed inbound receiver ([`crate::handlers::sms_handler::channel_inbound_webhook`]) can only
//! accept them when the workspace's own Telnyx account public key is stored beside its key:
//! `provider_keys.metadata.public_key` on the active `telnyx_sms` row.
//!
//! Why `metadata` and not a new column: the row is already the one every SMS path reads for the
//! workspace (`sms_wallet::own_sender`), `metadata` is already the home of `from_number` (the
//! tenant's own sending number), and a `jsonb_set` write touches ONLY the one field so saving a
//! signing key can never wipe the number (and vice versa).
//!
//! The public key is a PUBLIC value (Telnyx publishes it from `GET /v2/public_key`), so it is
//! stored in plain text in `metadata` — only the API key beside it is sealed.
//!
//! Plain sentences only: the customer's view is the Texting screen; the webhook caller's view is
//! the 503 detail. Neither names a provider error string it cannot act on.

use crate::security::telnyx_signature;
use crate::state::AppState;
use base64::Engine as _;
use sqlx::PgPool;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use uuid::Uuid;

/// The `provider_keys.metadata` key the workspace's Telnyx account public key lives under.
pub const PUBLIC_KEY_FIELD: &str = "public_key";

/// Length of a raw Ed25519 public key, in bytes.
pub const PUBLIC_KEY_BYTES: usize = 32;

/// Where the tenant copies the value from — printed on the Texting screen and in the refusal.
pub const WHERE_TO_PASTE: &str =
    "Telnyx Mission Control → Account → Keys → the account's Ed25519 public key (base64, 32 bytes)";

/// The detail a refused BYOK delivery is answered with when the owning workspace has no signing
/// key saved. It names the gap, not the caller's mistake.
pub const MISSING_KEY_DETAIL: &str =
    "The workspace that owns this number texts with its own Telnyx account, but its Telnyx account \
     public key (webhook signing key) is not saved, so this delivery cannot be verified and nothing \
     was applied. Save it under Texting → Webhook signing key (or Integrations → Telnyx SMS): \
     Telnyx Mission Control → Account → Keys → the account's Ed25519 public key (base64, 32 bytes).";

/// A workspace's own Telnyx account public key, ready to verify a delivery against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByokKeyCandidate {
    pub account_id: Uuid,
    pub public_key: String,
}

/// Validate a pasted Telnyx account public key: base64 of exactly 32 bytes.
///
/// Returns the trimmed value on success; a plain sentence on failure (never a base64 error).
pub fn validate_public_key(raw: &str) -> Result<String, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err(
            "Paste your Telnyx account public key (base64, 32 bytes) first — it is under \
             Telnyx Mission Control → Account → Keys."
                .to_string(),
        );
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(key.as_bytes())
        .map_err(|_| {
            "That is not a Telnyx account public key. Copy the account's Ed25519 public key from \
             Telnyx Mission Control → Account → Keys — it is base64 and decodes to 32 bytes."
                .to_string()
        })?;
    if decoded.len() != PUBLIC_KEY_BYTES {
        return Err(format!(
            "That key is {} bytes long; a Telnyx account public key is {PUBLIC_KEY_BYTES} bytes \
             (44 base64 characters). Copy the account's public key from Telnyx Mission Control → \
             Account → Keys.",
            decoded.len()
        ));
    }
    Ok(key.to_string())
}

/// Show a key as a short fingerprint (`ABCDEF…WXYZ`) so a screen can say one is saved without
/// reprinting the whole value.
pub fn mask_public_key(key: &str) -> String {
    let k = key.trim();
    if k.len() <= 10 {
        return "•".repeat(k.chars().count());
    }
    let head: String = k.chars().take(6).collect();
    let tail: String = k
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

/// The workspace's saved Telnyx account public key, if any (`provider_keys.metadata.public_key`
/// on its active `telnyx_sms` row). Runs in the caller's scope: for a tenant request that is the
/// tenant's own row; for the anonymous receiver, the service scope.
pub async fn saved_public_key(pool: &PgPool, account_id: Uuid) -> Result<Option<String>, String> {
    let key: Option<String> = sqlx::query_scalar(
        "SELECT NULLIF(btrim(COALESCE(metadata->>'public_key', '')), '')
           FROM provider_keys
          WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true
          ORDER BY updated_at DESC
          LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("webhook signing key read failed: {e}"))?
    .flatten();
    Ok(key)
}

/// Save (or clear, with `None`/blank) the workspace's Telnyx account public key.
///
/// Uses `jsonb_set` / `-` on the ONE field so saving a signing key can never wipe `from_number`.
/// Refuses when the workspace has no active Telnyx key row to attach the value to.
pub async fn save_public_key(
    pool: &PgPool,
    account_id: Uuid,
    raw: Option<&str>,
) -> Result<Option<String>, String> {
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM provider_keys
          WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true",
    )
    .bind(account_id)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("telnyx key lookup failed: {e}"))?;
    if rows == 0 {
        return Err(crate::sms_wallet::NO_KEY_SENTENCE.to_string());
    }

    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => {
            sqlx::query(
                "UPDATE provider_keys
                    SET metadata = COALESCE(metadata, '{}'::jsonb) - $2,
                        updated_at = now()
                  WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true",
            )
            .bind(account_id)
            .bind(PUBLIC_KEY_FIELD)
            .execute(pool)
            .await
            .map_err(|e| format!("webhook signing key clear failed: {e}"))?;
            Ok(None)
        }
        Some(v) => {
            let key = validate_public_key(v)?;
            sqlx::query(
                "UPDATE provider_keys
                    SET metadata = jsonb_set(COALESCE(metadata, '{}'::jsonb), '{public_key}', to_jsonb($2::text), true),
                        updated_at = now()
                  WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true",
            )
            .bind(account_id)
            .bind(&key)
            .execute(pool)
            .await
            .map_err(|e| format!("webhook signing key save failed: {e}"))?;
            Ok(Some(key))
        }
    }
}

/// Read the workspace's Telnyx account public key straight from Telnyx (`GET /v2/public_key`) using
/// the workspace's OWN stored Telnyx API key — one click instead of copying from Mission Control.
pub async fn fetch_public_key_from_telnyx(
    state: &AppState,
    account_id: Uuid,
) -> Result<String, String> {
    let stored: Option<String> = sqlx::query_scalar::<_, String>(
        "SELECT api_key FROM provider_keys
          WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true
          ORDER BY updated_at DESC
          LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| format!("telnyx key read failed: {e}"))?
    .filter(|s| !s.trim().is_empty());
    let Some(stored) = stored else {
        return Err(crate::sms_wallet::NO_KEY_SENTENCE.to_string());
    };
    let api_key = crate::sms_wallet::decrypt_key(&state.db, &stored).await?;

    let resp = state
        .http_client
        .get("https://api.telnyx.com/v2/public_key")
        .bearer_auth(&api_key)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("Could not reach Telnyx to read your account public key: {e}"))?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        return Err(format!(
            "Telnyx refused the request for your account public key (HTTP {}). Check that the \
             Telnyx API key saved in Integrations is valid.",
            status.as_u16()
        ));
    }
    let raw = body
        .pointer("/data/public_key")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if raw.is_empty() {
        return Err(
            "Telnyx answered but returned no account public key. Paste it from Telnyx Mission \
             Control → Account → Keys instead."
                .to_string(),
        );
    }
    validate_public_key(&raw)
}

/// Every active own_key workspace whose Telnyx account public key is saved — the extra candidate
/// keys the inbound receiver may verify a delivery against (kanban t_09bcb6fd).
///
/// Service-scoped on purpose: the caller is the anonymous webhook, and a cross-workspace key set
/// can never be read from a tenant scope.
pub async fn own_key_candidates(pool: &PgPool) -> Vec<ByokKeyCandidate> {
    crate::db::scope::service_scope(async {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT a.id, btrim(pk.metadata->>'public_key')
               FROM provider_keys pk
               JOIN accounts a ON a.id = pk.account_id
              WHERE pk.provider = 'telnyx_sms'
                AND pk.is_active = true
                AND a.sms_mode = 'own_key'
                AND NULLIF(btrim(COALESCE(pk.metadata->>'public_key', '')), '') IS NOT NULL
              ORDER BY pk.updated_at DESC",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "BYOK signing key census failed — only the deployment key will be tried");
            Vec::new()
        });
        rows.into_iter()
            .map(|(account_id, public_key)| ByokKeyCandidate {
                account_id,
                public_key,
            })
            .collect()
    })
    .await
}

/// True when this workspace texts with its own Telnyx account (`own_key`) and has NO account
/// public key saved — its inbound deliveries cannot be verified, which the receiver reports as a
/// configuration gap instead of a generic 401.
pub async fn own_key_missing_public_key(pool: &PgPool, account_id: Uuid) -> Result<bool, String> {
    if crate::sms_wallet::account_mode(pool, account_id).await? != "own_key" {
        return Ok(false);
    }
    Ok(saved_public_key(pool, account_id).await?.is_none())
}

/// Log the missing-key refusal ONCE per workspace per process — Telnyx retries a non-2xx, and one
/// line is evidence while a line per retry is noise.
pub fn log_missing_public_key_once(account_id: Uuid) {
    static LOGGED: OnceLock<Mutex<HashSet<Uuid>>> = OnceLock::new();
    let set = LOGGED.get_or_init(|| Mutex::new(HashSet::new()));
    let first = {
        let mut guard = set.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(account_id)
    };
    if first {
        tracing::error!(
            account_id = %account_id,
            "Telnyx inbound webhook refused: this workspace texts with its own Telnyx account (own_key) \
             but has no Telnyx account public key saved — its replies cannot be verified until the key \
             is pasted under Texting → Webhook signing key (logged once per workspace)"
        );
    }
}

/// The 503 refusal for a BYOK delivery whose workspace has no signing key saved.
pub fn missing_key_rejection() -> telnyx_signature::TelnyxRejection {
    telnyx_signature::TelnyxRejection {
        status: axum::http::StatusCode::SERVICE_UNAVAILABLE,
        reason: "telnyx_byok_public_key_missing",
        detail: MISSING_KEY_DETAIL.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_b64() -> String {
        use ring::rand::SystemRandom;
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("generate key");
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse key");
        base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref())
    }

    #[test]
    fn a_real_32_byte_public_key_is_accepted() {
        let k = key_b64();
        assert_eq!(k.len(), 44);
        assert_eq!(validate_public_key(&format!("  {k}  ")).unwrap(), k);
    }

    #[test]
    fn junk_and_wrong_lengths_are_refused_with_a_plain_sentence() {
        assert!(validate_public_key("")
            .unwrap_err()
            .contains("Paste your Telnyx account public key"));
        let short = base64::engine::general_purpose::STANDARD.encode(b"too short");
        let err = validate_public_key(&short).unwrap_err();
        assert!(err.contains("32 bytes"), "{err}");
        assert!(validate_public_key("not base64 at all!!")
            .unwrap_err()
            .contains("not a Telnyx account public key"));
    }

    #[test]
    fn masking_keeps_a_fingerprint_without_the_whole_key() {
        let k = key_b64();
        let m = mask_public_key(&k);
        assert!(m.starts_with(&k[..6]));
        assert!(m.ends_with(&k[k.len() - 4..]));
        assert!(!m.contains(&k[6..k.len() - 4]));
    }
}
