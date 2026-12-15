//! Judged contests — a public gallery of entries with votes, and the ranked result for the operator.
//!
//! WHY (David 2026-12-02): the app could pick a winner at random (raffle) and could rank points
//! (leaderboard), but it had no way to run a SKILL contest — no gallery, no votes, no tally. This is
//! that missing arm, built the same way as everything else here: settings in a row, results computed
//! from real events, and a screen on both sides (entrant votes, operator reads the tally).
//!
//! VOTER IDENTITY is one hashed key, never a second address book: sha256 of the lowercased email
//! when the voter gives one, else the client IP. `votes_per_voter` is enforced per campaign.

use crate::anti_fraud;
use crate::error::AppError;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{Html, IntoResponse},
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

async fn campaign_id(
    state: &AppState,
    slug: &str,
    tenant: Option<Uuid>,
) -> Result<(Uuid, String), AppError> {
    // A tenant host may only open ITS OWN campaign (kanban t_a3b25c31): on
    // `<sub>.incentiveswift.com` a slug belonging to another workspace answers the same 404 as a
    // slug that does not exist, so a hostname can never be walked into another customer's pages.
    let row = sqlx::query(
        "SELECT id, name FROM campaigns \
          WHERE slug = $1 AND status = 'active' \
            AND ($2::uuid IS NULL OR workspace_id = $2)",
    )
    .bind(slug)
    .bind(tenant)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".into()))?;
    Ok((row.get("id"), row.get("name")))
}

pub async fn settings(db: &sqlx::PgPool, cid: Uuid) -> Result<(bool, i32), AppError> {
    let r = sqlx::query(
        "SELECT enabled, votes_per_voter FROM campaign_gallery_settings WHERE campaign_id = $1",
    )
    .bind(cid)
    .fetch_optional(db)
    .await?;
    Ok(r.map(|r| (r.get("enabled"), r.get("votes_per_voter")))
        .unwrap_or((false, 1)))
}

/// The gallery rows: one per entry, newest first, with the vote count and the entrant's first name.
pub async fn standings(db: &sqlx::PgPool, cid: Uuid) -> Result<Vec<Value>, AppError> {
    let rows = sqlx::query(
        r#"SELECT e.id, ct.first_name, e.outcome, e.created_at,
                  (SELECT COUNT(*) FROM campaign_gallery_votes v WHERE v.entry_id = e.id) AS votes
           FROM entries e LEFT JOIN contacts ct ON ct.id = e.contact_id
           WHERE e.campaign_id = $1
           ORDER BY votes DESC, e.created_at ASC"#,
    )
    .bind(cid)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "entry_id": r.get::<Uuid, _>("id"),
                "name": r.get::<Option<String>, _>("first_name").unwrap_or_else(|| "Entrant".into()),
                "outcome": r.get::<Option<String>, _>("outcome"),
                "votes": r.get::<i64, _>("votes"),
            })
        })
        .collect())
}

/// GET /api/v1/campaigns/{slug}/gallery — PUBLIC JSON.
pub async fn get_gallery(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, AppError> {
    let tenant = tenant_scope(&state, &headers).await?;
    let (cid, name) = campaign_id(&state, &slug, tenant).await?;
    let (enabled, per_voter) = settings(&state.db, cid).await?;
    Ok(Json(json!({
        "campaign": name,
        "enabled": enabled,
        "votes_per_voter": per_voter,
        "entries": if enabled { standings(&state.db, cid).await? } else { vec![] },
        "guide": "A judged contest: entrants appear here, people vote, and the tally decides the winner. Turn it on and set how many votes each person gets.",
    })))
}

/// POST /api/v1/campaigns/{slug}/gallery/{entry_id}/vote — PUBLIC vote.
#[derive(serde::Deserialize)]
pub struct VoteBody {
    /// Optional: an address makes the vote attributable and stops one person voting twice.
    #[serde(default)]
    pub email: Option<String>,
}

pub async fn cast_vote(
    State(state): State<AppState>,
    Path((slug, entry_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<VoteBody>,
) -> Result<Json<Value>, AppError> {
    // Same door guard as every other public capture: a vote is a write and a script magnet.
    anti_fraud::guard_capture("gallery_vote", &headers, body.email.as_deref())?;

    let tenant = tenant_scope(&state, &headers).await?;
    let (cid, _) = campaign_id(&state, &slug, tenant).await?;
    let (enabled, per_voter) = settings(&state.db, cid).await?;
    if !enabled {
        return Err(AppError::BadRequest(
            "This campaign's gallery is not open for voting.".into(),
        ));
    }
    let eid =
        Uuid::parse_str(&entry_id).map_err(|_| AppError::BadRequest("Invalid entry id".into()))?;

    // The entry must belong to THIS campaign — a foreign id is a 404, never a write.
    let owns: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM entries WHERE id = $1 AND campaign_id = $2)",
    )
    .bind(eid)
    .bind(cid)
    .fetch_one(&state.db)
    .await?;
    if !owns {
        return Err(AppError::NotFound(
            "That entry is not in this campaign.".into(),
        ));
    }

    let voter_key = match body
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(email) => format!("email:{}", sha256_hex(&email.to_ascii_lowercase())),
        None => format!("ip:{}", anti_fraud::client_ip(&headers)),
    };

    if per_voter > 0 {
        let used: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM campaign_gallery_votes WHERE campaign_id = $1 AND voter_key = $2",
        )
        .bind(cid)
        .bind(&voter_key)
        .fetch_one(&state.db)
        .await?;
        if used >= per_voter as i64 {
            return Err(AppError::BadRequest(format!(
                "You have used all {per_voter} of your votes."
            )));
        }
    }

    sqlx::query(
        "INSERT INTO campaign_gallery_votes (campaign_id, entry_id, voter_key) VALUES ($1,$2,$3)",
    )
    .bind(cid)
    .bind(eid)
    .bind(&voter_key)
    .execute(&state.db)
    .await?;

    let votes: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM campaign_gallery_votes WHERE entry_id = $1")
            .bind(eid)
            .fetch_one(&state.db)
            .await?;

    Ok(Json(json!({ "voted": true, "votes": votes })))
}

/// PUT /api/v1/campaigns/{slug}/gallery — operator settings.
#[derive(serde::Deserialize)]
pub struct GalleryBody {
    pub enabled: bool,
    #[serde(default = "one")]
    pub votes_per_voter: i32,
}
fn one() -> i32 {
    1
}

/// The shared gallery-settings write: the ONE function the REST `put_settings` handler and the MCP
/// `set_gallery` tool both call, so the two doors can never disagree on validation or the row shape.
pub async fn set_settings(
    db: &sqlx::PgPool,
    cid: Uuid,
    enabled: bool,
    votes_per_voter: i32,
) -> Result<(), AppError> {
    if votes_per_voter < 0 {
        return Err(AppError::BadRequest(
            "Votes per person cannot be negative.".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO campaign_gallery_settings (campaign_id, enabled, votes_per_voter, updated_at)
         VALUES ($1,$2,$3, now())
         ON CONFLICT (campaign_id) DO UPDATE SET
           enabled = excluded.enabled, votes_per_voter = excluded.votes_per_voter, updated_at = now()",
    )
    .bind(cid)
    .bind(enabled)
    .bind(votes_per_voter)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn put_settings(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<GalleryBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    set_settings(&state.db, campaign.id, body.enabled, body.votes_per_voter).await?;
    Ok(Json(json!({ "saved": true })))
}

/// GET /api/v1/campaigns/{slug}/gallery/results — operator tally (ranked, with counts).
pub async fn results(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let rows = standings(&state.db, campaign.id).await?;
    Ok(Json(json!({ "campaign": campaign.name, "results": rows })))
}

/// GET /gallery/{slug} — PUBLIC page an entrant opens to vote.
pub async fn gallery_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AppError> {
    let tenant = tenant_scope(&state, &headers).await?;
    let (cid, name) = campaign_id(&state, &slug, tenant).await?;
    // The badge's plan gate is the OWNING ACCOUNT's entitlement (fleet rule ARCHITECTURE 4.18).
    let account_id: Uuid = sqlx::query_scalar("SELECT account_id FROM campaigns WHERE id = $1")
        .bind(cid)
        .fetch_one(&state.db)
        .await?;
    let (enabled, per_voter) = settings(&state.db, cid).await?;
    let rows = if enabled {
        standings(&state.db, cid).await?
    } else {
        vec![]
    };
    let mut body = String::new();
    body.push_str(&format!("<h1>{}</h1>", esc(&name)));
    if !enabled {
        body.push_str("<p>Voting is not open for this campaign yet.</p>");
    } else {
        body.push_str(&format!(
            "<p class=\"hint\">Each person gets {} vote(s).</p>",
            if per_voter > 0 {
                per_voter.to_string()
            } else {
                "unlimited".into()
            }
        ));
        body.push_str("<ol class=\"gallery\">");
        for r in &rows {
            body.push_str(&format!(
                "<li><div class=\"who\">{}</div><div class=\"votes\">{} vote(s)</div>\
                 <button data-entry=\"{}\" class=\"vote\">Vote</button></li>",
                esc(r["name"].as_str().unwrap_or("Entrant")),
                r["votes"].as_i64().unwrap_or(0),
                esc(r["entry_id"].as_str().unwrap_or(""))
            ));
        }
        body.push_str("</ol>");
    }
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{name}</title><style>body{{font:16px/1.6 system-ui,sans-serif;max-width:44rem;margin:2rem auto;padding:0 1rem}}\
         li{{margin:.6rem 0;display:flex;gap:.75rem;align-items:center}}li .who{{flex:1}}\
         .vote{{background:#2563eb;color:#fff;border:0;border-radius:.4rem;padding:.35rem .8rem;cursor:pointer}}\
         .hint{{color:#64748b;font-size:14px}}</style></head><body>{body}\
         <script>document.querySelectorAll('.vote').forEach(function(b){{b.addEventListener('click',function(){{\
         fetch('/api/v1/campaigns/{slug}/gallery/'+b.dataset.entry+'/vote',{{method:'POST',headers:{{'content-type':'application/json'}},body:'{{}}'}})\
         .then(function(r){{return r.json()}}).then(function(d){{ if(d.votes!==undefined){{b.previousElementSibling.textContent=d.votes+' vote(s)';}} else {{alert(d.error||'Vote failed');}} }});}});}});</script>\
         </body></html>"
    );
    // The customer's page carries their own (blank when they have none) icon — never ours — and the
    // powered-by badge, whose plan gate is derived per request.
    let html = html.replacen(
        "</head>",
        &format!("{}</head>", crate::public_badge::icon_tag(None)),
        1,
    );
    let show = crate::public_badge::shows_for(&state, account_id).await;
    let html = crate::public_badge::inject(&html, crate::public_badge::Surface::Gallery, show);
    Ok(Html(html))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// sha256 hex without pulling a new dependency: the app already ships a hasher for tokens.
fn sha256_hex(input: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    format!("{:x}", h.finalize())
}

/// The tenant a request's OWN Host names, for the public gallery arms (kanban t_a3b25c31).
/// `None` on the platform's own hosts keeps the path-based surface working exactly as before.
/// The scope is the WORKSPACE (David, 2026-12-11), not the account: two workspaces of one business
/// may not see each other's campaigns.
async fn tenant_scope(state: &AppState, headers: &HeaderMap) -> Result<Option<Uuid>, AppError> {
    let host = crate::subdomains::request_host(headers);
    Ok(crate::subdomains::resolve_host(&state.db, &host)
        .await?
        .map(|t| t.workspace_id))
}
