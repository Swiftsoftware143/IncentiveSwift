//! The customer's own hostname, served.
//!
//! Fleet rule (David 2026-12-08, "nothing decorative"): the request path must READ what the console
//! writes. This module is that reader for a tenant's front door:
//!
//! * `<workspace>.incentiveswift.com/` and a verified custom domain's `/` resolve to ONE workspace
//!   through [`crate::subdomains::resolve_host`];
//! * that workspace's **home campaign** answers the bare root — its public page while the campaign
//!   is active, and `https://incentiveswift.com/` when it is unpicked, paused or deleted (David,
//!   2026-12-12, kanban t_eb21abda). The **Redirect URL** no longer decides the root: it answers
//!   dead/expired campaign links (David, 2026-12-11, kanban t_a3b25c31);
//! * a label on our own suffix that nobody holds is a dead link and goes to the marketing site;
//! * a host that belongs to nobody at all answers one branded 404 naming no workspace, so an
//!   unknown domain can never borrow another tenant's page.
//!
//! Unknown paths on an existing workspace are handled by the router fallback in `src/main.rs`,
//! with the same destination rule; `/api/*` is never redirected.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use crate::error::AppError;
use crate::state::AppState;

/// `GET /` — the front door of whichever workspace owns this Host.
///
/// The HOME CAMPAIGN decides it (kanban t_eb21abda): the campaign's public page while it is active,
/// and the marketing page when nothing is picked, or the picked campaign is paused or gone. The
/// Redirect URL is not consulted here — it answers dead links (see `src/main.rs::public_fallback`).
pub async fn root_page(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let host = request_host(&headers);
    match crate::subdomains::resolve_host(&state.db, &host).await? {
        Some(served) => {
            let target = crate::workspace_redirect::root_destination_for(
                &state.db,
                served.workspace_id,
                &host,
            )
            .await?;
            Ok(crate::workspace_redirect::found(&target))
        }
        // Nobody holds this label on our suffix: the link is dead, the platform still exists.
        None if crate::subdomains::platform_label(&host).is_some() => Ok(
            crate::workspace_redirect::found(crate::workspace_redirect::MARKETING_URL),
        ),
        None => Ok((StatusCode::NOT_FOUND, Html(UNKNOWN_HOST_PAGE.to_string())).into_response()),
    }
}

/// The request's own host, preferring the proxy's `X-Forwarded-Host` over `Host`.
pub(crate) fn request_host(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(axum::http::header::HOST))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

/// One branded page for an address that belongs to nobody. It names no workspace, no tenant count
/// and no platform detail - a probe learns only "this host is not served".
pub(crate) const UNKNOWN_HOST_PAGE: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Not found</title>
<style>body{font:16px/1.6 system-ui,sans-serif;max-width:34rem;margin:4rem auto;padding:0 1rem;color:#1e293b}</style>
</head><body><h1>This address is not set up</h1>
<p>No site is served here yet. If you were given this link, ask the business that sent it for their address.</p>
</body></html>"#;
