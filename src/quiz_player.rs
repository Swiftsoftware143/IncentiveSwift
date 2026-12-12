//! Public quiz player — Stage 2. Serves `/q/<campaign slug>` and drives the versioned DAG.
//!
//! The page is deliberately thin: it fetches the PUBLISHED version (the same JSON the operator
//! published, via `/api/v1/quizzes/:slug/version`), walks the steps client-side for instant feedback,
//! then posts the answers to `/api/v1/quizzes/:slug/responses`, where the server re-walks the path
//! against the same version. The client can render faster, but it cannot decide what is valid.
//!
//! Lead capture happens at the end step ("optin"): first name, last name, email. The submit carries
//! them, and the response row is bound to the version the visitor actually saw.

use crate::error::AppError;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};
use sqlx::Row;

pub async fn quiz_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> Result<Response, AppError> {
    // ── Who is this Host? (kanban t_a3b25c31) ─────────────────────────────────────────────────
    // On `<sub>.incentiveswift.com` (or one of the account's verified custom domains) the player
    // serves ONLY that workspace's campaign. A foreign slug answers the same 404 as a slug that
    // does not exist, so a hostname can never be walked into another customer's quiz. On the
    // platform's own hosts `tenant` is `None` and the path-based surface behaves as before.
    let host = crate::subdomains::request_host(&headers);

    // The platform's own hosts never serve a customer quiz: point at the workspace address.
    if crate::subdomains::is_platform_host(&host) {
        if let Some((label, _)) = canonical_for(&state, &slug).await? {
            let target = format!(
                "https://{}.{}/q/{}",
                label,
                crate::subdomains::base_domain(),
                slug
            );
            return Ok(
                (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, target)]).into_response(),
            );
        }
        return Ok(not_found());
    }

    let Some(served) = crate::subdomains::resolve_host(&state.db, &host).await? else {
        return Ok(not_found());
    };
    let workspace = served.workspace_id;

    // Same resolution the API uses: a campaign that exists and is active, with a published version.
    let row = sqlx::query(
        "SELECT c.name, c.path, c.account_id, v.version_number, c.status, c.config
           FROM campaigns c
           JOIN quizzes q ON q.campaign_id = c.id
           JOIN quiz_versions v ON v.id = q.active_version_id
          WHERE c.slug = $1 AND c.status IN ('active', 'paused') AND q.tenant_id = c.account_id
            AND c.workspace_id = $2
          LIMIT 1",
    )
    .bind(&slug)
    .bind(workspace)
    .fetch_optional(&state.db)
    .await?;

    // A campaign that is not there on a WORKSPACE that IS there is a dead campaign link, not a
    // dead site (David, 2026-12-11): the visitor goes to the workspace's Redirect URL, or to the
    // marketing site when it has none. The platform's own hosts keep their branded 404 above.
    let Some(r) = row else {
        let target =
            crate::workspace_redirect::destination_for(&state.db, workspace, &host, uri.path())
                .await?;
        return Ok(crate::workspace_redirect::found(&target));
    };
    let (name, path, version_no, account_id, status, config) = (
        r.get::<String, _>("name"),
        r.get::<String, _>("path"),
        r.get::<i32, _>("version_number"),
        r.get::<uuid::Uuid, _>("account_id"),
        r.get::<String, _>("status"),
        r.get::<serde_json::Value, _>("config"),
    );

    // A paused quiz keeps its link and answers the owner's branded "paused" page (David,
    // 2026-12-11 — kanban t_3afd8d6a). A draft was never public, so it keeps the dead-link rule.
    if status != "active" {
        return Ok(crate::paused_page::render(
            &state,
            crate::paused_page::Paused {
                name: &name,
                surface: crate::public_badge::Surface::Quiz,
                config: &config,
                account_id,
            },
        )
        .await);
    }

    // The canonical address a customer shares is THEIR WORKSPACE's address, never the shared app
    // host (David, 2026-12-11).
    let canonical = match served.label.as_deref() {
        Some(label) => format!(
            "https://{}.{}/q/{}",
            label,
            crate::subdomains::base_domain(),
            path
        ),
        None => format!("https://{}/q/{}", host.trim_end_matches('.'), path),
    };
    let html = include_str!("../www-app/quiz-player.html")
        .replace("__QUIZ_SLUG__", &esc(&slug))
        .replace("__QUIZ_NAME__", &esc(&name))
        .replace("__QUIZ_VERSION__", &version_no.to_string())
        .replace("__QUIZ_CANONICAL__", &esc(&canonical));

    // The customer's page carries their own (blank when they have none) icon — never ours — and the
    // powered-by badge, whose plan gate is derived per request (fleet rule ARCHITECTURE 4.18).
    let html = crate::public_badge::strip_internal(&html);
    let html = html.replacen(
        "</head>",
        &format!("{}</head>", crate::public_badge::icon_tag(None)),
        1,
    );
    let show = crate::public_badge::shows_for(&state, account_id).await;
    let html = crate::public_badge::inject(&html, crate::public_badge::Surface::Quiz, show);

    Ok(Html(html).into_response())
}

async fn canonical_for(
    state: &AppState,
    ident: &str,
) -> Result<Option<(String, String)>, AppError> {
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT w.subdomain, c.path FROM campaigns c \
           JOIN workspaces w ON w.id = c.workspace_id \
          WHERE (c.slug = $1 OR lower(c.path) = lower($1)) AND c.status IN ('active', 'paused') \
            AND w.subdomain IS NOT NULL LIMIT 1",
    )
    .bind(ident)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Html(
            "<!doctype html><meta charset=\"utf-8\"><title>Not found</title>\
             <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:36rem;margin:4rem auto;padding:0 1rem\">\
             <h1>Quiz not found</h1><p>This link is not live. Check the address you were given.</p></body>"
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
