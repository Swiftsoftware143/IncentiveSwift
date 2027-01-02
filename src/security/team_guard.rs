//! Team-seat guard middleware (David, 2027-01-02).
//!
//! A team member's session is minted by `auth::login` with the OWNER account as its tenant plus
//! three claims: `mbr` (member account id), `mrole` (`admin` | `editor` | `viewer`) and `mlim`
//! (the limits object). This middleware enforces the role against the request and carries the
//! member context in a task-local so limits can be applied where the action happens.
//!
//! Rules:
//! * `viewer` — GET/HEAD/OPTIONS only. Any write is refused with the sentence below.
//! * `editor` — everything except the owner-only surfaces (billing/plans/credits, payment
//!   settings, API keys, provider keys, account settings and team seats).
//! * `admin` — everything (still refused on `/api/v1/team` by the handler's own owner check:
//!   only the workspace owner assigns seats).
//! * the owner (no `mbr` claim) and every non-session credential pass straight through.
//!
//! MOUNTING: outer layer inside the router's global layers so `next.run(req)` carries the
//! task-local into every handler. A refused request is never handed to a handler.

use crate::state::AppState;
use crate::team_ctx::MemberCtx;
use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use uuid::Uuid;

/// Surfaces only the workspace owner (or a platform admin) may use. An `editor` seat gets the
/// refusal; the owner never reaches this check.
const OWNER_ONLY_PREFIXES: &[&str] = &[
    "/api/v1/credits",
    "/api/v1/plans",
    "/api/v1/payment-processors",
    "/api/v1/payment-webhooks",
    "/api/v1/team",
    "/api/v1/api-keys",
    "/api/v1/api-key-events",
    "/api/v1/provider-keys",
    "/api/v1/settings",
    "/api/v1/account",
    "/api/v1/admin",
    "/api/v1/subdomain-available",
    "/api/v1/marketing-boost",
    "/api/v1/integration",
    "/api/v1/integration-targets",
];

fn is_owner_only(path: &str) -> bool {
    OWNER_ONLY_PREFIXES.iter().any(|p| {
        path == *p || path.starts_with(&format!("{p}/")) || path.starts_with(&format!("{p}?"))
    })
}

fn refusal(msg: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "code": 403, "error": msg })),
    )
        .into_response()
}

pub async fn team_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    if let Some(token) = token {
        if let Ok(claims) = crate::security::jwt::verify_jwt(token, &state.config.jwt_secret) {
            if let Some(member_id) = claims.mbr.clone() {
                let role = claims.mrole.clone().unwrap_or_else(|| "viewer".to_string());
                let limits = claims.mlim.clone().unwrap_or(serde_json::Value::Null);

                let read_only = matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
                if role == "viewer" && !read_only {
                    return refusal(
                        "This is a view-only team seat — it can look at the workspace but not change anything.",
                    );
                }
                if role == "editor" && is_owner_only(&path) {
                    return refusal(
                        "This team seat is an editor — billing, keys, settings and team seats belong to the workspace owner.",
                    );
                }
                if let Ok(id) = Uuid::parse_str(&member_id) {
                    let ctx = MemberCtx {
                        member_id: id,
                        role,
                        limits,
                    };
                    return crate::team_ctx::with_member(ctx, next.run(req)).await;
                }
            }
        }
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_only_prefixes_are_segment_bounded() {
        assert!(is_owner_only("/api/v1/team"));
        assert!(is_owner_only("/api/v1/team/invite"));
        assert!(is_owner_only("/api/v1/settings/email"));
        assert!(is_owner_only("/api/v1/credits/top-up"));
        // A path that merely STARTS with the same letters is not the surface.
        assert!(!is_owner_only("/api/v1/teamwork"));
        assert!(!is_owner_only("/api/v1/campaigns"));
        assert!(!is_owner_only("/api/v1/plansomething"));
    }
}
