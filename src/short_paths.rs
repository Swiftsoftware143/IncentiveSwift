//! The letter folders (`/q/`, `/w/`, `/c/`, `/r/`, `/g/`, `/p/`, `/m/`, `/f/`, `/h/`, `/n/`,
//! `/e/`) — ONE handler for the whole map (David, 2027-01-01).
//!
//! The folder decides which page is served, and the campaign's OWN mechanic must agree with it:
//! a link that names the wrong folder (an old `/q/` pasted onto a spin wheel) answers a 301 to
//! the campaign's real address rather than a page that would refuse to play. Every shape the
//! customer shares is therefore either the right page or a permanent move to it — never a dead
//! end.
//!
//! The map itself lives in [`crate::campaign_paths`]; this file only routes.

use crate::campaign_paths;
use crate::error::AppError;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

/// `GET /<letter>/:slug` for every folder in the map.
pub async fn short_campaign(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response, AppError> {
    let letter = uri
        .path()
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    serve(&state, &letter, slug, headers, uri).await
}

/// Route one `<letter>/<slug>` request to the page that serves it, or move it to the right one.
pub async fn serve(
    state: &AppState,
    letter: &str,
    slug: String,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response, AppError> {
    // Only a verified host walks its own campaigns. The platform's own hosts (and an unknown one)
    // are handed to the page, which already answers 301-to-workspace or a branded 404.
    let host = crate::subdomains::request_host(&headers);
    if !crate::subdomains::is_platform_host(&host) {
        if let Some(served) = crate::subdomains::resolve_host(&state.db, &host).await? {
            if let Some((path, mechanic)) =
                campaign_paths::resolve_in_workspace(&state.db, served.workspace_id, &slug).await?
            {
                if !campaign_paths::serves(letter, &mechanic) {
                    // The campaign is real but lives in another folder: move the visitor there.
                    // On the workspace host the target is ABSOLUTE — a relative path would drop
                    // the /<username> segment. On a custom domain the host itself names the
                    // workspace, so the relative path is right.
                    let target = match served.label.as_deref() {
                        Some(label) => crate::subdomains::campaign_url(label, &mechanic, &path),
                        None => campaign_paths::public_path(&mechanic, &path),
                    };
                    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
                    return Ok(permanent(&format!("{target}{query}")));
                }
            }
        }
    }

    match letter {
        "q" => crate::quiz_player::quiz_page(State(state.clone()), Path(slug), headers, uri).await,
        "g" => crate::campaign_gallery::gallery_page(State(state.clone()), Path(slug), headers)
            .await
            .map(IntoResponse::into_response),
        _ => crate::play_page::play_page(State(state.clone()), Path(slug), headers, uri).await,
    }
}

fn permanent(target: &str) -> Response {
    (
        StatusCode::MOVED_PERMANENTLY,
        [(axum::http::header::LOCATION, target)],
    )
        .into_response()
}
