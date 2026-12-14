//! `POST /api/internal/provision` — the FunnelSwift affiliate provisioning receiver, and the
//! upgrade event that pays a commission (kanban t_0349df76).
//!
//! Target-side half of the affiliate blueprint, exactly as
//! `/opt/swift/docs/affiliate-target-app-integration-20261211.md` specifies it:
//!
//! 1. **One column, one write.** `accounts.referred_by_affiliate_id` + `referred_at`, written at
//!    ACCOUNT CREATION and never overwritten (`WHERE referred_by_affiliate_id IS NULL`). First
//!    attribution wins — that is the promise made to the affiliate.
//! 2. **A signed provisioning call.** The HMAC is verified over the RAW BYTES, before anything is
//!    parsed, so a caller that cannot sign cannot make this handler read a single field. An install
//!    with no secret configured refuses every call (fail closed) instead of minting an
//!    unauthenticated account. `event_id` claims a row in `provision_events` (PRIMARY KEY), so a
//!    replayed delivery answers with the account it already created and never mints a second one.
//! 3. **An upgrade event back to the flagship**, sent from the PAYMENT WEBHOOK (money arrived), not
//!    from the checkout handler. The `event_id` is DERIVED from the provider's own session id, so a
//!    re-delivered webhook sends the same id and FunnelSwift records one upgrade, not two.
//!
//! WHY THE COLUMN IS ON `accounts`, NOT `users` (spec says `users`)
//!   In this app one `accounts` row IS the login identity and its own tenant (`tenant_id = self`),
//!   written by the ONE mint in [`crate::account_mint`]. `users` is the membership table — several
//!   users per tenant — so a per-user column would lose the referrer the moment a teammate is
//!   invited, while the upgrade that pays the commission belongs to the account. Same decision, and
//!   same reason, as WorkflowSwift's receiver.
//!
//! WHY AN EXISTING, UNATTRIBUTED ACCOUNT IS *NOT* ATTRIBUTED HERE
//!   The spec's "No id, no attribution" section is explicit: *"A later affiliate link cannot claim
//!   an existing unattributed account. First touch wins and an unattributed account has had its
//!   first touch: it stays unattributed. Otherwise every affiliate could re-claim the whole customer
//!   list on day one."* So attribution is written at CREATION only. (An older draft contract said
//!   "existing account, no attribution -> attach it"; the newer dated decision above supersedes it.)
//!
//! WHY THIS DOOR SITS OUTSIDE `/api/v1`
//!   The app's session/API-key boundary governs `/api/v1`. This receiver's credential is an HMAC
//!   shared with the flagship, not a session and not the shared `x-internal-key`, and it is judged
//!   here, on the raw bytes, before parsing.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;

/// This app's slug in the flagship's product vocabulary (also `merchant_defined_field_2`).
pub const APP_SLUG: &str = "incentiveswift";

/// A `X-Timestamp` more than five minutes from now is refused: a captured body cannot be replayed
/// later even if an intermediary leaks both headers.
const REPLAY_WINDOW_SECS: i64 = 300;

/// The only provisioning event this receiver acts on. Absent is accepted (older senders).
const EVENT_FREE_ACCOUNT: &str = "provision.free_account";

/// Length-independent compare, so a wrong MAC cannot be discovered one byte at a time.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= (x ^ y) as usize;
    }
    diff == 0
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// Verify `sha256=<hex HMAC-SHA256(message)>`, compared in constant time.
///
/// Two shapes are accepted because the fleet already ships both, and refusing one would refuse a
/// real sender:
/// * `timestamp = Some(ts)` — message is `ts "." body` (the `X-Timestamp` + `X-Signature` scheme
///   ADASwift and MissedCall receive; the timestamp is inside the MAC so a fresh stamp cannot
///   revive a captured body);
/// * `timestamp = None` — message is `body` alone (the spec's `X-Event-Signature` header).
fn signature_ok(secret: &str, timestamp: Option<&str>, body: &[u8], presented: &str) -> bool {
    let presented = presented.trim();
    let hex_part = presented.strip_prefix("sha256=").unwrap_or(presented);
    let Ok(presented_bytes) = hex::decode(hex_part) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    if let Some(ts) = timestamp {
        mac.update(ts.as_bytes());
        mac.update(b".");
    }
    mac.update(body);
    ct_eq(&presented_bytes, &mac.finalize().into_bytes())
}

/// Sign one body the way this receiver expects — used by the outbound upgrade event and by the
/// proof harness. `(X-Timestamp, X-Signature)`; `None` when the secret is unusable.
pub fn sign(secret: &str, body: &[u8]) -> Option<(String, String)> {
    let timestamp = chrono::Utc::now().timestamp().to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body);
    Some((
        timestamp,
        format!("sha256={}", hex::encode(mac.finalize().into_bytes())),
    ))
}

/// A UUID DERIVED from a string: same input, same id, forever.
///
/// The webhook's `event_id` must be stable across deliveries, and this is what makes "one upgrade
/// recorded" provable instead of hoped for. Shaped as a well-formed version-4 UUID so every column
/// and every JSON consumer accepts it (`uuid`'s v5 feature is not enabled in this tree).
pub fn stable_event_id(scope: &str) -> Uuid {
    let digest = Sha256::digest(scope.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// The shared secret, or an empty string when this install has none (fail closed).
///
/// `AFFILIATE_HMAC_SECRET` in the environment wins; otherwise the operator's own value in
/// `admin_settings` (key `affiliate_hmac_secret`) is used. Two sources on purpose: the env file is
/// root-only and needs a container recreate to rotate, while the settings row rotates with an
/// UPDATE. BOTH empty means this install cannot verify anybody, so every call is refused.
pub async fn shared_secret(db: &PgPool) -> String {
    if let Ok(v) = std::env::var("AFFILIATE_HMAC_SECRET") {
        let v = v.trim();
        if !v.is_empty() {
            return v.to_string();
        }
    }
    sqlx::query_scalar::<_, String>(
        "SELECT value #>> '{}' FROM admin_settings WHERE key = 'affiliate_hmac_secret'",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .map(|v| v.trim().to_string())
    .unwrap_or_default()
}

/// Is this address suppressed (hard bounce / complaint / a full opt-out)? A suppressed address
/// mints nothing: the claim mail could never arrive, and the account would be an orphan.
async fn suppressed(db: &PgPool, email: &str) -> Result<bool, AppError> {
    let found: Option<(i32,)> = sqlx::query_as(
        r#"SELECT 1
             FROM email_suppressions
            WHERE lower(address) = $1
              AND (
                    reason IN ('hard_bounce', 'complaint', 'manual')
                 OR (reason = 'unsubscribed' AND mail_class = 'all')
              )
            LIMIT 1"#,
    )
    .bind(email)
    .fetch_optional(db)
    .await?;
    Ok(found.is_some())
}

/// The entry tier this receiver seats a provisioned account on — the operator's own setting, in
/// THIS app (a sibling's plan name cannot resolve here). Default `free`.
async fn entry_plan_slug(db: &PgPool) -> String {
    sqlx::query_scalar::<_, String>(
        "SELECT value #>> '{}' FROM admin_settings WHERE key = 'provision_entry_plan_slug'",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| "free".to_string())
}

/// Drop an idempotency claim so a caller's retry can try again.
///
/// The claim row is committed before the account writer runs (that writer owns its own transaction
/// and cannot be nested), so a failure afterwards must not leave an event id marked done with no
/// account behind it — that would make every retry answer `already_processed` forever.
async fn release_claim(db: &PgPool, event_id: Uuid) {
    if let Err(e) = sqlx::query("DELETE FROM provision_events WHERE event_id = $1")
        .bind(event_id)
        .execute(db)
        .await
    {
        tracing::error!(
            event = "affiliate_provision_claim_release_failed",
            %event_id,
            error = ?e,
            "the event id stays claimed; a retry will answer already_processed"
        );
    }
}

#[derive(Debug, Deserialize)]
struct ProvisionBody {
    /// The flagship's event id. The `Idempotency-Key` header is preferred, this is the fallback.
    #[serde(default)]
    event_id: Option<String>,
    /// `provision.free_account` — the only handled event; absent is accepted (older senders).
    #[serde(default)]
    event: Option<String>,
    email: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    workspace_name: Option<String>,
    /// The affiliate this customer came from. Sent as a string so `null`/`""` mean "organic"
    /// without failing the whole body on a parse error.
    #[serde(default)]
    affiliate_id: Option<String>,
    /// Routing guards. A call meant for a sibling app must never mint an account here.
    #[serde(default)]
    product_slug: Option<String>,
    #[serde(default)]
    target_app: Option<String>,
    #[serde(default)]
    occurred_at: Option<String>,
}

/// `POST /api/internal/provision`.
///
/// Answers: 201 `provisioned` · 200 `already_processed` | `already_exists` | `already_attributed` |
/// `suppressed` · 401 bad/stale/missing credential · 422 unusable body/address/plan ·
/// 503 secret not configured on this install.
pub async fn handle_provision(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, AppError> {
    // ── 1. The credential, fail closed, BEFORE parsing anything ────────────────────────────────
    let secret = shared_secret(&state.db).await;
    if secret.is_empty() {
        tracing::error!(
            event = "affiliate_provision_refused",
            reason = "secret_not_configured",
            "AFFILIATE_HMAC_SECRET is unset: refusing every provisioning call"
        );
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "refused",
                "reason": "receiver_not_configured",
                "message": "This install has no affiliate provisioning secret configured, so nothing was created.",
            })),
        )
            .into_response());
    }

    // Two accepted shapes: the spec's body-only `X-Event-Signature`, and the fleet's
    // `X-Timestamp` + `X-Signature` over `timestamp.body`.
    let event_signature = header(&headers, "x-event-signature").map(str::to_string);
    let signed = if let Some(sig) = event_signature {
        if !signature_ok(&secret, None, &body, &sig) {
            tracing::warn!(
                event = "affiliate_provision_refused",
                reason = "bad_signature"
            );
            return Err(AppError::Unauthorized("signature mismatch".into()));
        }
        true
    } else {
        let timestamp = match header(&headers, "x-timestamp") {
            Some(v) => v.trim().to_string(),
            None => {
                tracing::warn!(
                    event = "affiliate_provision_refused",
                    reason = "missing_credential_headers"
                );
                return Err(AppError::Unauthorized(
                    "missing X-Event-Signature (or X-Timestamp + X-Signature)".into(),
                ));
            }
        };
        let presented = match header(&headers, "x-signature") {
            Some(v) => v.to_string(),
            None => {
                tracing::warn!(
                    event = "affiliate_provision_refused",
                    reason = "missing_signature"
                );
                return Err(AppError::Unauthorized("missing X-Signature".into()));
            }
        };
        let Ok(sent_at) = timestamp.parse::<i64>() else {
            tracing::warn!(
                event = "affiliate_provision_refused",
                reason = "unparseable_timestamp"
            );
            return Err(AppError::Unauthorized(
                "X-Timestamp is not unix seconds".into(),
            ));
        };
        let skew = chrono::Utc::now().timestamp() - sent_at;
        if skew.abs() > REPLAY_WINDOW_SECS {
            tracing::warn!(
                event = "affiliate_provision_refused",
                reason = "stale_timestamp",
                skew_seconds = skew
            );
            return Err(AppError::Unauthorized(
                "X-Timestamp is outside the 300 s replay window".into(),
            ));
        }
        if !signature_ok(&secret, Some(&timestamp), &body, &presented) {
            tracing::warn!(
                event = "affiliate_provision_refused",
                reason = "bad_signature"
            );
            return Err(AppError::Unauthorized("signature mismatch".into()));
        }
        true
    };
    debug_assert!(signed);

    // ── 2. Parse only now that the bytes are proven to be the sender's ─────────────────────────
    let req: ProvisionBody = serde_json::from_slice(&body)
        .map_err(|e| AppError::Validation(format!("invalid provisioning body: {e}")))?;

    if let Some(event) = req.event.as_deref() {
        if event != EVENT_FREE_ACCOUNT {
            return Err(AppError::Validation(format!(
                "event '{event}' is not handled by this receiver (only '{EVENT_FREE_ACCOUNT}')"
            )));
        }
    }

    for target in [req.product_slug.as_deref(), req.target_app.as_deref()]
        .into_iter()
        .flatten()
    {
        let target = target.trim().to_ascii_lowercase();
        if !target.is_empty() && target != APP_SLUG && target != "incentive" {
            return Err(AppError::Validation(format!(
                "product '{target}' is not this app ({APP_SLUG}) — nothing was created"
            )));
        }
    }

    // The affiliate id: absent, `null` and `""` all mean "organic" (no attribution, no commission).
    let affiliate_id: Option<Uuid> = match req
        .affiliate_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        None => None,
        Some(raw) => Some(Uuid::parse_str(raw).map_err(|_| {
            AppError::Validation(format!(
                "affiliate_id '{raw}' is not a UUID — nothing was created"
            ))
        })?),
    };

    let event_id_raw = header(&headers, "idempotency-key")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| req.event_id.clone())
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            AppError::BadRequest(
                "missing Idempotency-Key header (the event id) — refusing to mint without one"
                    .to_string(),
            )
        })?;
    let event_id = Uuid::parse_str(event_id_raw.trim()).map_err(|_| {
        AppError::Validation(format!(
            "event_id '{event_id_raw}' is not a UUID — refusing to mint without a usable id"
        ))
    })?;

    // ── 3. The address ─────────────────────────────────────────────────────────────────────────
    let email = crate::security::email_addr::normalize(&req.email).map_err(AppError::Validation)?;
    let harness = crate::probe_harness::from_headers(&headers)
        .or_else(|| crate::probe_harness::for_machine_door(&email));
    if harness.is_none() && crate::security::email_addr::is_reserved_address(&email) {
        return Err(AppError::Validation(format!(
            "email '{email}' can never receive credentials — refusing to mint an account on it"
        )));
    }

    let name = req
        .full_name
        .as_deref()
        .or(req.name.as_deref())
        .unwrap_or("")
        .trim()
        .to_string();
    let name = if name.is_empty() {
        email
            .split('@')
            .next()
            .unwrap_or("Account Holder")
            .to_string()
    } else {
        name
    };
    let workspace_name = req
        .workspace_name
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);

    // ── 4. Suppression: an address that hard-bounced or complained mints nothing ───────────────
    if suppressed(&state.db, &email).await? {
        tracing::info!(
            event = "affiliate_provision_suppressed",
            %event_id,
            "address is suppressed: no account created"
        );
        return Ok((StatusCode::OK, Json(json!({ "status": "suppressed" }))).into_response());
    }

    // ── 5. The free tier, resolved IN THIS APP (a sibling's plan name cannot resolve here) ─────
    let plan_slug = entry_plan_slug(&state.db).await;
    if crate::account_mint::entry_tier_id(&state.db, &plan_slug)
        .await?
        .is_none()
    {
        return Err(AppError::Validation(format!(
            "no free plan '{plan_slug}' is configured in this app (a `plan_tiers` row with that \
             slug, is_active = true and price_monthly = 0 is required), so nothing was created"
        )));
    }

    // ── 6. Claim the event id. The primary key IS the idempotency guard. ───────────────────────
    let claimed: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO provision_events (event_id, email, affiliate_id, status) \
         VALUES ($1, $2, $3, 'processing') \
         ON CONFLICT (event_id) DO NOTHING \
         RETURNING event_id",
    )
    .bind(event_id)
    .bind(&email)
    .bind(affiliate_id)
    .fetch_optional(&state.db)
    .await?;

    if claimed.is_none() {
        // The same event id was applied before: answer with the SAME account and `created:false`.
        let prior: Option<(Option<Uuid>, Option<String>)> =
            sqlx::query_as("SELECT account_id, status FROM provision_events WHERE event_id = $1")
                .bind(event_id)
                .fetch_optional(&state.db)
                .await?;
        let (account_id, status) = prior.unwrap_or((None, None));
        tracing::info!(
            event = "affiliate_provision_already_processed",
            %event_id,
            status = status.as_deref().unwrap_or("-"),
            "the same event id was already applied; nothing changed"
        );
        return Ok((
            StatusCode::OK,
            Json(json!({
                "status": "already_processed",
                "previous_status": status,
                "account_id": account_id.map(|a| a.to_string()),
                "created": false,
            })),
        )
            .into_response());
    }

    // ── 7a. Does this address already hold a login? One address = one account, forever. ───────
    let existing: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, referred_by_affiliate_id FROM accounts WHERE lower(email) = $1 LIMIT 1",
    )
    .bind(&email)
    .fetch_optional(&state.db)
    .await?;

    if let Some((account_id, current)) = existing {
        // FIRST TOUCH WINS, and an account that already existed has had its first touch. A
        // provision call arriving later attaches NOTHING (see the module doc): otherwise every
        // affiliate could re-claim the whole customer list on day one.
        let status = if current.is_some() {
            "already_attributed"
        } else {
            "already_exists"
        };
        sqlx::query(
            "UPDATE provision_events SET status = $1, account_id = $2, updated_at = now() \
              WHERE event_id = $3",
        )
        .bind(status)
        .bind(account_id)
        .bind(event_id)
        .execute(&state.db)
        .await?;
        tracing::info!(
            event = "affiliate_provision_existing",
            %event_id,
            status,
            %account_id,
            "address already has an account; no attribution written"
        );
        return Ok((
            StatusCode::OK,
            Json(json!({
                "status": status,
                "account_id": account_id.to_string(),
                "created": false,
            })),
        )
            .into_response());
    }

    // ── 7b. A new account, minted by the app's ONE writer (plan defaults, workspace, API key and
    //        the purchase PIN all behave exactly as the public signup's do) ────────────────────
    let password = crate::billing::webhooks::generate_temp_password();
    let minted = match crate::account_mint::mint_account(
        &state.db,
        crate::account_mint::MintRequest {
            email: &email,
            name: &name,
            password: &password,
            entry_plan_slug: &plan_slug,
            probe_harness: harness.as_deref(),
            workspace_name: workspace_name.as_deref(),
        },
    )
    .await
    {
        Ok(m) => m,
        Err(e) => {
            // Nothing was written by the mint itself (it is one transaction), but the claim row is
            // ours to undo so the caller's retry is not refused as a duplicate.
            release_claim(&state.db, event_id).await;
            return Err(e);
        }
    };
    let account_id = minted.account_id;

    // ── 7c. Attribution — written ONCE, at creation, guarded so a concurrent writer cannot be
    //        overwritten (the guard IS the promise) ────────────────────────────────────────────
    let outcome = async {
        let mut tx = state.db.begin().await?;

        if let Some(affiliate_id) = affiliate_id {
            sqlx::query(
                "UPDATE accounts SET referred_by_affiliate_id = $1, referred_at = now(), \
                  updated_at = now() \
                  WHERE id = $2 AND referred_by_affiliate_id IS NULL",
            )
            .bind(affiliate_id)
            .bind(account_id)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "UPDATE provision_events SET status = 'provisioned', account_id = $1, updated_at = now() \
              WHERE event_id = $2",
        )
        .bind(account_id)
        .bind(event_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok::<(), AppError>(())
    }
    .await;

    if let Err(e) = outcome {
        // The account exists but its attribution/ledger did not commit. Release the claim so the
        // caller's retry can finish it; the existing-account arm above then answers `already_exists`
        // (the account is real, and its first touch has happened).
        release_claim(&state.db, event_id).await;
        tracing::error!(
            event = "affiliate_provision_incomplete",
            %event_id,
            %account_id,
            error = ?e,
            "account minted but attribution/ledger did not commit; event released for retry"
        );
        return Err(e);
    }

    tracing::info!(
        event = "affiliate_provision_created",
        %event_id,
        %account_id,
        plan = %plan_slug,
        affiliate = affiliate_id.map(|a| a.to_string()).unwrap_or_else(|| "-".into()),
        product = req.product_slug.as_deref().unwrap_or("-"),
        occurred_at = req.occurred_at.as_deref().unwrap_or("-"),
        "affiliate_provision: minted an attributed free account"
    );

    // ── 7d. The way in: ONE single-use setup token and ONE claim mail — never a password ───────
    //        The generated password above stays in the database and is mailed to nobody. The
    //        customer chooses their own through the app's one token table and the same form the
    //        reset door uses, so a forwarded or archived mail cannot sign anybody in.
    //        Awaited (not spawned) so the send is ATTEMPTED before the response; a failure is
    //        logged, never fatal — the account and its token are already committed.
    let claim_sent = mint_claim_and_mail(&state.db, account_id, &email, &name).await;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "status": "provisioned",
            "account_id": account_id.to_string(),
            "plan_slug": plan_slug,
            "login_email": email,
            "created": true,
            "claim_email_sent": claim_sent,
        })),
    )
        .into_response())
}

/// Mint the account's SINGLE-USE setup token and mail the claim link.
///
/// Reuses `password_resets` — this app's one invite/reset token table — with the token stored as
/// its SHA-256 digest (`security::reset_token::hash`), the raw value only in the mail. Any link the
/// customer may still be holding is retired first, so exactly one claim link is live at a time and
/// the reset door and the claim door cannot hand out two competing links.
///
/// Returns whether the mail was accepted by the sender. `false` covers both "the address is
/// undeliverable" (the app withholds the send on purpose and records why in the Email panel) and
/// a send failure; in both cases the account and the token exist and the caller can retry with the
/// same event id only through a fresh provisioning event — never a second account.
async fn mint_claim_and_mail(db: &PgPool, account_id: Uuid, email: &str, name: &str) -> bool {
    let token = Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now() + chrono::Duration::days(7);

    if let Err(e) = sqlx::query(
        "UPDATE password_resets SET used = true, used_at = now() \
          WHERE account_id = $1 AND used = false",
    )
    .bind(account_id)
    .execute(db)
    .await
    {
        tracing::warn!(%account_id, error = ?e, "could not retire the account's older claim link");
    }

    if let Err(e) = sqlx::query(
        "INSERT INTO password_resets (account_id, token, expires_at) VALUES ($1, $2, $3)",
    )
    .bind(account_id)
    .bind(crate::security::reset_token::hash(&token))
    .bind(expires_at)
    .execute(db)
    .await
    {
        tracing::error!(
            %account_id,
            error = ?e,
            "claim token could not be written — the account exists but no claim mail can be sent"
        );
        return false;
    }

    // Decided BEFORE the attempt: a deliberately-withheld message reports `Ok(())`, so reading the
    // flag afterwards would claim a mail left that never did.
    let withheld = crate::email::recipient_is_undeliverable(email);
    match crate::email::send_claim_email(db, account_id, email, name, &token).await {
        Ok(()) if withheld => {
            tracing::info!(
                event = "affiliate_provision_claim_withheld",
                %account_id,
                "claim mail withheld: the address can never receive mail"
            );
            false
        }
        Ok(()) => true,
        Err(e) => {
            tracing::error!(
                event = "affiliate_provision_claim_failed",
                %account_id,
                error = %e,
                "claim mail failed — the account exists and its claim link is live in password_resets"
            );
            false
        }
    }
}

/// The attribution a charge must carry, read from the ACCOUNT at charge time (spec §4).
///
/// `(merchant_defined_field_1, merchant_defined_field_2)` = `(affiliate id, app slug)`, or `None`
/// when the account is unattributed. The caller sends NEITHER field when this is `None` — an empty
/// string is a value to some gateways, and a blank merchant reference reads as a real one.
pub async fn attribution_for_checkout(
    db: &PgPool,
    account_id: Uuid,
) -> Result<Option<(String, String)>, AppError> {
    let row: Option<(Option<Uuid>,)> =
        sqlx::query_as("SELECT referred_by_affiliate_id FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(db)
            .await?;
    Ok(row
        .and_then(|(v,)| v)
        .map(|affiliate| (affiliate.to_string(), APP_SLUG.to_string())))
}

/// Tell FunnelSwift the person PAID, so the affiliate's commission is recorded and their dashboard
/// badge flips (spec §3 + kanban t_0349df76).
///
/// Called from the PAYMENT WEBHOOK (`billing::webhooks::grant_plan_session`), never from the
/// checkout handler: the money has to have arrived. `provider_ref` is the provider's own session /
/// payment id and the `event_id` is DERIVED from it, so a re-delivered webhook produces the same id
/// and the flagship records one upgrade, not two.
///
/// TWO EVENTS, TWO CREDENTIALS, TWO ENDPOINTS — the flagship splits them on purpose:
/// * STATUS (`POST /api/internal/events/user-upgraded`, HMAC `sha256=<hex>` over `timestamp.body`)
///   carries EXACTLY the four fields the receiver reads — `{email, target_app_slug, affiliate_id,
///   new_plan_tier}` — and flips the affiliate dashboard badge.
/// * MONEY (`POST /api/v1/internal/affiliate/upgrade-event`, `x-internal-key`) credits the
///   commission ledger, with `event_id` as the idempotency key.
///
/// No attribution on the account => no event, and therefore no commission row anywhere. A flagship
/// that is down must never fail the customer's upgrade, so every failure is logged and returns.
pub async fn notify_user_upgraded(
    state: &AppState,
    account_id: Uuid,
    plan_slug: &str,
    amount_cents: i64,
    provider: &str,
    provider_ref: &str,
) {
    let attribution = match attribution_for_checkout(&state.db, account_id).await {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(event = "affiliate_user_upgraded_lookup_failed", %account_id, error = ?e);
            return;
        }
    };
    let Some((affiliate, _slug)) = attribution else {
        return; // Unattributed account: no id, no attribution, no commission.
    };

    let email: Option<String> = sqlx::query_scalar("SELECT email FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
    let Some(email) = email else {
        tracing::warn!(event = "affiliate_user_upgraded_no_email", %account_id);
        return;
    };
    let email = email.as_str();

    // The plan NAME the flagship's product resolver matches on (`slug` is for the badge flip).
    let plan_name: String = sqlx::query_scalar("SELECT name FROM plan_tiers WHERE slug = $1")
        .bind(plan_slug)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| plan_slug.to_string());

    let funnelswift_url = state
        .config
        .funnelswift_url
        .trim_end_matches('/')
        .to_string();
    if funnelswift_url.is_empty() {
        tracing::warn!(
            event = "affiliate_user_upgraded_skipped",
            reason = "funnelswift_url_unset",
            "FUNNELSWIFT_URL is unset; FunnelSwift cannot be reached"
        );
        return;
    }

    // ── STATUS: the badge flip, signed with the SAME secret the provisioning door shares ────────
    let secret = shared_secret(&state.db).await;
    if secret.is_empty() {
        tracing::warn!(
            event = "affiliate_user_upgraded_skipped",
            reason = "secret_not_configured",
            "AFFILIATE_HMAC_SECRET is unset; FunnelSwift could not verify the status event"
        );
    } else {
        let body = json!({
            "email": email,
            "target_app_slug": APP_SLUG,
            "affiliate_id": affiliate,
            "new_plan_tier": plan_slug,
        })
        .to_string();
        match sign(&secret, body.as_bytes()) {
            Some((timestamp, signature)) => {
                let url = format!("{funnelswift_url}/api/internal/events/user-upgraded");
                match state
                    .http_client
                    .post(&url)
                    .header("Content-Type", "application/json")
                    .header("X-Timestamp", &timestamp)
                    .header("X-Signature", &signature)
                    .body(body)
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => tracing::info!(
                        event = "affiliate_user_upgraded_status_sent",
                        %account_id,
                        plan = %plan_slug,
                        status = resp.status().as_u16()
                    ),
                    Ok(resp) => tracing::warn!(
                        event = "affiliate_user_upgraded_status_refused",
                        %account_id,
                        status = resp.status().as_u16(),
                        "FunnelSwift refused the status event"
                    ),
                    Err(e) => tracing::warn!(
                        event = "affiliate_user_upgraded_status_unreachable",
                        %account_id,
                        error = ?e,
                        "FunnelSwift could not be reached for the status event"
                    ),
                }
            }
            None => tracing::warn!(
                event = "affiliate_user_upgraded_skipped",
                reason = "signing_failed"
            ),
        }
    }

    // ── MONEY: the commission, keyed with the fleet's shared internal sync key ──────────────────
    let internal_key = state.config.internal_sync_key.clone();
    if internal_key.is_empty() {
        tracing::warn!(
            event = "affiliate_user_upgraded_skipped",
            reason = "internal_sync_key_unset",
            "INTERNAL_SYNC_KEY is unset; FunnelSwift could not verify the money event"
        );
    } else {
        let event_id = stable_event_id(&format!(
            "{APP_SLUG}:user-upgraded:{provider}:{provider_ref}"
        ));
        let body = json!({
            "source_app": APP_SLUG,
            "email": email,
            "plan_name": plan_name,
            "plan_price": (amount_cents as f64) / 100.0,
            "event_id": event_id.to_string(),
        });
        let url = format!("{funnelswift_url}/api/v1/internal/affiliate/upgrade-event");
        match state
            .http_client
            .post(&url)
            .header("x-internal-key", &internal_key)
            .json(&body)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => tracing::info!(
                event = "affiliate_user_upgraded_money_sent",
                %account_id,
                %event_id,
                plan = %plan_slug,
                status = resp.status().as_u16()
            ),
            Ok(resp) => tracing::warn!(
                event = "affiliate_user_upgraded_money_refused",
                %account_id,
                %event_id,
                status = resp.status().as_u16(),
                "FunnelSwift refused the money event"
            ),
            Err(e) => tracing::warn!(
                event = "affiliate_user_upgraded_money_unreachable",
                %account_id,
                %event_id,
                error = ?e,
                "FunnelSwift could not be reached for the money event"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(secret: &str, ts: Option<&str>, body: &[u8]) -> String {
        let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        if let Some(ts) = ts {
            m.update(ts.as_bytes());
            m.update(b".");
        }
        m.update(body);
        format!("sha256={}", hex::encode(m.finalize().into_bytes()))
    }

    #[test]
    fn signature_accepts_the_sender_and_refuses_a_changed_body() {
        let body = br#"{"email":"a@b.co"}"#;
        let good = mac("s3cret", Some("1700000000"), body);
        assert!(signature_ok("s3cret", Some("1700000000"), body, &good));
        assert!(signature_ok(
            "s3cret",
            Some("1700000000"),
            body,
            good.trim_start_matches("sha256=")
        ));
        assert!(!signature_ok(
            "s3cret",
            Some("1700000000"),
            br#"{"email":"x@b.co"}"#,
            &good
        ));
        assert!(!signature_ok("other", Some("1700000000"), body, &good));
        assert!(!signature_ok("s3cret", Some("1700000001"), body, &good));
        assert!(!signature_ok(
            "s3cret",
            Some("1700000000"),
            body,
            "sha256=zz"
        ));
        assert!(!signature_ok("s3cret", Some("1700000000"), body, ""));
    }

    #[test]
    fn body_only_signature_scheme_round_trips() {
        let body = br#"{"event_id":"x"}"#;
        let sig = mac("k", None, body);
        assert!(signature_ok("k", None, body, &sig));
        // A timestamp-signed MAC must NOT pass the body-only scheme (the dot is in the message).
        assert!(!signature_ok("k", None, body, &mac("k", Some("1"), body)));
    }

    #[test]
    fn sign_round_trips_through_the_verifier() {
        let body = br#"{"a":1}"#;
        let (ts, sig) = sign("k", body).expect("sign");
        assert!(signature_ok("k", Some(&ts), body, &sig));
    }

    #[test]
    fn stable_event_id_is_stable_and_well_formed() {
        let a = stable_event_id("incentiveswift:user-upgraded:stripe:cs_test_1");
        let b = stable_event_id("incentiveswift:user-upgraded:stripe:cs_test_1");
        let c = stable_event_id("incentiveswift:user-upgraded:stripe:cs_test_2");
        assert_eq!(a, b, "same provider ref must produce the same event id");
        assert_ne!(a, c, "a different purchase must produce a different id");
        let text = a.to_string();
        assert_eq!(text.len(), 36);
        assert_eq!(&text[14..15], "4", "must be a well-formed v4-shaped UUID");
    }
}
