//! The ONE workspace host (David, 2027-01-01): `https://go.incentiveswift.com/<username>/...`.
//!
//! Every workspace page lives under the username as the FIRST PATH SEGMENT on one fixed host —
//! no per-workspace subdomain, no wildcard, no wildcard certificate. This middleware is the ONLY
//! place the prefix is read:
//!
//!   * `GET /<username>/<rest>` → the workspace that owns `username` is resolved from the path, the
//!     URI is rewritten to `/<rest>` (query kept) and the request continues with an INTERNAL host
//!     header `<username>.<base>` — so every existing page handler (which resolves the workspace
//!     from the Host) works unchanged and there is still ONE Host→workspace reader.
//!   * A first segment that is not a workspace username — an API path, an asset, a reserved word —
//!     passes through untouched.
//!   * An unknown username on the workspace host answers the branded 404; the bare host root
//!     answers the marketing site.
//!
//! An OLD subdomain link (`https://<label>.<base>/<path>`) is answered by the same handler: when
//! the label is a workspace's previous username (`workspace_username_history`), the visitor is
//! moved with one 301 to the new address.

use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// First path segments that are the APP's own (never a username): API, MCP, console doors and
/// nginx-served assets. A workspace can never claim one of these either (RESERVED_LABELS).
const PLATFORM_SEGMENTS: &[&str] = &[
    "api",
    "mcp",
    "admin",
    "app",
    "console",
    "assets",
    "static",
    "health",
    ".well-known",
    "upload",
];

/// `GET /<username>/<rest>` on the workspace host → the same request for that workspace.
pub async fn workspace_path(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let host = crate::subdomains::request_host(req.headers());

    // ── an OLD subdomain link moves to its new address in one hop ───────────────────────────────
    if let Some(label) = crate::subdomains::platform_label(&host) {
        if !crate::subdomains::is_workspace_host(&host) {
            let is_current = crate::subdomains::workspace_for_label(&state.db, &label)
                .await
                .ok()
                .flatten()
                .is_some();
            if !is_current {
                if let Ok(Some(current)) =
                    crate::subdomains::username_for_old_label(&state.db, &label).await
                {
                    let path = req.uri().path().trim_end_matches('/').to_string();
                    let path = if path.is_empty() {
                        "/".to_string()
                    } else {
                        path
                    };
                    let query = req
                        .uri()
                        .query()
                        .map(|q| format!("?{q}"))
                        .unwrap_or_default();
                    let target = format!(
                        "https://{}/{}{}{}",
                        crate::subdomains::workspace_host(),
                        current,
                        path,
                        query
                    );
                    return (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, target)])
                        .into_response();
                }
            }
            return next.run(req).await;
        }
    }

    if !crate::subdomains::is_workspace_host(&host) {
        return next.run(req).await;
    }

    // ── the workspace host: the username is the first path segment ──────────────────────────────
    let path = req.uri().path().to_string();
    let trimmed = path.trim_start_matches('/');
    let (username_raw, rest) = match trimmed.split_once('/') {
        Some((u, r)) => (u, r),
        None => (trimmed, ""),
    };
    let username = username_raw.to_ascii_lowercase();

    if username.is_empty() {
        return crate::workspace_redirect::moved(crate::workspace_redirect::MARKETING_URL)
            .into_response();
    }
    if PLATFORM_SEGMENTS.contains(&username.as_str())
        || username.contains('.')
        || username == "robots.txt"
    {
        return next.run(req).await;
    }

    match crate::subdomains::workspace_for_label(&state.db, &username).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            // A username nobody holds on this host: the branded 404, naming nobody.
            return (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "<!doctype html><meta charset=\"utf-8\"><title>Not found</title>\
                 <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:36rem;margin:4rem auto;padding:0 1rem\">\
                 <h1>Page not found</h1><p>This link is not live. Check the address you were given.</p></body>",
            )
                .into_response();
        }
        Err(e) => {
            tracing::warn!(error = %e, "workspace host: username lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, "Temporarily unavailable").into_response();
        }
    }

    // Rewrite to the page path and carry the workspace the way every handler already reads it:
    // the Host header. The prefix is gone, so the router and the page handlers see the same
    // request they have always seen.
    let new_path = format!("/{}", rest);
    let query = req
        .uri()
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    match format!("{new_path}{query}").parse() {
        Ok(uri) => *req.uri_mut() = uri,
        Err(_) => return (StatusCode::BAD_REQUEST, "Bad request").into_response(),
    }
    let internal = format!("{username}.{}", crate::subdomains::base_domain());
    if let Ok(v) = HeaderValue::from_str(&internal) {
        req.headers_mut().insert(header::HOST, v.clone());
        req.headers_mut().insert("x-forwarded-host", v);
    }
    next.run(req).await
}
