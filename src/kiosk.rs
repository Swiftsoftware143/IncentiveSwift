//! Kiosk surface — a tablet in a shop plays ONE campaign (kanban t_3afd8d6a).
//!
//! # What this is, and what it deliberately is not
//!
//! David's product: a restaurant, dealership or estate office puts a tablet on the counter. The
//! customer plays on the BUSINESS'S device, so the experience, the address and the security model
//! are all different from a link on someone's phone. It is NOT a second engine and NOT a native
//! app: it is this app's own campaign, served at `/surface/<campaign-path>` on the workspace's
//! address — the canonical tablet address — with `/s/<campaign-path>` keeping the same shell,
//! played through the SAME public submission doors a phone uses (so a kiosk entry is the same row,
//! tagged the same way, delivered to the same CRM), plus a pairing ceremony so the tablet carries
//! no shared credential.
//!
//! # Pairing (never an account key on a tablet)
//!
//! 1. the tablet mints its OWN random token and keeps it (localStorage); it sends only
//!    `sha256(token)` to `POST /api/v1/kiosk/register`;
//! 2. the server answers a 6-character code and the tablet shows it, big, with "ask staff";
//! 3. the owner types the code in the console against a campaign (`POST /api/v1/kiosk/claim`);
//! 4. the tablet's next `GET /api/v1/kiosk/config` carries the campaign and turns it on.
//!
//! The server stores a hash, so a kiosk credential cannot be read back out of the database — the
//! Devices screen shows a hint and can revoke, never reveal.
//!
//! # What a kiosk submission carries
//!
//! `X-Kiosk-Token` (the device) and `X-Client-Ref` (the per-play idempotency key). [`guard`] wraps
//! every public submission door, so ONE implementation:
//!
//! * refuses a revoked/unpaired tablet and a paused or tablet-disabled campaign at the door;
//! * replays a queued submission's stored answer instead of writing a second entry (the offline
//!   queue in `www-app/play.html` retries with the SAME client reference);
//! * records the play in `kiosk_submissions`, which is what the Devices screen counts.
//!
//! A phone player sends neither header and passes straight through — the wrapper must never change
//! what an ordinary visit does.

use axum::{
    body::{to_bytes, Body},
    extract::{Path, Request, State},
    handler::Handler,
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{Html, IntoResponse, Response},
    routing::MethodRouter,
    Json,
};
use chrono::{DateTime, Duration, Utc};
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;

/// Six characters, no `0/O/1/I` — the code is read off a screen and typed by a human.
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 6;
/// A code that has not been claimed in this long is dead; the tablet simply shows a fresh one.
const CODE_TTL_MINUTES: i64 = 30;
/// A pending device row is nobody's: it is swept after this long so an abandoned browser tab on
/// the public kiosk page cannot grow the table forever.
const PENDING_TTL_HOURS: i64 = 24;
/// The stored answer of a submission is small (an entry id, a prize label). Anything larger is not
/// a replay candidate.
const REPLAY_BODY_LIMIT: usize = 512 * 1024;
/// Anti-farming (David's own words: "stops staff or patrons from generating fake referrals for free
/// food"). A tablet may take a handful of entries per minute and a few dozen per hour; the count
/// comes from the play ledger, so a replayed queued submission (answered above, never written) is
/// never counted. Hitting either ceiling refuses the play before the handler runs.
const KIOSK_PLAYS_PER_MINUTE: i64 = 5;
const KIOSK_PLAYS_PER_HOUR: i64 = 60;

// ─────────────────────────────────────────────────────────────────────────────────────────────
// Credentials
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// The one place a kiosk token becomes a stored value.
pub fn hash_token(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.trim().as_bytes());
    hex::encode(h.finalize())
}

/// Validate what a tablet sent at registration: the sha256 hex of its own token, nothing else.
fn require_token_hash(raw: &str) -> Result<String, AppError> {
    let hash = raw.trim().to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::BadRequest(
            "Send the SHA-256 hex of this tablet's own token (64 hex characters).".to_string(),
        ));
    }
    Ok(hash)
}

fn generate_code() -> String {
    let mut rng = rand::thread_rng();
    (0..CODE_LEN)
        .map(|_| CODE_ALPHABET[rng.gen_range(0..CODE_ALPHABET.len())] as char)
        .collect()
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn refusal(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(json!({
            "error": message,
            "status": status.as_u16(),
        })),
    )
        .into_response()
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// Rows
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// A device, in the shape both the tablet's `config` read and the console's list need.
#[derive(sqlx::FromRow)]
pub struct DeviceRow {
    pub id: Uuid,
    pub account_id: Option<Uuid>,
    pub workspace_id: Option<Uuid>,
    pub campaign_id: Option<Uuid>,
    pub name: String,
    pub pairing_code: Option<String>,
    pub pairing_expires_at: Option<DateTime<Utc>>,
    pub token_hint: Option<String>,
    pub status: String,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub last_play_at: Option<DateTime<Utc>>,
    pub paired_at: Option<DateTime<Utc>>,
}

// The tablet row, selected in full at both doors. Written out as a literal at each call site on
// purpose: the build gate refuses SQL assembled at run time (rule 5d), and a `const` spliced with
// `format!` is exactly that. The two statements stay identical by being copied, not composed.
//   id, account_id, workspace_id, campaign_id, name, pairing_code, pairing_expires_at,
//   token_hint, status, last_seen_at, last_play_at, paired_at

async fn device_by_token(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<DeviceRow>, AppError> {
    let Some(raw) = header_str(headers, "x-kiosk-token") else {
        return Ok(None);
    };
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let hash = hash_token(raw);
    let row = sqlx::query_as::<_, DeviceRow>(
        "SELECT id, account_id, workspace_id, campaign_id, name, pairing_code,
                pairing_expires_at, token_hint, status, last_seen_at, last_play_at, paired_at
           FROM kiosk_devices WHERE token_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// The tablet's two calls: register (once) and config (forever after)
// ─────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct RegisterBody {
    pub token_hash: String,
    pub name: Option<String>,
}

/// `POST /api/v1/kiosk/register` — PUBLIC. The tablet announces itself and gets a code to show.
///
/// Idempotent by token hash: a tablet that reloads (or retries the call) keeps its row and gets a
/// fresh code, never a second device. A REVOKED tablet stays revoked — re-registering cannot
/// resurrect a device the owner disconnected.
pub async fn register(
    State(state): State<AppState>,
    Json(body): Json<RegisterBody>,
) -> Result<Json<Value>, AppError> {
    let hash = require_token_hash(&body.token_hash)?;

    let existing: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, status FROM kiosk_devices WHERE token_hash = $1")
            .bind(&hash)
            .fetch_optional(&state.db)
            .await?;
    if let Some((_, status)) = &existing {
        if status == "revoked" {
            return Err(AppError::Forbidden(
                "This tablet was disconnected by the business. Ask them to connect it again from their console."
                    .to_string(),
            ));
        }
    }

    // Housekeeping, bounded: an unclaimed code from an abandoned tab is not a device.
    sqlx::query(
        "DELETE FROM kiosk_devices
          WHERE status = 'pending' AND created_at < now() - ($1 || ' hours')::interval",
    )
    .bind(PENDING_TTL_HOURS.to_string())
    .execute(&state.db)
    .await?;

    let code = generate_code();
    let expires = Utc::now() + Duration::minutes(CODE_TTL_MINUTES);
    let hint: String = hash.chars().take(8).collect();
    let name = body
        .name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Tablet".to_string());

    let row: (Uuid, String, DateTime<Utc>) = sqlx::query_as(
        r#"INSERT INTO kiosk_devices (token_hash, token_hint, pairing_code, pairing_expires_at, name)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (token_hash) DO UPDATE
             SET pairing_code = EXCLUDED.pairing_code,
                 pairing_expires_at = EXCLUDED.pairing_expires_at,
                 updated_at = now()
           RETURNING id, pairing_code, pairing_expires_at"#,
    )
    .bind(&hash)
    .bind(&hint)
    .bind(&code)
    .bind(expires)
    .bind(&name)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "device_id": row.0,
        "code": row.1,
        "expires_at": row.2,
        "expires_in_minutes": CODE_TTL_MINUTES,
        "status": "pending",
    })))
}

/// `GET /api/v1/kiosk/config` — PUBLIC, authenticated by the device's own token.
///
/// One call answers the whole tablet: am I connected, what am I showing, is it playable, and what
/// does the attract screen look like. A pane becomes a branded "ask staff" screen rather than a
/// broken page in every one of these cases.
pub async fn config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, AppError> {
    let Some(device) = device_by_token(&state, &headers).await? else {
        return Ok(Json(json!({ "status": "unpaired" })));
    };

    sqlx::query("UPDATE kiosk_devices SET last_seen_at = now() WHERE id = $1")
        .bind(device.id)
        .execute(&state.db)
        .await?;

    match device.status.as_str() {
        "revoked" => Ok(Json(json!({
            "status": "revoked",
            "message": "This tablet was disconnected by the business. Ask them to connect it again.",
        }))),
        "pending" => Ok(Json(json!({
            "status": "pending",
            "code": device.pairing_code,
            "expires_at": device.pairing_expires_at,
            "device_id": device.id,
        }))),
        _ => {
            let Some(campaign_id) = device.campaign_id else {
                return Ok(Json(json!({
                    "status": "unassigned",
                    "device_id": device.id,
                    "device_name": device.name,
                    "message": "Not connected to a campaign yet. Ask staff to choose one.",
                })));
            };
            let Some(account_id) = device.account_id else {
                return Ok(Json(json!({
                    "status": "unassigned",
                    "device_id": device.id,
                    "message": "Not connected to a campaign yet. Ask staff to choose one.",
                })));
            };

            let campaign: Option<(Uuid, String, String, String, String, Value, Value, bool)> =
                sqlx::query_as(
                    "SELECT id, name, slug, type, status, config, surface_config, kiosk_enabled
                       FROM campaigns
                      WHERE id = $1 AND account_id = $2",
                )
                .bind(campaign_id)
                .bind(account_id)
                .fetch_optional(&state.db)
                .await?;

            let Some((cid, name, _slug, ctype, status, _config, surface_config, kiosk_enabled)) =
                campaign
            else {
                // The campaign was deleted (or moved to another account): the tablet falls back to
                // its attract screen with a plain line, and keeps its pairing.
                return Ok(Json(json!({
                    "status": "unassigned",
                    "device_id": device.id,
                    "device_name": device.name,
                    "message": "The campaign this tablet showed is no longer here. Ask staff to choose another.",
                })));
            };

            // The public PATH is what `/s/<path>` and `/play/<path>` address; `slug` is the legacy
            // identifier and the fallback for a campaign whose path is somehow empty.
            let path: Option<String> =
                sqlx::query_scalar("SELECT path FROM campaigns WHERE id = $1 AND account_id = $2")
                    .bind(cid)
                    .bind(account_id)
                    .fetch_optional(&state.db)
                    .await?;
            let path = path
                .filter(|p| !p.trim().is_empty())
                .unwrap_or_else(|| _slug.clone());

            let workspace: Option<(String, Option<String>)> =
                sqlx::query_as("SELECT name, subdomain FROM workspaces WHERE id = $1")
                    .bind(device.workspace_id)
                    .fetch_optional(&state.db)
                    .await?;
            let brand = crate::branding::load(&state.db, account_id).await;
            let theme = crate::theme::resolve_theme(&surface_config);

            let paused = status != "active";
            Ok(Json(json!({
                "status": "paired",
                "device_id": device.id,
                "device_name": device.name,
                "campaign": {
                    "id": cid,
                    "name": name,
                    "type": ctype,
                    "path": path,
                    "status": status,
                    "kiosk_enabled": kiosk_enabled,
                },
                "workspace": {
                    "name": workspace.as_ref().map(|w| w.0.clone()),
                    "label": workspace.as_ref().and_then(|w| w.1.clone()),
                },
                "brand": brand.map(|b| json!({
                    "name": b.brand_name,
                    "color": b.effective_color(),
                    "logo_url": b.logo_url,
                })),
                "theme": theme,
                "playable": !paused && kiosk_enabled,
                "paused_reason": if paused { Some("paused") }
                    else if !kiosk_enabled { Some("tablet_off") }
                    else { None },
                "play_url": format!(
                    "{}?kiosk=1",
                    crate::campaign_paths::public_path(&ctype, &path)
                ),
            })))
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// The submission guard — one wrapper every public play door carries
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// Wrap a public submission handler so a KIOSK call is authenticated, gated and replay-safe.
///
/// A call without `X-Kiosk-Token` (every phone player, every embed) runs untouched: the wrapper
/// exists for the tablet, and must not change what an ordinary visit does.
pub fn submission<H, T>(state: AppState, handler: H) -> MethodRouter<AppState>
where
    H: Handler<T, AppState> + Clone + Send + 'static,
    T: 'static,
{
    guarded(state, axum::routing::post(handler))
}

/// The same wrapper around an existing `MethodRouter` (a door that also answers a GET).
pub fn guarded(state: AppState, router: MethodRouter<AppState>) -> MethodRouter<AppState> {
    router.layer(axum::middleware::from_fn_with_state(state, guard))
}

/// The guard itself. See [`submission`].
pub async fn guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let Some(raw_token) = header_str(req.headers(), "x-kiosk-token").map(str::to_string) else {
        return next.run(req).await;
    };
    // Only a WRITE is a play. A kiosk's read of the same path passes through like any visitor's,
    // so the ledger counts submissions, never page views.
    if req.method() != axum::http::Method::POST {
        return next.run(req).await;
    }

    let hash = hash_token(&raw_token);
    let device: Result<Option<(Uuid, Option<Uuid>)>, sqlx::Error> = sqlx::query_as(
        "SELECT id, campaign_id FROM kiosk_devices WHERE token_hash = $1 AND status = 'paired'",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await;
    let device =
        match device {
            Ok(Some(d)) => d,
            Ok(None) => return refusal(
                StatusCode::UNAUTHORIZED,
                "This tablet is not connected to a campaign. Ask the business to connect it again.",
            ),
            Err(e) => {
                tracing::error!(error = %e, "kiosk guard could not read the device");
                return refusal(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "The tablet connection could not be checked. Please try again.",
                );
            }
        };
    let (device_id, campaign_id) = device;
    let Some(campaign_id) = campaign_id else {
        return refusal(
            StatusCode::CONFLICT,
            "This tablet is not showing a campaign. Ask staff to choose one.",
        );
    };

    // THE SWITCHES, AT THE DOOR. `status` is the campaign's own Active/Paused; `kiosk_enabled` is
    // the tablet-only switch, so a campaign can stay live on phones while paused on the counter.
    let gate: Result<Option<(String, bool)>, sqlx::Error> =
        sqlx::query_as("SELECT status, kiosk_enabled FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(&state.db)
            .await;
    match gate {
        Ok(Some((status, kiosk_enabled))) => {
            if status != "active" || !kiosk_enabled {
                return refusal(
                    StatusCode::CONFLICT,
                    "This campaign is not available right now. Please ask staff for help.",
                );
            }
        }
        Ok(None) => {
            return refusal(
                StatusCode::CONFLICT,
                "This campaign is not available right now. Please ask staff for help.",
            )
        }
        Err(e) => {
            tracing::error!(error = %e, "kiosk guard could not read the campaign");
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The campaign could not be checked. Please try again.",
            );
        }
    }

    let client_ref = header_str(req.headers(), "x-client-ref")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() <= 128);
    let endpoint = req.uri().path().to_string();

    // A retried queued play is answered from the ledger, never written twice.
    if let Some(r) = client_ref.as_deref() {
        let stored: Result<Option<(i32, Option<Value>)>, sqlx::Error> = sqlx::query_as(
            "SELECT status_code, response FROM kiosk_submissions
              WHERE device_id = $1 AND client_ref = $2",
        )
        .bind(device_id)
        .bind(r)
        .fetch_optional(&state.db)
        .await;
        match stored {
            Ok(Some((code, Some(body)))) => {
                let status = StatusCode::from_u16(code as u16).unwrap_or(StatusCode::OK);
                return (status, Json(body)).into_response();
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "kiosk replay lookup failed — running the submission");
            }
        }
    }

    // Anti-farming, counted at the door: a handful of entries per minute and a few dozen per hour
    // per tablet. Replays never reach here (they are answered from the ledger above), so only NEW
    // plays are counted. A refusal is a plain sentence — no entry is created.
    let burst: Result<(i64, i64), sqlx::Error> = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE created_at > now() - interval '60 seconds'),
                count(*) FILTER (WHERE created_at > now() - interval '1 hour')
           FROM kiosk_submissions WHERE device_id = $1",
    )
    .bind(device_id)
    .fetch_one(&state.db)
    .await;
    match burst {
        Ok((per_min, per_hour)) => {
            if per_min >= KIOSK_PLAYS_PER_MINUTE || per_hour >= KIOSK_PLAYS_PER_HOUR {
                return refusal(
                    StatusCode::TOO_MANY_REQUESTS,
                    "This tablet is taking a short break. Please wait a moment and try again.",
                );
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "kiosk rate limit lookup failed — running the submission");
        }
    }

    let res = next.run(req).await;
    if !res.status().is_success() {
        return res;
    }

    // A successful play: remember the answer (so a retry replays it) and record the play.
    if let Some(r) = client_ref.as_deref() {
        let (parts, body) = res.into_parts();
        let bytes = match to_bytes(body, REPLAY_BODY_LIMIT).await {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "kiosk guard could not buffer a submission answer");
                return Response::from_parts(parts, Body::empty());
            }
        };
        let parsed: Option<Value> = serde_json::from_slice(&bytes).ok();
        let code = parts.status.as_u16() as i32;
        if let Some(value) = &parsed {
            let _ = sqlx::query(
                "INSERT INTO kiosk_submissions (device_id, campaign_id, client_ref, endpoint, status_code, response)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (device_id, client_ref) DO NOTHING",
            )
            .bind(device_id)
            .bind(campaign_id)
            .bind(r)
            .bind(&endpoint)
            .bind(code)
            .bind(value)
            .execute(&state.db)
            .await;
        }
        let _ = sqlx::query(
            "UPDATE kiosk_devices SET last_play_at = now(), last_seen_at = now() WHERE id = $1",
        )
        .bind(device_id)
        .execute(&state.db)
        .await;
        return Response::from_parts(parts, Body::from(bytes));
    }

    let _ = sqlx::query(
        "UPDATE kiosk_devices SET last_play_at = now(), last_seen_at = now() WHERE id = $1",
    )
    .bind(device_id)
    .execute(&state.db)
    .await;
    res
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// The console's side: claim a code, list, re-point, disconnect
// ─────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct ClaimBody {
    pub code: String,
    pub campaign_id: Option<Uuid>,
    pub name: Option<String>,
}

/// `POST /api/v1/kiosk/claim` — the owner types the code the tablet is showing, against one of
/// their own campaigns. The device is bound to the caller's account AND active workspace.
pub async fn claim_device(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<ClaimBody>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Your session names no account.".to_string()))?;
    let code = body.code.trim().to_ascii_uppercase();
    if code.len() != CODE_LEN || !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(AppError::BadRequest(format!(
            "Type the {CODE_LEN}-character code the tablet is showing."
        )));
    }

    let workspace_id =
        crate::handlers::campaigns::active_workspace(&state, &user, account_id).await?;
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_one(&state.db)
        .await?;

    let campaign_id = match body.campaign_id {
        Some(cid) => {
            let owned: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM campaigns WHERE id = $1 AND account_id = $2")
                    .bind(cid)
                    .bind(account_id)
                    .fetch_optional(&state.db)
                    .await?;
            match owned {
                Some(id) => Some(id),
                None => {
                    return Err(AppError::NotFound(
                        "That campaign is not one of yours.".to_string(),
                    ))
                }
            }
        }
        None => None,
    };

    let name = body
        .name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Tablet".to_string());

    // THE CLAIM RUNS IN THE SERVICE SCOPE, DELIBERATELY. A tablet that shows a code belongs to
    // NOBODY yet — its row carries `tenant_id = NULL` — and `kiosk_devices` is a forced-RLS table,
    // so the caller's own tenant scope cannot see the very row it is claiming (measured live
    // 2026-12-14: the UPDATE matched 0 rows and every customer's claim answered 404 "that code is
    // not waiting any more"). The 6-character code IS the capability here: it is unguessable,
    // single-use and expires in 30 minutes, and the tenant the device joins is written by THIS
    // statement from the caller's own session — not read from the request.
    let updated: Option<Uuid> = crate::db::scope::service_scope(async {
        sqlx::query_scalar::<_, Uuid>(
            r#"UPDATE kiosk_devices
              SET account_id = $2,
                  workspace_id = $3,
                  tenant_id = $4,
                  campaign_id = COALESCE($5, campaign_id),
                  name = $6,
                  status = 'paired',
                  paired_at = now(),
                  pairing_code = NULL,
                  pairing_expires_at = NULL,
                  updated_at = now()
            WHERE upper(pairing_code) = $1
              AND status = 'pending'
              AND (pairing_expires_at IS NULL OR pairing_expires_at > now())
            RETURNING id"#,
        )
        .bind(&code)
        .bind(account_id)
        .bind(workspace_id)
        .bind(tenant_id)
        .bind(campaign_id)
        .bind(&name)
        .fetch_optional(&state.db)
        .await
    })
    .await?;

    let Some(device_id) = updated else {
        return Err(AppError::NotFound(
            "That code is not waiting any more. Check the tablet's screen and type the new code."
                .to_string(),
        ));
    };

    Ok(Json(json!({
        "id": device_id,
        "name": name,
        "campaign_id": campaign_id,
        "status": "paired",
    })))
}

/// `GET /api/v1/kiosk/devices` — every tablet this account owns, with its campaign and today's
/// plays (counted from the submission ledger, which is written by the guard).
pub async fn list_devices(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Your session names no account.".to_string()))?;
    let devices = list_devices_for_account(&state.db, account_id).await?;
    Ok(Json(json!({ "devices": devices })))
}

/// The ONE read the Tablets screen and the MCP door share, so the console and the door can never
/// disagree about a tablet (the same function the old door copy duplicated and let drift). Returns
/// the same objects `list_devices` serves, keyed by the caller's own account id.
pub async fn list_devices_for_account(
    pool: &sqlx::PgPool,
    account_id: Uuid,
) -> Result<Vec<Value>, AppError> {
    let devices = sqlx::query_as::<_, DeviceRow>(
        "SELECT id, account_id, workspace_id, campaign_id, name, pairing_code,
                pairing_expires_at, token_hint, status, last_seen_at, last_play_at, paired_at
           FROM kiosk_devices
          WHERE account_id = $1 AND status <> 'revoked'
          ORDER BY created_at DESC",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(devices.len());
    for d in devices {
        let campaign: Option<(String, String)> = match d.campaign_id {
            Some(cid) => {
                sqlx::query_as("SELECT name, status FROM campaigns WHERE id = $1")
                    .bind(cid)
                    .fetch_optional(pool)
                    .await?
            }
            None => None,
        };
        let plays_today: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM kiosk_submissions
              WHERE device_id = $1 AND created_at >= date_trunc('day', now())",
        )
        .bind(d.id)
        .fetch_one(pool)
        .await
        .unwrap_or(0);
        let plays_total: i64 =
            sqlx::query_scalar("SELECT count(*) FROM kiosk_submissions WHERE device_id = $1")
                .bind(d.id)
                .fetch_one(pool)
                .await
                .unwrap_or(0);
        out.push(json!({
            "id": d.id,
            "name": d.name,
            "status": d.status,
            "token_hint": d.token_hint,
            "campaign_id": d.campaign_id,
            "campaign_name": campaign.as_ref().map(|c| c.0.clone()),
            "campaign_status": campaign.as_ref().map(|c| c.1.clone()),
            "last_seen_at": d.last_seen_at,
            "last_play_at": d.last_play_at,
            "paired_at": d.paired_at,
            "plays_today": plays_today,
            "plays_total": plays_total,
        }));
    }

    Ok(out)
}

#[derive(Deserialize)]
pub struct UpdateDeviceBody {
    pub name: Option<String>,
    /// Re-point the tablet at another campaign. `null`/absent leaves it where it is; the empty
    /// string clears it (the tablet then shows its "not connected" screen).
    pub campaign_id: Option<String>,
}

/// `GET /api/v1/kiosk/campaigns` — the Devices screen's ONE read: every campaign in the caller's
/// active workspace with its own tablet switch, so the picker and the switch can never disagree.
///
/// The switch is per campaign and per SURFACE (`campaigns.kiosk_enabled`): a campaign that is
/// Paused (`status <> 'active'`) refuses on every surface, while `kiosk_enabled = false` refuses
/// only on tablets. Neither switch touches a single entry, lead or result.
pub async fn list_kiosk_campaigns(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Your session names no account.".to_string()))?;
    let workspace_id =
        crate::handlers::campaigns::active_workspace(&state, &user, account_id).await?;

    // The workspace host carries the SURFACE page as a folder: `https://<label>.<base>/surface/<path>`.
    // A verified custom domain gets the SAME folder (`https://<domain>/surface/<path>`), so the
    // tablet address is one shape on whichever host the business uses.
    let (label, tenant_id): (Option<String>, Uuid) =
        sqlx::query_as("SELECT subdomain, tenant_id FROM workspaces WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(&state.db)
            .await?;

    let custom_domain: Option<String> = sqlx::query_scalar(
        "SELECT domain FROM custom_domains
          WHERE is_active AND verified_at IS NOT NULL
            AND (workspace_id = $1 OR (workspace_id IS NULL AND tenant_id = $2))
          ORDER BY created_at ASC
          LIMIT 1",
    )
    .bind(workspace_id)
    .bind(tenant_id)
    .fetch_optional(&state.db)
    .await?
    .flatten();

    let rows: Vec<(Uuid, String, String, String, String, bool)> = sqlx::query_as(
        "SELECT id, name, slug, path, status, kiosk_enabled FROM campaigns
          WHERE account_id = $1 AND workspace_id = $2
          ORDER BY created_at DESC",
    )
    .bind(account_id)
    .bind(workspace_id)
    .fetch_all(&state.db)
    .await?;

    let out: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, slug, path, status, kiosk_enabled)| {
            let path_eff = if path.trim().is_empty() {
                slug.clone()
            } else {
                path.clone()
            };
            let surface_url = label.as_deref().map(|l| {
                crate::subdomains::surface_address(
                    &format!(
                        "{}/{}",
                        crate::subdomains::workspace_host(),
                        l.trim_matches('/')
                    ),
                    &path_eff,
                )
            });
            let custom_surface_url = custom_domain
                .as_deref()
                .map(|d| crate::subdomains::surface_address(d, &path_eff));
            json!({
                "id": id,
                "name": name,
                "path": path,
                "slug": slug,
                "status": status,
                "kiosk_enabled": kiosk_enabled,
                "subdomain": label,
                "surface_url": surface_url,
                "custom_domain": custom_domain,
                "custom_surface_url": custom_surface_url,
            })
        })
        .collect();

    Ok(Json(json!({ "campaigns": out })))
}

#[derive(Deserialize)]
pub struct TabletSwitchBody {
    pub kiosk_enabled: bool,
}

/// `PUT /api/v1/kiosk/campaigns/:id` — the customer's own switch for one campaign's tablets.
///
/// The console's Devices screen offers "Tablets on/off" to a shop owner, but the surface route it
/// used to call lives under `/api/v1/admin/*`, which is operator-only by design (measured live
/// 2026-12-14: a `company_admin` session answered `403 Admin role required` and the switch could
/// not be pressed by the very customer it belongs to). This is that switch on a tenant-scoped
/// door: the campaign must be the caller's own, and nothing but `kiosk_enabled` is written — no
/// entry, lead, tag or result is touched either way.
pub async fn set_campaign_tablets(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    Json(body): Json<TabletSwitchBody>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Your session names no account.".to_string()))?;
    let campaign_id = Uuid::parse_str(&id)
        .map_err(|_| AppError::BadRequest("That is not a campaign id.".to_string()))?;

    let updated: Option<Uuid> = sqlx::query_scalar(
        "UPDATE campaigns SET kiosk_enabled = $1 WHERE id = $2 AND account_id = $3 RETURNING id",
    )
    .bind(body.kiosk_enabled)
    .bind(campaign_id)
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(campaign_id) = updated else {
        return Err(AppError::NotFound(
            "That campaign is not one of yours.".to_string(),
        ));
    };

    Ok(Json(json!({
        "id": campaign_id,
        "kiosk_enabled": body.kiosk_enabled,
        "message": if body.kiosk_enabled {
            "Tablets are on for this campaign."
        } else {
            "Tablets are off for this campaign. It stays live everywhere else."
        },
    })))
}

/// `PUT /api/v1/kiosk/devices/:id` — rename a tablet or re-point it at another campaign.
///
/// Re-pointing changes NOTHING about the previous campaign's data: entries, leads, tags, results
/// and the play ledger stay attached to the campaign they happened on.
pub async fn update_device(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateDeviceBody>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Your session names no account.".to_string()))?;

    let owned: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM kiosk_devices WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(account_id)
            .fetch_optional(&state.db)
            .await?;
    if owned.is_none() {
        return Err(AppError::NotFound("No such tablet.".to_string()));
    }

    if let Some(raw) = body.campaign_id.as_deref() {
        let raw = raw.trim();
        let target = if raw.is_empty() {
            None
        } else {
            let cid = Uuid::parse_str(raw)
                .map_err(|_| AppError::BadRequest("That campaign id is not a UUID.".to_string()))?;
            let ok: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM campaigns WHERE id = $1 AND account_id = $2")
                    .bind(cid)
                    .bind(account_id)
                    .fetch_optional(&state.db)
                    .await?;
            match ok {
                Some(id) => Some(id),
                None => {
                    return Err(AppError::NotFound(
                        "That campaign is not one of yours.".to_string(),
                    ))
                }
            }
        };
        sqlx::query("UPDATE kiosk_devices SET campaign_id = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(target)
            .execute(&state.db)
            .await?;
    }

    if let Some(name) = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        sqlx::query("UPDATE kiosk_devices SET name = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(name)
            .execute(&state.db)
            .await?;
    }

    Ok(Json(json!({ "id": id, "updated": true })))
}

/// `DELETE /api/v1/kiosk/devices/:id` — "Disconnect device". The tablet's next call is refused and
/// it goes back to showing a pairing code. Nothing it recorded is deleted.
pub async fn revoke_device(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Your session names no account.".to_string()))?;

    let rows = sqlx::query(
        "UPDATE kiosk_devices
            SET status = 'revoked', pairing_code = NULL, pairing_expires_at = NULL, updated_at = now()
          WHERE id = $1 AND account_id = $2 AND status <> 'revoked'",
    )
    .bind(id)
    .bind(account_id)
    .execute(&state.db)
    .await?
    .rows_affected();

    if rows == 0 {
        return Err(AppError::NotFound(
            "No such tablet, or it was already disconnected.".to_string(),
        ));
    }
    Ok(Json(json!({ "id": id, "status": "revoked" })))
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// The page: /s/<campaign-path> on the workspace's own address
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// `GET /s/:slug` — the kiosk shell for the campaign at that path on THIS workspace's host.
///
/// Resolution mirrors `/play/:slug` exactly (kanban t_a3b25c31): a workspace host resolves the
/// campaign WITHIN that workspace; the platform's own hosts 301 to the workspace's canonical
/// address, so a tablet bookmarked against the platform still lands on the customer's page.
///
/// Unlike `/play`, a PAUSED or DRAFT campaign still renders the shell: the tablet must be able to
/// say "not available right now" in the owner's branding instead of showing a dead 404. The
/// playability decision is the `config` API's, server-side.
pub async fn kiosk_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Result<Response, AppError> {
    let host = crate::subdomains::request_host(&headers);

    if crate::subdomains::is_platform_host(&host) {
        if let Some((label, path)) = canonical_path_for(&state, &slug).await? {
            return Ok(redirect(&format!(
                "https://{}/{}/s/{}",
                crate::subdomains::workspace_host(),
                label,
                path.trim_matches('/')
            )));
        }
        return Ok(not_found());
    }

    let Some(served) = crate::subdomains::resolve_host(&state.db, &host).await? else {
        return Ok(not_found());
    };

    render_shell(&state, &served, &host, &slug, uri.path(), "/s/").await
}

/// `GET /surface/:slug` — the canonical tablet (surface) address: the workspace host (or a verified
/// custom domain) plus `/surface/` plus the campaign path. The same shell and the same campaign as
/// `/s/<path>`; this is the address the console prints and a tablet bookmarks.
pub async fn surface_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Result<Response, AppError> {
    let host = crate::subdomains::request_host(&headers);

    if crate::subdomains::is_platform_host(&host) {
        if let Some((label, path)) = canonical_path_for(&state, &slug).await? {
            return Ok(redirect(&format!(
                "https://{}/{}/surface/{}",
                crate::subdomains::workspace_host(),
                label,
                path.trim_matches('/')
            )));
        }
        return Ok(not_found());
    }

    let Some(served) = crate::subdomains::resolve_host(&state.db, &host).await? else {
        return Ok(not_found());
    };

    render_shell(&state, &served, &host, &slug, uri.path(), "/surface/").await
}

/// The ONE shell renderer behind `/s/<slug>` and `/surface/<slug>`: resolve the campaign at `slug`
/// in `served`'s workspace and return the kiosk page, or apply the dead-path redirect (302) when
/// the workspace has no such campaign. `prefix` is the path folder the canonical link lives under
/// — `/s/` or `/surface/`.
async fn render_shell(
    state: &AppState,
    served: &crate::subdomains::ServedWorkspace,
    host: &str,
    slug: &str,
    uri_path: &str,
    prefix: &str,
) -> Result<Response, AppError> {
    let owned: Option<(String, Uuid, String, String)> = sqlx::query_as(
        "SELECT path, account_id, type, name FROM campaigns
          WHERE (lower(path) = lower($1) OR slug = $1) AND workspace_id = $2
          LIMIT 1",
    )
    .bind(slug)
    .bind(served.workspace_id)
    .fetch_optional(&state.db)
    .await?;
    let Some((path, account_id, mechanic, campaign_name)) = owned else {
        let target = crate::workspace_redirect::destination_for(
            &state.db,
            served.workspace_id,
            host,
            uri_path,
        )
        .await?;
        return Ok(crate::workspace_redirect::found(&target));
    };

    let canonical = format!(
        "https://{}{}{}",
        host.trim_end_matches('.'),
        prefix,
        path.trim_matches('/')
    );
    let mut html = include_str!("../www-app/kiosk.html")
        .replace(
            "<title>Kiosk</title>",
            &format!("<title>{}</title>", esc(&campaign_name)),
        )
        .replace(
            "<link rel=\"canonical\" href=\"\">",
            &format!("<link rel=\"canonical\" href=\"{}\">", esc(&canonical)),
        );

    // Same three platform marks as the phone player: this is a CUSTOMER's page.
    html = crate::public_badge::strip_internal(&html)
        .replace(
            r#"<link rel="icon" type="image/svg+xml" href="/favicon.svg">"#,
            "",
        )
        .replace(r#"<link rel="alternate icon" href="/favicon.ico">"#, "")
        .replace(
            r#"<meta property="og:site_name" content="IncentiveSwift">"#,
            &format!(
                "<meta property=\"og:site_name\" content=\"{}\">",
                esc(&campaign_name)
            ),
        );
    html = html.replacen(
        "</head>",
        &format!("{}</head>", crate::public_badge::icon_tag(None)),
        1,
    );

    let show = crate::public_badge::shows_for(state, account_id).await;
    let html = crate::public_badge::inject(
        &html,
        crate::public_badge::Surface::Campaign {
            mechanic: &mechanic,
        },
        show,
    );
    Ok(Html(html).into_response())
}

async fn canonical_path_for(
    state: &AppState,
    ident: &str,
) -> Result<Option<(String, String)>, AppError> {
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT w.subdomain, c.path
           FROM campaigns c
           JOIN workspaces w ON w.id = c.workspace_id
          WHERE (c.slug = $1 OR lower(c.path) = lower($1))
            AND w.subdomain IS NOT NULL
          ORDER BY c.created_at DESC
          LIMIT 1",
    )
    .bind(ident)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

fn redirect(target: &str) -> Response {
    (
        StatusCode::MOVED_PERMANENTLY,
        [(axum::http::header::LOCATION, target.to_string())],
    )
        .into_response()
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html(
            "<!doctype html><meta charset=\"utf-8\"><title>Not found</title>\
             <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:36rem;margin:4rem auto;padding:0 1rem\">\
             <h1>Kiosk not found</h1><p>This tablet's address is not connected to a business. Ask staff for help.</p></body>"
                .to_string(),
        ),
    )
        .into_response()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
