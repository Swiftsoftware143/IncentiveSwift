//! Consent layer operator door — the API behind the IncentiveSwift consent screen
//! (kanban t_ad1234d5, docs/03-operator-screen.md).
//!
//! Every control on the consent screen (`www-admin/console/modules/consent.js`) calls ONE of
//! these routes. Each route forwards to the shared ConsentLayer service (`{CONSENT_API_URL}/v1/…`)
//! with the credential of the ACCOUNT THE SESSION ACTS FOR — looked up by `claims.account_uuid()`
//! only, never from the request body. The tenant therefore comes from the credential the service
//! validates, so a second account's session can never reach the first account's person.
//!
//! ROLE MAP (one rule, recorded on the card comment):
//!   * account role `admin` / `super_admin` / `company_admin` → consent `admin`
//!     (everything, including lift a suppression, export, legal hold and approving an erasure)
//!   * any other signed-in account member → consent `operator`
//!     (read + record; the five admin operations are refused HERE with 403 and the service
//!     refuses them again on its own role check)
//!
//! Nothing is computed here: `allowed`, `lifecycle_label`, `explanation` and `reason` are the
//! service's own words, passed through. The only local capability in this module is the consent
//! WORDING editor (`/wordings`), which edits the three `admin_settings` rows the contest-entry form
//! reads (`src/consent_capture.rs`), so the copy can change without SQL.

use axum::{
    extract::rejection::JsonRejection,
    extract::{Extension, Path, RawQuery, State},
    http::{header, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::access::claims::{claims_middleware, Claims};
use crate::consent_capture::{
    credential, service_url, Wording, KEY_CONTEST, KEY_MARKETING, KEY_NEWSLETTER,
};
use crate::state::AppState;

/// The account roles that hold consent `admin` at this door. Mirrors the console's own role list
/// (`company_admin` is the self-serve owner role; `admin` / `super_admin` are platform operators).
pub fn consent_admin_role(role: &str) -> bool {
    matches!(role, "admin" | "super_admin" | "company_admin")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Any signed-in member of the account (consent `operator`).
    Operator,
    /// Account administrators only (consent `admin`).
    Admin,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/status", get(status))
        .route("/wordings", get(list_wordings))
        .route("/wordings/:purpose", put(save_wording))
        .route("/identities/search", post(identities_search))
        .route("/identities/resolve", post(identities_resolve))
        .route("/identities/merge", post(identities_merge))
        .route("/identities/:id/split", post(identities_split))
        .route("/identities/:id/identifiers", post(link_identifier))
        .route(
            "/identities/:id/identifiers/:identifier_id/unlink",
            post(unlink_identifier),
        )
        .route("/identities/:id/permissions", get(identity_permissions))
        .route("/identities/:id/events", get(identity_events))
        .route("/identities/:id/warm-eligibility", get(warm_eligibility))
        .route("/identities/:id/export", post(export_identity))
        .route("/identities/:id/legal-holds", post(place_legal_hold))
        .route("/legal-holds/:id/release", post(release_legal_hold))
        .route("/identities/:id/erasure-requests", post(request_erasure))
        .route("/erasure-requests/:id/approve", post(approve_erasure))
        .route("/consent-events", post(consent_event))
        .route("/suppression-events", post(suppression_event))
        .route("/engagement-events", post(engagement_event))
        .route("/contact-checks", post(contact_check))
        .route("/contact-checks/batch", post(contact_check_batch))
        .route("/contact-checks/:id", get(contact_check_decision))
        .route(
            "/match-reviews",
            get(list_match_reviews).post(request_match_review),
        )
        .route("/match-reviews/:id/dismiss", post(dismiss_match_review))
        .route("/imports", post(import_records))
        .route("/imports/:id", get(import_report))
        .layer(middleware::from_fn_with_state(state, claims_middleware))
}

// ── small response helpers ────────────────────────────────────────────────────────────────────

fn json_error(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "error": message, "code": code })),
    )
        .into_response()
}

fn bad_body() -> Response {
    json_error(
        StatusCode::BAD_REQUEST,
        "invalid_body",
        "The request could not be read. Try again.",
    )
}

fn parse_uuid(raw: &str) -> Option<String> {
    Uuid::parse_str(raw).ok().map(|u| u.to_string())
}

fn invalid_id() -> Response {
    json_error(
        StatusCode::BAD_REQUEST,
        "invalid_id",
        "That is not a valid identifier.",
    )
}

/// Flatten the consent service's error shape (`{"error":{"code","message"}}`) into the console's
/// (`{"error": "<message>", "code": "<code>", "upstream": {...}}`). The message is the service's
/// own sentence — never rewritten here; the original body stays under `upstream` for fidelity.
fn flatten_upstream_error(status: StatusCode, value: Value) -> Value {
    if let Some(obj) = value.get("error").and_then(Value::as_object) {
        if let Some(message) = obj.get("message").and_then(Value::as_str) {
            let code = obj
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("consent_service_refused");
            return json!({
                "error": message,
                "code": code,
                "retryable": obj.get("retryable").cloned().unwrap_or(Value::Bool(false)),
                "upstream_status": status.as_u16(),
                "upstream": value,
            });
        }
    }
    value
}

// ── the one forwarder ─────────────────────────────────────────────────────────────────────────

async fn forward(
    state: &AppState,
    claims: &Claims,
    gate: Gate,
    method: reqwest::Method,
    upstream_path: &str,
    query: Option<&str>,
    body: Option<&Value>,
) -> Response {
    if gate == Gate::Admin && !consent_admin_role(&claims.role) {
        return json_error(
            StatusCode::FORBIDDEN,
            "admin_required",
            "Only an account administrator can do this. Ask your account administrator.",
        );
    }
    let account = match claims.account_uuid() {
        Ok(a) => a,
        Err(_) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                "invalid_session",
                "Sign in again to continue.",
            );
        }
    };

    let Some(base) = service_url() else {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "consent_layer_not_configured",
            "The consent service address is not set for this installation yet. Nothing was read or changed.",
        );
    };
    let Some(token) = credential(&state.pool, account).await else {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "consent_layer_not_connected",
            "This account is not connected to the consent service yet, so permissions cannot be read or changed here.",
        );
    };

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("consent proxy: could not build http client: {e}");
            return json_error(
                StatusCode::BAD_GATEWAY,
                "consent_layer_unreachable",
                "The consent service could not be reached. Nothing was changed.",
            );
        }
    };

    let mut url = format!("{base}/v1{upstream_path}");
    if let Some(q) = query {
        let q = q.trim();
        if !q.is_empty() {
            url.push('?');
            url.push_str(q);
        }
    }

    let mut req = client
        .request(method.clone(), &url)
        .bearer_auth(&token)
        .header("accept", "application/json");
    if let Some(b) = body {
        req = req.json(b);
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            // Path only — never a query string or a body (they may name a person).
            tracing::warn!(upstream_path, "consent proxy: upstream request failed: {e}");
            return json_error(
                StatusCode::BAD_GATEWAY,
                "consent_layer_unreachable",
                "The consent service did not answer. Nothing was changed — try again.",
            );
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(
                upstream_path,
                "consent proxy: unreadable upstream body: {e}"
            );
            return json_error(
                StatusCode::BAD_GATEWAY,
                "consent_layer_unreachable",
                "The consent service answered with a body this screen could not read.",
            );
        }
    };

    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => {
            let body = if status.is_success() {
                value
            } else {
                flatten_upstream_error(status, value)
            };
            (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
        }
        Err(_) => {
            // Never hand an upstream HTML page through as if it were our JSON API.
            tracing::warn!(upstream_path, %status, "consent proxy: non-JSON upstream answer");
            json_error(
                StatusCode::BAD_GATEWAY,
                "consent_layer_bad_answer",
                "The consent service answered in a form this screen cannot read.",
            )
        }
    }
}

// ── status + wording (local IncentiveSwift capabilities) ──────────────────────────────────────

async fn status(State(state): State<AppState>, Extension(claims): Extension<Claims>) -> Response {
    let account = match claims.account_uuid() {
        Ok(a) => a,
        Err(_) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                "invalid_session",
                "Sign in again to continue.",
            );
        }
    };
    let service_configured = service_url().is_some();
    let credential_configured = credential(&state.pool, account).await.is_some();
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "service_configured": service_configured,
            "credential_configured": credential_configured,
            "connected": service_configured && credential_configured,
            "role": if consent_admin_role(&claims.role) { "admin" } else { "operator" },
            "account_role": claims.role,
            "signed_in_as": claims.email,
            "account_id": account.to_string(),
        })),
    )
        .into_response()
}

/// The three wording rows the contest entry form shows (seeded by migration is96). Order is fixed.
const WORDING_PURPOSES: [(&str, &str, &str); 3] = [
    (
        "contest_loyalty",
        KEY_CONTEST,
        "Consent wording shown on a contest entry form — a contest_loyalty grant",
    ),
    (
        "marketing",
        KEY_MARKETING,
        "Label of the separate marketing checkbox on a contest entry form — its own grant",
    ),
    (
        "newsletter",
        KEY_NEWSLETTER,
        "Label of the separate newsletter checkbox on a contest entry form — its own grant",
    ),
];

async fn list_wordings(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> Response {
    let mut items = Vec::new();
    for (purpose, key, description) in WORDING_PURPOSES {
        let row =
            sqlx::query_as::<_, (Value, Option<chrono::DateTime<chrono::Utc>>, Option<Uuid>)>(
                "SELECT value, updated_at, updated_by FROM admin_settings WHERE key = $1",
            )
            .bind(key)
            .fetch_optional(&state.db)
            .await;
        match row {
            Ok(Some((value, updated_at, updated_by))) => {
                let w = Wording::from_value(&value);
                items.push(json!({
                    "purpose": purpose,
                    "key": key,
                    "description": description,
                    "exists": true,
                    "usable": w.is_some(),
                    "version": w.as_ref().map(|x| x.version.clone()),
                    "text": w.as_ref().map(|x| x.text.clone()),
                    "updated_at": updated_at,
                    "updated_by": updated_by,
                }));
            }
            Ok(None) => items.push(json!({
                "purpose": purpose,
                "key": key,
                "description": description,
                "exists": false,
                "usable": false,
                "version": Value::Null,
                "text": Value::Null,
                "updated_at": Value::Null,
                "updated_by": Value::Null,
            })),
            Err(e) => {
                tracing::error!("consent wording read failed: {e}");
                return json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "read_failed",
                    "The consent wording rows could not be read.",
                );
            }
        }
    }
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "wordings": items,
            "editable": consent_admin_role(&claims.role),
        })),
    )
        .into_response()
}

async fn save_wording(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(purpose): Path<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    if !consent_admin_role(&claims.role) {
        return json_error(
            StatusCode::FORBIDDEN,
            "admin_required",
            "Only an account administrator can edit the consent wording.",
        );
    }
    let Some((_, key, description)) = WORDING_PURPOSES
        .iter()
        .find(|(p, _, _)| *p == purpose.as_str())
    else {
        return json_error(
            StatusCode::NOT_FOUND,
            "unknown_purpose",
            "That is not a consent purpose with wording on this screen.",
        );
    };
    let (key, description) = (*key, *description);
    let Ok(Json(body)) = body else {
        return bad_body();
    };
    // Validate with the SAME rule the entry form reads by (`Wording::from_value`): both fields
    // non-empty and within the widths the consent service accepts. A row that fails is refused,
    // never written half-valid.
    let Some(wording) = Wording::from_value(&body) else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_wording",
            "Both a version and the exact wording text are required (version up to 100 characters, text up to 8,000).",
        );
    };
    let updated_by = claims.account_uuid().ok();
    let value = json!({ "version": wording.version, "text": wording.text });
    let result = sqlx::query(
        "INSERT INTO admin_settings (key, value, description, updated_at, updated_by) \
         VALUES ($1, $2, $3, NOW(), $4) \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW(), \
         updated_by = EXCLUDED.updated_by",
    )
    .bind(key)
    .bind(&value)
    .bind(description)
    .bind(updated_by)
    .execute(&state.db)
    .await;
    match result {
        Ok(_) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "purpose": purpose,
                "key": key,
                "version": wording.version,
                "text": wording.text,
                "saved": true,
            })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("consent wording save failed: {e}");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "save_failed",
                "The consent wording could not be saved.",
            )
        }
    }
}

// ── proxy arms ────────────────────────────────────────────────────────────────────────────────

macro_rules! body_arm {
    ($name:ident, $gate:expr, $method:expr, $path:expr) => {
        async fn $name(
            State(state): State<AppState>,
            Extension(claims): Extension<Claims>,
            body: Result<Json<Value>, JsonRejection>,
        ) -> Response {
            let Ok(Json(body)) = body else {
                return bad_body();
            };
            forward(&state, &claims, $gate, $method, $path, None, Some(&body)).await
        }
    };
}

macro_rules! get_arm {
    ($name:ident, $gate:expr, $path:expr) => {
        async fn $name(
            State(state): State<AppState>,
            Extension(claims): Extension<Claims>,
            Path(id): Path<String>,
        ) -> Response {
            let Some(id) = parse_uuid(&id) else {
                return invalid_id();
            };
            let path = $path.replace("{id}", &id);
            forward(
                &state,
                &claims,
                $gate,
                reqwest::Method::GET,
                &path,
                None,
                None,
            )
            .await
        }
    };
}

macro_rules! post_id_arm {
    ($name:ident, $gate:expr, $path:expr) => {
        async fn $name(
            State(state): State<AppState>,
            Extension(claims): Extension<Claims>,
            Path(id): Path<String>,
            body: Result<Json<Value>, JsonRejection>,
        ) -> Response {
            let Some(id) = parse_uuid(&id) else {
                return invalid_id();
            };
            let Ok(Json(body)) = body else {
                return bad_body();
            };
            let path = $path.replace("{id}", &id);
            forward(
                &state,
                &claims,
                $gate,
                reqwest::Method::POST,
                &path,
                None,
                Some(&body),
            )
            .await
        }
    };
}

body_arm!(
    identities_search,
    Gate::Operator,
    reqwest::Method::POST,
    "/identities/search"
);
body_arm!(
    identities_resolve,
    Gate::Operator,
    reqwest::Method::POST,
    "/identities/resolve"
);
body_arm!(
    identities_merge,
    Gate::Operator,
    reqwest::Method::POST,
    "/identities/merge"
);
body_arm!(
    consent_event,
    Gate::Operator,
    reqwest::Method::POST,
    "/consent-events"
);
body_arm!(
    engagement_event,
    Gate::Operator,
    reqwest::Method::POST,
    "/engagement-events"
);
body_arm!(
    contact_check,
    Gate::Operator,
    reqwest::Method::POST,
    "/contact-checks"
);
body_arm!(
    contact_check_batch,
    Gate::Operator,
    reqwest::Method::POST,
    "/contact-checks/batch"
);
body_arm!(
    request_match_review,
    Gate::Operator,
    reqwest::Method::POST,
    "/match-reviews"
);
body_arm!(
    import_records,
    Gate::Operator,
    reqwest::Method::POST,
    "/imports"
);

get_arm!(
    identity_permissions,
    Gate::Operator,
    "/identities/{id}/permissions"
);
get_arm!(
    warm_eligibility,
    Gate::Operator,
    "/identities/{id}/warm-eligibility"
);
get_arm!(
    contact_check_decision,
    Gate::Operator,
    "/contact-checks/{id}"
);
get_arm!(import_report, Gate::Operator, "/imports/{id}");

/// `GET /match-reviews` — the queue. No path parameter (the shared review list carries both sides).
async fn list_match_reviews(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> Response {
    forward(
        &state,
        &claims,
        Gate::Operator,
        reqwest::Method::GET,
        "/match-reviews",
        None,
        None,
    )
    .await
}

post_id_arm!(identities_split, Gate::Operator, "/identities/{id}/split");
post_id_arm!(
    link_identifier,
    Gate::Operator,
    "/identities/{id}/identifiers"
);
post_id_arm!(
    request_erasure,
    Gate::Operator,
    "/identities/{id}/erasure-requests"
);
post_id_arm!(
    dismiss_match_review,
    Gate::Operator,
    "/match-reviews/{id}/dismiss"
);

// Admin-only: export, legal hold, release a hold, approve an erasure.
post_id_arm!(export_identity, Gate::Admin, "/identities/{id}/export");
post_id_arm!(
    place_legal_hold,
    Gate::Admin,
    "/identities/{id}/legal-holds"
);
post_id_arm!(release_legal_hold, Gate::Admin, "/legal-holds/{id}/release");
post_id_arm!(
    approve_erasure,
    Gate::Admin,
    "/erasure-requests/{id}/approve"
);

/// `POST /suppression-events` — a suppression (`suppressed`) is an operator action; a LIFT
/// (`unsuppressed`) is the consent service's `admin`-only operation, so it is gated here too by
/// reading the body's `event.action`.
async fn suppression_event(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return bad_body();
    };
    let action = body
        .pointer("/event/action")
        .and_then(Value::as_str)
        .unwrap_or("");
    let gate = if action == "unsuppressed" {
        Gate::Admin
    } else {
        Gate::Operator
    };
    forward(
        &state,
        &claims,
        gate,
        reqwest::Method::POST,
        "/suppression-events",
        None,
        Some(&body),
    )
    .await
}

/// `POST /identities/:id/identifiers/:identifier_id/unlink` — body is `{note}`.
async fn unlink_identifier(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path((id, identifier_id)): Path<(String, String)>,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let Some(id) = parse_uuid(&id) else {
        return invalid_id();
    };
    let Some(identifier_id) = parse_uuid(&identifier_id) else {
        return invalid_id();
    };
    let Ok(Json(body)) = body else {
        return bad_body();
    };
    let path = format!("/identities/{id}/identifiers/{identifier_id}/unlink");
    forward(
        &state,
        &claims,
        Gate::Operator,
        reqwest::Method::POST,
        &path,
        None,
        Some(&body),
    )
    .await
}

/// `GET /identities/:id/events` — the timeline. Pages with `before` + `before_id` + `limit`, which
/// are passed through as the service's own query parameters (`TimelineQuery`). The screen filters
/// by `item` itself, because the shared service's timeline query has no item filter.
async fn identity_events(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(id) = parse_uuid(&id) else {
        return invalid_id();
    };
    // Only the three documented parameters ever travel upstream; anything else is dropped so a
    // stray query string can never reach a deny_unknown_fields deserializer.
    let mut kept: Vec<String> = Vec::new();
    if let Some(q) = query {
        for pair in q.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            if matches!(k, "before" | "before_id" | "limit") && !v.is_empty() {
                kept.push(format!("{k}={v}"));
            }
        }
    }
    let q = if kept.is_empty() {
        None
    } else {
        Some(kept.join("&"))
    };
    forward(
        &state,
        &claims,
        Gate::Operator,
        reqwest::Method::GET,
        &format!("/identities/{id}/events"),
        q.as_deref(),
        None,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_roles_are_the_three_account_roles() {
        assert!(consent_admin_role("company_admin"));
        assert!(consent_admin_role("admin"));
        assert!(consent_admin_role("super_admin"));
        assert!(!consent_admin_role("user"));
        assert!(!consent_admin_role("business_user"));
        assert!(!consent_admin_role(""));
    }

    #[test]
    fn upstream_error_is_flattened_to_the_console_shape() {
        let upstream = json!({"error": {"code": "suppressed", "message": "The person opted out.", "retryable": false}});
        let flat = flatten_upstream_error(StatusCode::CONFLICT, upstream);
        assert_eq!(flat["error"], "The person opted out.");
        assert_eq!(flat["code"], "suppressed");
        assert_eq!(flat["upstream_status"], 409);
        assert!(flat["upstream"].is_object());
    }

    #[test]
    fn a_non_error_body_passes_through_untouched() {
        let ok = json!({"identity_id": "abc"});
        let same = flatten_upstream_error(StatusCode::OK, ok.clone());
        assert_eq!(same, ok);
    }

    #[test]
    fn a_bad_uuid_never_becomes_a_path_segment() {
        assert!(parse_uuid("../../admin").is_none());
        assert!(parse_uuid(&uuid::Uuid::from_u128(1).to_string()).is_some());
    }
}
