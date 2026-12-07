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
    response::{Html, IntoResponse},
};
use sqlx::Row;

pub async fn quiz_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<impl IntoResponse, AppError> {
    // Same resolution the API uses: a campaign that exists and is active, with a published version.
    let row = sqlx::query(
        "SELECT c.name, v.version_number FROM campaigns c
         JOIN quizzes q ON q.campaign_id = c.id
         JOIN quiz_versions v ON v.id = q.active_version_id
         WHERE c.slug = $1 AND c.status = 'active' AND q.tenant_id = c.account_id
         LIMIT 1",
    )
    .bind(&slug)
    .fetch_optional(&state.db)
    .await?;

    let (name, version_no) = match row {
        Some(r) => (
            r.get::<String, _>("name"),
            r.get::<i32, _>("version_number"),
        ),
        None => ("Quiz".to_string(), 0),
    };

    let html = include_str!("../www-app/quiz-player.html")
        .replace("__QUIZ_SLUG__", &esc(&slug))
        .replace("__QUIZ_NAME__", &esc(&name))
        .replace("__QUIZ_VERSION__", &version_no.to_string());

    Ok(Html(html))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
