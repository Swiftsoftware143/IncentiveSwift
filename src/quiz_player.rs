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
    response::{Html, IntoResponse, Response},
};
use sqlx::Row;

pub async fn quiz_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, AppError> {
    // ── Who is this Host? (kanban t_a3b25c31) ─────────────────────────────────────────────────
    // On `<sub>.incentiveswift.com` (or one of the account's verified custom domains) the player
    // serves ONLY that workspace's campaign. A foreign slug answers the same 404 as a slug that
    // does not exist, so a hostname can never be walked into another customer's quiz. On the
    // platform's own hosts `tenant` is `None` and the path-based surface behaves as before.
    let host = crate::subdomains::request_host(&headers);
    let tenant = crate::subdomains::tenant_for_host(&state.db, &host)
        .await?
        .map(|t| t.tenant_id);

    // Same resolution the API uses: a campaign that exists and is active, with a published version.
    let row = sqlx::query(
        "SELECT c.name, v.version_number FROM campaigns c
         JOIN quizzes q ON q.campaign_id = c.id
         JOIN quiz_versions v ON v.id = q.active_version_id
         WHERE c.slug = $1 AND c.status = 'active' AND q.tenant_id = c.account_id
           AND ($2::uuid IS NULL OR c.account_id = $2)
         LIMIT 1",
    )
    .bind(&slug)
    .bind(tenant)
    .fetch_optional(&state.db)
    .await?;

    // A campaign that is not there is a 404, not a 200 stub: the page used to render an empty
    // "Quiz" shell, which told an entrant (and a scanner) that the address exists.
    let Some(r) = row else {
        return Ok((
            axum::http::StatusCode::NOT_FOUND,
            Html(
                "<!doctype html><meta charset=\"utf-8\"><title>Not found</title>\
                 <body style=\"font:16px/1.6 system-ui,sans-serif;max-width:36rem;margin:4rem auto;padding:0 1rem\">\
                 <h1>Quiz not found</h1><p>This link is not live. Check the address you were given.</p></body>"
                    .to_string(),
            ),
        )
            .into_response());
    };
    let (name, version_no) = (
        r.get::<String, _>("name"),
        r.get::<i32, _>("version_number"),
    );

    // The canonical address a customer shares is THEIR OWN host, never the shared app host.
    let canonical = format!("https://{}/q/{}", host.trim_end_matches('.'), slug);
    let html = include_str!("../www-app/quiz-player.html")
        .replace("__QUIZ_SLUG__", &esc(&slug))
        .replace("__QUIZ_NAME__", &esc(&name))
        .replace("__QUIZ_VERSION__", &version_no.to_string())
        .replace("__QUIZ_CANONICAL__", &esc(&canonical));

    Ok(Html(html).into_response())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
