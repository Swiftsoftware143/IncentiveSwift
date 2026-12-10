//! Public campaign player — served by the APP so a tenant host can scope it.
//!
//! Until this module, `/play/<slug>` existed only as an nginx static file on
//! `app.incentiveswift.com`: the app host answered 200 for every customer's link, while a
//! customer's OWN host (`<subdomain>.incentiveswift.com`, or a verified custom domain) proxied
//! `/play/…` to the app, which mounted no such route and answered 404. Measured 2026-12-10:
//! `app.incentiveswift.com/play/demo-spin-to-win-de17ae96` = 200 but
//! `swiftsoftware143-54c06ed4.incentiveswift.com/play/<same slug>` = 404.
//!
//! This handler is that route. It uses [`crate::subdomains::tenant_for_host`], the one Host ->
//! tenant resolver the quiz player, gallery, rules page and public home already use, so a campaign
//! plays on the customer's own address and NOWHERE else:
//!
//! * tenant host + a campaign belonging to that tenant -> the player shell (200);
//! * tenant host + a slug owned by someone else, or not live -> the same branded 404 as a slug
//!   that does not exist, so a hostname can never be walked into another customer's campaign;
//! * no tenant (the platform's own hosts) -> the shell exactly as the static file answers today,
//!   so every link already handed out keeps working.
//!
//! The page itself is unchanged: it reads the slug from the path and talks only to the public
//! `/api/v1/play/…` contracts. `campaigns.slug` is globally unique, so the payload it fetches is
//! necessarily the campaign the Host was checked against.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
};
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;

/// `GET /play/:slug` — the customer's campaign player on the Host it was asked for.
pub async fn play_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, AppError> {
    let host = crate::subdomains::request_host(&headers);
    let tenant = crate::subdomains::tenant_for_host(&state.db, &host)
        .await?
        .map(|t| t.tenant_id);

    if let Some(tenant_id) = tenant {
        // Scoped to the Host's tenant. A slug that belongs to another account, or is not live,
        // answers exactly what a slug that does not exist answers: no cross-account play, and no
        // oracle telling a stranger that the slug exists somewhere else.
        let owned: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM campaigns
              WHERE slug = $1 AND status = 'active' AND account_id = $2
              LIMIT 1",
        )
        .bind(&slug)
        .bind(tenant_id)
        .fetch_optional(&state.db)
        .await?;
        if owned.is_none() {
            return Ok(not_found());
        }
    }
    // On the platform's own hosts `tenant` is `None` and the shell is served exactly as the
    // nginx static file serves it (the page's own fetch reports a missing campaign): the shared
    // host keeps every link already handed out.

    // The address this campaign should be shared as: the Host it is being played on. The static
    // file carries no canonical, so inject one rather than editing the shared shell (which is
    // also copied verbatim to the nginx root).
    let canonical = format!("https://{}/play/{}", host.trim_end_matches('.'), slug);
    let html = include_str!("../www-app/play.html").replace(
        "<title>Play</title>",
        &format!(
            "<title>Play</title>\n<link rel=\"canonical\" href=\"{}\">",
            esc(&canonical)
        ),
    );
    Ok(Html(html).into_response())
}

/// One branded 404 for "no such slug" and "not yours" alike — it names no workspace.
fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html(
            "<!doctype html><meta charset=\"utf-8\"><title>Not found</title>\
             <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:36rem;margin:4rem auto;padding:0 1rem\">\
             <h1>Campaign not found</h1><p>This link is not live. Check the address you were given.</p></body>"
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
