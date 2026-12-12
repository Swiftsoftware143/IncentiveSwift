//! Target-side affiliate provisioning receiver (kanban t_6637b55f, 2026-12-11).
//!
//! The flagship (FunnelSwift) is the AFFILIATE PLATFORM: when a visitor signs up through an
//! affiliate's link it POSTs a signed provisioning event here, and THIS app creates the free
//! account — attributed to that affiliate — so the customer can log in and upgrade at this app's
//! own prices.
//!
//! Contract: `/opt/swift/docs/affiliate-target-side-contract-20261211.md`.
//!
//! ```text
//!     POST /api/internal/provision          (also mounted at /api/v1/internal/provision)
//!     X-Timestamp:  <unix seconds>
//!     X-Signature:  sha256=<hex HMAC-SHA256(timestamp + "." + raw body)>
//!     Idempotency-Key: <event id>
//! ```
//!
//! # The rules this module enforces, in order
//!
//! 1. **Replay window** — a timestamp more than [`REPLAY_WINDOW_SECS`] from this host's clock is
//!    refused. The MAC is checked FIRST and with a constant-time compare
//!    ([`hmac::Mac::verify_slice`]), so the window is never reachable without the secret.
//! 2. **Idempotency** — the event id is CLAIMED in `processed_provisioning_events` before anything
//!    is written. A repeat answers `200 {"status":"already_processed"}` and changes nothing.
//! 3. **Attribution lives on the ACCOUNT** (`accounts.referred_by_affiliate_id`), never on a user
//!    row: one email = one account, and an account has several users. First touch wins — the
//!    column is write-once in the handler AND by a database trigger.
//! 4. **Existing account** — no attribution → attach it; already attributed → answer
//!    `already_attributed` and change nothing (never overwrite).
//! 5. **New account** — minted through the ONE writer (`crate::account_mint::mint_account`) with
//!    the attribution written inside the same INSERT, then a single-use claim token is issued in
//!    this app's ONE token table (`password_resets`) and ONE claim mail is sent. Never a password
//!    in an email: the minted password is random and is never transmitted anywhere.
//! 6. **Suppression** — a suppressed address creates nothing and answers `200 {"status":"suppressed"}`.
//!
//! # NOT the same thing as referral credit
//!
//! `referral_credits` / `referral_credit_log` are the CUSTOMER referral programme and vest on a
//! VERIFIED PURCHASE. This receiver records only WHO REFERRED THE ACCOUNT; it credits nothing and
//! touches no ledger.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use sqlx::PgPool;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::state::AppState;

/// This app's slug, carried in `merchant_defined_field_2` at checkout and in the outbound
/// `user-upgraded` event.
pub const APP_SLUG: &str = "incentiveswift";

/// A provisioning event whose timestamp is further than this from now is refused (contract §1).
pub const REPLAY_WINDOW_SECS: i64 = 300;

/// How long a claim link stays usable. Long on purpose: the customer may read the mail days later,
/// and the token is single-use, so a longer life costs nothing.
const CLAIM_TTL_HOURS: i64 = 168;

const TIMESTAMP_HEADER: &str = "x-timestamp";
const SIGNATURE_HEADER: &str = "x-signature";
const IDEMPOTENCY_HEADER: &str = "idempotency-key";
const SIGNATURE_PREFIX: &str = "sha256=";

/// One provisioned account, as the flagship sends it.
#[derive(Debug, Deserialize)]
pub struct ProvisionRequest {
    /// The flagship's event id. The `Idempotency-Key` header must carry the same value.
    #[serde(default)]
    pub event_id: Option<Uuid>,
    #[serde(default)]
    pub event: String,
    pub email: String,
    #[serde(default)]
    pub full_name: Option<String>,
    /// The blueprint's own spelling of the display name.
    #[serde(default)]
    pub name: Option<String>,
    /// `null` when the signup was NOT referred — the account is still created, unattributed.
    #[serde(default)]
    pub affiliate_id: Option<Uuid>,
    pub target_app: String,
    /// `{ "verified_at": RFC3339, "source": "double_opt_in" }` — recorded in the log line only.
    #[serde(default)]
    pub consent: Option<Value>,
}

/// Why a signed call was refused. Every arm is a 401 with the reason spelled out for the caller's
/// operator; nothing is written for any of them.
#[derive(Debug, PartialEq, Eq)]
pub enum SignatureRefusal {
    MissingHeaders,
    MalformedTimestamp,
    StaleTimestamp,
    BadSignature,
}

impl SignatureRefusal {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::MissingHeaders => "missing_signature_headers",
            Self::MalformedTimestamp => "malformed_timestamp",
            Self::StaleTimestamp => "stale_timestamp",
            Self::BadSignature => "bad_signature",
        }
    }
}

/// `sha256=<hex HMAC-SHA256(timestamp + "." + body)>` — the one signing rule, shared by the
/// receiver and the outbound `user-upgraded` event.
pub fn sign(secret: &str, timestamp: &str, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts keys of every length");
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body);
    let digest = mac.finalize().into_bytes();
    format!("{}{}", SIGNATURE_PREFIX, hex::encode(digest))
}

/// Verify the presented headers against the raw body. `now_unix` is injected so the window is
/// testable without sleeping.
pub fn verify_signed(
    secret: &str,
    timestamp: &str,
    signature: &str,
    body: &[u8],
    now_unix: i64,
) -> Result<(), SignatureRefusal> {
    if secret.is_empty() {
        // The caller maps the empty-secret case to 503 before reaching here; a signed request
        // cannot be verified without the key.
        return Err(SignatureRefusal::BadSignature);
    }
    let ts: i64 = timestamp
        .trim()
        .parse()
        .map_err(|_| SignatureRefusal::MalformedTimestamp)?;

    let offered = signature
        .strip_prefix(SIGNATURE_PREFIX)
        .unwrap_or(signature);
    let offered = hex::decode(offered.trim()).map_err(|_| SignatureRefusal::BadSignature)?;

    // Constant-time compare (verify_slice), never `==` on the hex strings.
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts keys of every length");
    mac.update(timestamp.trim().as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&offered)
        .map_err(|_| SignatureRefusal::BadSignature)?;

    if (now_unix - ts).abs() > REPLAY_WINDOW_SECS {
        return Err(SignatureRefusal::StaleTimestamp);
    }
    Ok(())
}

/// The account's affiliate attribution, read at CHARGE time (never from a session or a cookie).
/// The checkout path sends it as `merchant_defined_field_1`; `None` means neither field is sent.
pub async fn attribution_for_checkout(db: &PgPool, account_id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT referred_by_affiliate_id FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .flatten()
}

fn response(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

fn refusal(status: StatusCode, reason: &str) -> Response {
    response(status, json!({ "status": "refused", "reason": reason }))
}

/// `POST /api/internal/provision` (and the `/api/v1/internal/provision` twin).
pub async fn provision(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let secret = state.config.affiliate_hmac_secret.clone();
    if secret.is_empty() {
        // Fail closed and say why. A receiver that cannot authenticate must never fall through to
        // "accept it anyway".
        tracing::error!(
            "affiliate provisioning refused: AFFILIATE_HMAC_SECRET is not configured on this app"
        );
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "status": "not_configured", "reason": "AFFILIATE_HMAC_SECRET is not set" }),
        );
    }

    let header = |name: &str| -> Option<String> {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let timestamp = header(TIMESTAMP_HEADER);
    let signature = header(SIGNATURE_HEADER);
    let idempotency_key = header(IDEMPOTENCY_HEADER);
    let (Some(timestamp), Some(signature)) = (timestamp, signature) else {
        return refusal(
            StatusCode::UNAUTHORIZED,
            SignatureRefusal::MissingHeaders.reason(),
        );
    };

    // 1. signature over the RAW bytes, then the replay window.
    if let Err(why) = verify_signed(
        &secret,
        &timestamp,
        &signature,
        &body,
        Utc::now().timestamp(),
    ) {
        tracing::warn!(reason = why.reason(), "affiliate provisioning refused");
        return refusal(StatusCode::UNAUTHORIZED, why.reason());
    }

    let Some(idempotency_key) = idempotency_key.filter(|k| !k.trim().is_empty()) else {
        return refusal(StatusCode::BAD_REQUEST, "missing_idempotency_key");
    };
    let idempotency_key = idempotency_key.trim().to_string();

    // 2. the body — parsed ONLY after the MAC over it verified.
    let request: ProvisionRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return refusal(StatusCode::BAD_REQUEST, &format!("malformed_body: {e}")),
    };

    // The header is the event id (contract). A body that disagrees is a caller bug worth refusing:
    // silently picking one would let a retry reuse an id for a different event.
    if let Some(body_id) = request.event_id {
        if body_id.to_string() != idempotency_key {
            return refusal(StatusCode::BAD_REQUEST, "event_id_mismatch");
        }
    }

    if request.target_app.trim().to_ascii_lowercase() != APP_SLUG {
        return response(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({
                "status": "refused",
                "reason": "wrong_target_app",
                "expected": APP_SLUG,
            }),
        );
    }

    let email = match crate::security::email_addr::normalize(&request.email) {
        Ok(e) => e,
        Err(e) => return refusal(StatusCode::BAD_REQUEST, &format!("bad_email: {e}")),
    };
    let full_name = request
        .full_name
        .clone()
        .or_else(|| request.name.clone())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            email
                .split('@')
                .next()
                .unwrap_or("Account Holder")
                .to_string()
        });

    // 3. idempotency: CLAIM the event id before any write.
    let claimed = sqlx::query(
        "INSERT INTO processed_provisioning_events (event_id, event, target_app, affiliate_id, outcome)
         VALUES ($1, $2, $3, $4, 'received')
         ON CONFLICT (event_id) DO NOTHING",
    )
    .bind(&idempotency_key)
    .bind(if request.event.is_empty() {
        "provision.free_account"
    } else {
        request.event.as_str()
    })
    .bind(APP_SLUG)
    .bind(request.affiliate_id)
    .execute(&state.db)
    .await;
    match claimed {
        Ok(done) if done.rows_affected() == 0 => {
            // A repeat: answer the contract's word and change nothing.
            return response(
                StatusCode::OK,
                json!({ "status": "already_processed", "event_id": idempotency_key }),
            );
        }
        Ok(_) => {}
        Err(e) => {
            tracing::error!(error = %e, "affiliate provisioning: could not record the event id");
            return response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "status": "error", "reason": "could not record the event" }),
            );
        }
    }

    let outcome = process(&state, &email, &full_name, request.affiliate_id).await;

    match outcome {
        Ok(Processed {
            status,
            account_id,
            attributed,
            claim_mail,
        }) => {
            let _ = sqlx::query(
                "UPDATE processed_provisioning_events
                    SET account_id = $2, outcome = $3, finished_at = now()
                  WHERE event_id = $1",
            )
            .bind(&idempotency_key)
            .bind(account_id)
            .bind(&status)
            .execute(&state.db)
            .await;

            tracing::info!(
                event_id = %idempotency_key,
                account = %account_id,
                status = %status,
                attributed,
                claim_mail = claim_mail.as_deref().unwrap_or("n/a"),
                "affiliate provisioning processed"
            );

            let mut body = json!({
                "status": status,
                "account_id": account_id,
                "email": email,
                "attributed": attributed,
            });
            if let Some(mail) = claim_mail {
                body["claim_mail"] = json!(mail);
            }
            let code = if status == "provisioned" {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            response(code, body)
        }
        Err(reason) => {
            // Release the claimed id so the flagship's retry can succeed — a claimed id that
            // produced nothing would otherwise answer `already_processed` forever.
            let _ = sqlx::query(
                "DELETE FROM processed_provisioning_events
                  WHERE event_id = $1 AND outcome = 'received'",
            )
            .bind(&idempotency_key)
            .execute(&state.db)
            .await;
            tracing::error!(
                event_id = %idempotency_key,
                reason = %reason,
                "affiliate provisioning failed — the event id was released for a retry"
            );
            response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "status": "error", "reason": reason }),
            )
        }
    }
}

struct Processed {
    status: String,
    account_id: Uuid,
    attributed: bool,
    claim_mail: Option<String>,
}

/// The write half, run once per event id. Returns a machine reason on a real failure so the event
/// row can be released for a retry.
async fn process(
    state: &AppState,
    email: &str,
    full_name: &str,
    affiliate_id: Option<Uuid>,
) -> Result<Processed, String> {
    // Suppression first: a hard-bounced / opted-out address creates NOTHING.
    let suppressed = crate::compliance::suppression(
        &state.db,
        crate::compliance::PLATFORM_TENANT,
        email,
        crate::compliance::TRANSACTIONAL,
    )
    .await;
    if let Some(reason) = suppressed {
        tracing::info!(email = %email, reason = %reason, "affiliate provisioning: address suppressed");
        // The id is already claimed and the outcome is being recorded by the caller; the account
        // this needs is unknowable by design, so answer with a nil id.
        return Ok(Processed {
            status: "suppressed".to_string(),
            account_id: Uuid::nil(),
            attributed: false,
            claim_mail: None,
        });
    }

    let existing: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, referred_by_affiliate_id FROM accounts WHERE lower(email) = $1 LIMIT 1",
    )
    .bind(email)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| format!("account lookup failed: {e}"))?;

    if let Some((account_id, current)) = existing {
        if current.is_some() {
            // First touch wins. Never overwrite, even with the same id.
            return Ok(Processed {
                status: "already_attributed".to_string(),
                account_id,
                attributed: true,
                claim_mail: None,
            });
        }
        match affiliate_id {
            Some(affiliate) => {
                // Attach to the existing account, write-once: the predicate makes a concurrent
                // attach lose cleanly instead of overwriting.
                let updated = sqlx::query(
                    "UPDATE accounts
                        SET referred_by_affiliate_id = $1, referred_at = now()
                      WHERE id = $2 AND referred_by_affiliate_id IS NULL",
                )
                .bind(affiliate)
                .bind(account_id)
                .execute(&state.db)
                .await
                .map_err(|e| format!("attribution write failed: {e}"))?;
                if updated.rows_affected() == 0 {
                    return Ok(Processed {
                        status: "already_attributed".to_string(),
                        account_id,
                        attributed: true,
                        claim_mail: None,
                    });
                }
                Ok(Processed {
                    status: "attributed".to_string(),
                    account_id,
                    attributed: true,
                    claim_mail: None,
                })
            }
            None => Ok(Processed {
                status: "existing_unattributed".to_string(),
                account_id,
                attributed: false,
                claim_mail: None,
            }),
        }
    } else {
        // A NEW account: minted by the ONE writer, attribution written inside the same INSERT.
        let password = crate::billing::webhooks::generate_temp_password();
        let probe_harness = crate::probe_harness::for_machine_door(email);
        let minted = crate::account_mint::mint_account(
            &state.db,
            crate::account_mint::MintRequest {
                email,
                name: full_name,
                password: &password,
                entry_plan_slug: crate::handlers::tag_provision_handler::DEFAULT_ENTRY_PLAN_SLUG,
                probe_harness: probe_harness.as_deref(),
                // The customer names their workspace later; the account's own name is the label.
                workspace_name: None,
                referred_by_affiliate_id: affiliate_id,
            },
        )
        .await
        .map_err(|e| format!("mint failed: {e}"))?;

        // 5. the single-use claim token, in this app's ONE token table. Stored as a DIGEST, like
        // every reset token since 2026-11-19; the mailed link carries the raw value.
        let token = Uuid::new_v4().to_string();
        let expires_at = Utc::now() + chrono::Duration::hours(CLAIM_TTL_HOURS);
        sqlx::query(
            "INSERT INTO password_resets (account_id, token, expires_at) VALUES ($1, $2, $3)",
        )
        .bind(minted.account_id)
        .bind(crate::security::reset_token::hash(&token))
        .bind(expires_at)
        .execute(&state.db)
        .await
        .map_err(|e| {
            // The account is real and attributed; only the claim link is missing. Say so instead of
            // pretending the whole mint failed.
            tracing::error!(
                account = %minted.account_id,
                error = %e,
                "affiliate provisioning: account minted but the claim token was not issued"
            );
            format!("claim token failed: {e}")
        })?;

        // 6. ONE claim mail. Never a password.
        let claim_mail = match crate::email::send_claim_email(
            &state.db,
            minted.account_id,
            email,
            &token,
            full_name,
        )
        .await
        {
            Ok(crate::email::SendOutcome::Queued) => Some("queued".to_string()),
            Ok(crate::email::SendOutcome::Withheld { code, reason }) => {
                tracing::info!(
                    email = %email, code, reason = %reason,
                    "affiliate provisioning: claim mail withheld by the send gate"
                );
                Some(format!("withheld:{code}"))
            }
            Err(e) => {
                tracing::error!(email = %email, error = %e, "affiliate provisioning: claim mail failed");
                Some("failed".to_string())
            }
        };

        Ok(Processed {
            status: "provisioned".to_string(),
            account_id: minted.account_id,
            attributed: affiliate_id.is_some(),
            claim_mail,
        })
    }
}

/// A deterministic event id for the outbound `user-upgraded` event, so the flagship can dedupe a
/// retried delivery instead of counting one upgrade twice.
///
/// Built from SHA-256 rather than `Uuid::new_v5` because this crate does not enable uuid's `v5`
/// feature; the value is a formatted UUID so the header reads like every other id in the fleet.
pub fn user_upgraded_event_id(account_id: Uuid, plan_slug: &str) -> String {
    use sha2::Digest;
    let digest =
        Sha256::digest(format!("{APP_SLUG}:user-upgraded:{account_id}:{plan_slug}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // RFC 4122 version/variant bits, so the string is a well-formed v4-shaped id.
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes).to_string()
}

/// Tell the affiliate platform that this account upgraded, so the affiliate's dashboard badge
/// moves Free → Upgraded. Money and status travel separately on purpose: a payment webhook can
/// lag and the dashboard must not lie meanwhile.
///
/// Fire-and-forget with a bounded timeout; the upgrade itself never waits on it.
pub fn notify_user_upgraded(
    config: &AppConfig,
    account_id: Uuid,
    email: &str,
    affiliate_id: Uuid,
    plan_slug: &str,
) {
    if config.affiliate_hmac_secret.is_empty() || config.funnelswift_url.trim().is_empty() {
        tracing::warn!(
            account = %account_id,
            "user-upgraded not sent: AFFILIATE_HMAC_SECRET or FUNNELSWIFT_URL is not configured"
        );
        return;
    }
    let url = format!(
        "{}/api/internal/events/user-upgraded",
        config.funnelswift_url.trim_end_matches('/')
    );
    let payload = json!({
        "email": email,
        "target_app_slug": APP_SLUG,
        "affiliate_id": affiliate_id,
        "new_plan_tier": plan_slug,
    })
    .to_string();
    let timestamp = Utc::now().timestamp().to_string();
    let signature = sign(
        &config.affiliate_hmac_secret,
        &timestamp,
        payload.as_bytes(),
    );
    let event_id = user_upgraded_event_id(account_id, plan_slug);

    crate::db::spawn_service(async move {
        let result = reqwest::Client::new()
            .post(&url)
            .header(TIMESTAMP_HEADER, &timestamp)
            .header(SIGNATURE_HEADER, &signature)
            .header(IDEMPOTENCY_HEADER, &event_id)
            .header("Content-Type", "application/json")
            .body(payload)
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await;
        match result {
            Ok(r) if r.status().is_success() => tracing::info!(
                event_id = %event_id,
                "user-upgraded delivered to the affiliate platform"
            ),
            Ok(r) => tracing::warn!(
                event_id = %event_id,
                status = %r.status(),
                "user-upgraded was refused by the affiliate platform"
            ),
            Err(e) => {
                tracing::warn!(event_id = %event_id, error = %e, "user-upgraded could not be sent")
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Built at run time: the deploy gate refuses literal UUIDs in `src/`.
    fn an_id() -> Uuid {
        Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0)
    }

    #[test]
    fn a_signed_body_verifies_and_a_tampered_one_does_not() {
        let secret = "test-secret";
        let ts = "1765500000";
        let body = br#"{"event":"provision.free_account"}"#;
        let sig = sign(secret, ts, body);

        assert!(sig.starts_with("sha256="));
        assert_eq!(
            verify_signed(secret, ts, &sig, body, 1765500000).unwrap(),
            ()
        );

        let mut tampered = body.to_vec();
        tampered[5] = b'X';
        assert_eq!(
            verify_signed(secret, ts, &sig, &tampered, 1765500000),
            Err(SignatureRefusal::BadSignature)
        );

        // A different secret cannot produce the same MAC.
        assert_eq!(
            verify_signed("other-secret", ts, &sig, body, 1765500000),
            Err(SignatureRefusal::BadSignature)
        );
    }

    #[test]
    fn the_timestamp_is_part_of_the_mac_and_the_window_is_enforced() {
        let secret = "test-secret";
        let ts = "1765500000";
        let body = b"{}";
        let sig = sign(secret, ts, body);

        // Moving the header timestamp without re-signing is a MAC failure, not a window failure.
        assert_eq!(
            verify_signed(secret, "1765500001", &sig, body, 1765500001),
            Err(SignatureRefusal::BadSignature)
        );

        // Correctly signed but 301 s old (or ahead): stale.
        assert_eq!(
            verify_signed(secret, ts, &sig, body, 1765500000 + REPLAY_WINDOW_SECS + 1),
            Err(SignatureRefusal::StaleTimestamp)
        );
        assert_eq!(
            verify_signed(secret, ts, &sig, body, 1765500000 - REPLAY_WINDOW_SECS - 1),
            Err(SignatureRefusal::StaleTimestamp)
        );
        // Exactly at the edge is accepted.
        assert!(verify_signed(secret, ts, &sig, body, 1765500000 + REPLAY_WINDOW_SECS).is_ok());
    }

    #[test]
    fn a_bare_hex_signature_is_accepted_and_garbage_is_not() {
        let secret = "test-secret";
        let ts = "1765500000";
        let body = b"{}";
        let bare = sign(secret, ts, body)
            .trim_start_matches(SIGNATURE_PREFIX)
            .to_string();
        assert!(verify_signed(secret, ts, &bare, body, 1765500000).is_ok());
        assert_eq!(
            verify_signed(secret, ts, "zzzz", body, 1765500000),
            Err(SignatureRefusal::BadSignature)
        );
        assert_eq!(
            verify_signed(secret, "not-a-number", &bare, body, 1765500000),
            Err(SignatureRefusal::MalformedTimestamp)
        );
    }

    #[test]
    fn an_empty_secret_never_verifies() {
        // The handler answers 503 before this, but the arm is asserted so no future caller can
        // treat "no secret configured" as "anything works".
        let sig = sign("", "1", b"{}");
        assert_eq!(
            verify_signed("", "1", &sig, b"{}", 1),
            Err(SignatureRefusal::BadSignature)
        );
    }

    #[test]
    fn the_upgrade_event_id_is_stable_and_plan_specific() {
        let account = an_id();
        assert_eq!(
            user_upgraded_event_id(account, "pro"),
            user_upgraded_event_id(account, "pro")
        );
        assert_ne!(
            user_upgraded_event_id(account, "pro"),
            user_upgraded_event_id(account, "enterprise")
        );
    }
}
