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

pub(crate) async fn campaign_id(
    state: &AppState,
    slug: &str,
    tenant: Option<Uuid>,
) -> Result<(Uuid, String, Uuid), AppError> {
    // A tenant host may only open ITS OWN campaign (kanban t_a3b25c31): on
    // `<sub>.incentiveswift.com` a slug belonging to another workspace answers the same 404 as a
    // slug that does not exist, so a hostname can never be walked into another customer's pages.
    let row = sqlx::query(
        "SELECT id, name, account_id FROM campaigns \
          WHERE slug = $1 AND status = 'active' \
            AND ($2::uuid IS NULL OR workspace_id = $2)",
    )
    .bind(slug)
    .bind(tenant)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".into()))?;
    Ok((row.get("id"), row.get("name"), row.get("account_id")))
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

/// The PUBLIC gallery rows: one per APPROVED entry, most votes first, with the photo when the
/// entry has one (`photo_url` is the token-signed address the app minted for that entry).
pub async fn standings(db: &sqlx::PgPool, cid: Uuid) -> Result<Vec<Value>, AppError> {
    gallery_rows(db, cid, Some("approved"), false).await
}

/// Every entry of a campaign in ANY moderation state — the operator's own view (results screen).
/// Same row shape as [`standings`] plus the entrant's `contact_id`, which only the operator needs:
/// it feeds the "Award a reward" action on the tally (kanban t_3d47ac22).
pub async fn all_entries(db: &sqlx::PgPool, cid: Uuid) -> Result<Vec<Value>, AppError> {
    gallery_rows(db, cid, None, true).await
}

async fn gallery_rows(
    db: &sqlx::PgPool,
    cid: Uuid,
    only_status: Option<&str>,
    with_contact: bool,
) -> Result<Vec<Value>, AppError> {
    let rows = sqlx::query(
        r#"SELECT e.id, ct.first_name, e.outcome, e.created_at, e.photo_r2_key, e.photo_alt,
                  e.moderation_status, e.moderation_reason, e.contact_id,
                  (SELECT COUNT(*) FROM campaign_gallery_votes v WHERE v.entry_id = e.id) AS votes
           FROM entries e LEFT JOIN contacts ct ON ct.id = e.contact_id
           WHERE e.campaign_id = $1 AND ($2::text IS NULL OR e.moderation_status = $2)
           ORDER BY votes DESC, e.created_at ASC"#,
    )
    .bind(cid)
    .bind(only_status)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let id: Uuid = r.get("id");
            let key: Option<String> = r.get("photo_r2_key");
            let mut row = json!({
                "entry_id": id,
                "name": r.get::<Option<String>, _>("first_name").unwrap_or_else(|| "Entrant".into()),
                "outcome": r.get::<Option<String>, _>("outcome"),
                "votes": r.get::<i64, _>("votes"),
                "caption": r.get::<Option<String>, _>("photo_alt").unwrap_or_default(),
                "photo_url": key.as_ref().map(|_| crate::campaign_gallery_photo::photo_url(id)),
                "moderation_status": r.get::<String, _>("moderation_status"),
                "moderation_reason": r.get::<Option<String>, _>("moderation_reason"),
                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            });
            if with_contact {
                row["contact_id"] = json!(r.get::<Uuid, _>("contact_id"));
            }
            row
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
    let (cid, name, account_id) = campaign_id(&state, &slug, tenant).await?;
    let (enabled, per_voter) = settings(&state.db, cid).await?;
    let participation = crate::campaign_participation::settings(&state.db, cid, account_id).await?;
    Ok(Json(json!({
        "campaign": name,
        "enabled": enabled,
        "votes_per_voter": per_voter,
        "participation_reward": participation.to_json(),
        "entries": if enabled { standings(&state.db, cid).await? } else { vec![] },
        "guide": "A judged photo contest: people enter with a photo, an operator approves each photo before it is public, people vote, and the tally decides the winner. Turn it on and set how many votes each person gets.",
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
    let (cid, _, _) = campaign_id(&state, &slug, tenant).await?;
    let (enabled, per_voter) = settings(&state.db, cid).await?;
    if !enabled {
        return Err(AppError::BadRequest(
            "This campaign's gallery is not open for voting.".into(),
        ));
    }
    let eid =
        Uuid::parse_str(&entry_id).map_err(|_| AppError::BadRequest("Invalid entry id".into()))?;

    // The entry must belong to THIS campaign — a foreign id is a 404, never a write — and only an
    // APPROVED entry is public enough to be voted on: a photo awaiting moderation (or a rejected
    // one) cannot collect votes.
    let status: Option<String> = sqlx::query_scalar(
        "SELECT moderation_status FROM entries WHERE id = $1 AND campaign_id = $2",
    )
    .bind(eid)
    .bind(cid)
    .fetch_optional(&state.db)
    .await?;
    match status.as_deref() {
        Some("approved") => {}
        Some("pending") => return Err(AppError::BadRequest(
            "This entry is waiting for the organiser to approve it, so it cannot be voted on yet."
                .into(),
        )),
        _ => {
            return Err(AppError::NotFound(
                "That entry is not in this campaign.".into(),
            ))
        }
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
    /// Automatic participation reward (kanban t_5952bfee). The three fields travel together from
    /// the console; a caller that sends none of them leaves the contest's participation settings
    /// untouched (the MCP `set_gallery` tool relies on that for its optional args).
    #[serde(default)]
    pub participation_reward_enabled: Option<bool>,
    #[serde(default)]
    pub participation_reward_id: Option<Uuid>,
    #[serde(default)]
    pub participation_reward_cap: Option<i32>,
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
    if body.participation_reward_enabled.is_some()
        || body.participation_reward_id.is_some()
        || body.participation_reward_cap.is_some()
    {
        crate::campaign_participation::set_participation(
            &state.db,
            campaign.id,
            campaign.account_id,
            body.participation_reward_enabled.unwrap_or(false),
            body.participation_reward_id,
            body.participation_reward_cap,
        )
        .await?;
    }
    Ok(Json(json!({ "saved": true })))
}

/// GET /api/v1/campaigns/{slug}/gallery/results — operator tally (ranked, with counts).
///
/// `results` is the ranked tally of APPROVED entries only (what the public gallery ranks and what
/// the winner is decided on); `pending` is the moderation queue (new photo entries, not yet
/// public); `rejected` keeps the refused photos with the operator's reason.
pub async fn results(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = crate::handlers::campaigns::campaign_for_caller(&state, &slug, &user).await?;
    let rows = all_entries(&state.db, campaign.id).await?;
    // Which entries have already been paid a bank reward BY HAND (kanban t_3d47ac22) — the tally
    // shows the code beside the winner so the operator can see at a glance who is paid and who is
    // not. Automatic participation rewards are shown separately below, so a row that already got
    // its participation card still offers the manual door for the grand prize.
    let paid = awarded_by_entry(&state.db, &user.account_id, campaign.id).await?;
    // Automatic participation rewards (kanban t_5952bfee): the latest attempt per entry plus a
    // paid / out-of-stock count, so an out-of-stock attempt is visible on the screen.
    let participation =
        crate::campaign_participation::settings(&state.db, campaign.id, campaign.account_id)
            .await?;
    let part_rows = crate::campaign_participation::deliveries_by_entry(
        &state.db,
        campaign.account_id,
        campaign.id,
    )
    .await?;
    let mut part_by_entry: std::collections::HashMap<Uuid, (String, String)> =
        std::collections::HashMap::new();
    for (e, code, st) in &part_rows {
        part_by_entry
            .entry(*e)
            .or_insert_with(|| (code.clone(), st.clone()));
    }
    let refused = |st: &str| matches!(st, "out_of_stock" | "denied" | "failed");
    let part_summary = json!({
        "enabled": participation.enabled,
        "reward_id": participation.reward_id,
        "reward_name": participation.reward_name,
        "reward_id_in_use": participation.reward_id.or(participation.default_reward_id),
        "reward_name_in_use": participation.reward_name.clone().or(participation.default_reward_name.clone()),
        "cap": participation.cap,
        "paid": part_rows.iter().filter(|(_, _, st)| !refused(st)).count(),
        "out_of_stock": part_rows.iter().filter(|(_, _, st)| st == "out_of_stock").count(),
    });
    let decorate = |mut r: Value| -> Value {
        let id = r
            .get("entry_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(id) = id.as_deref() {
            if let Ok(eid) = Uuid::parse_str(id) {
                if let Some((code, st)) = part_by_entry.get(&eid) {
                    r["participation_status"] = json!(st);
                    r["participation_code"] = json!(code);
                }
            }
            if let Some(code) = paid
                .iter()
                .find(|(e, _)| e.to_string() == id)
                .map(|(_, c)| c)
            {
                r["awarded_code"] = json!(code);
            }
        }
        r
    };
    let pick = |want: &str| -> Vec<Value> {
        rows.iter()
            .filter(|r| r["moderation_status"].as_str() == Some(want))
            .cloned()
            .map(decorate)
            .collect()
    };
    Ok(Json(json!({
        "campaign": campaign.name,
        "participation": part_summary,
        "results": pick("approved"),
        "pending": pick("pending"),
        "rejected": pick("rejected"),
    })))
}

/// Entry -> latest reward code paid for that entry, inside this account and campaign.
async fn awarded_by_entry(
    db: &sqlx::PgPool,
    account_id: &str,
    campaign_id: Uuid,
) -> Result<Vec<(Uuid, String)>, AppError> {
    let Ok(tenant_id) = Uuid::parse_str(account_id) else {
        return Ok(vec![]);
    };
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT d.entry_id, d.code \
           FROM reward_deliveries d JOIN entries e ON e.id = d.entry_id \
          WHERE e.campaign_id = $1 AND d.tenant_id = $2 \
            AND d.status NOT IN ('out_of_stock','denied','failed') \
            AND COALESCE(d.rendered->>'award_source', 'operator') <> 'participation' \
          ORDER BY d.created_at DESC",
    )
    .bind(campaign_id)
    .bind(tenant_id)
    .fetch_all(db)
    .await?;
    let mut out: Vec<(Uuid, String)> = Vec::new();
    for (id, code) in rows {
        if !out.iter().any(|(e, _)| *e == id) {
            out.push((id, code));
        }
    }
    Ok(out)
}

/// GET /gallery/{slug} — PUBLIC page an entrant opens to enter with a photo and vote.
pub async fn gallery_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AppError> {
    let tenant = tenant_scope(&state, &headers).await?;
    let (cid, name, account_id) = campaign_id(&state, &slug, tenant).await?;
    let (enabled, per_voter) = settings(&state.db, cid).await?;
    // Tell the entrant what entering pays BEFORE they upload (kanban t_5952bfee) — only when the
    // contest has the automatic participation reward switched on and is not paused by a 0 cap.
    let participation = crate::campaign_participation::settings(&state.db, cid, account_id).await?;
    let hint = if participation.enabled && participation.cap != Some(0) {
        participation
            .reward_name
            .clone()
            .or_else(|| participation.default_reward_name.clone())
            .map(|n| format!("Everyone who enters with a name and email gets a reward: {n}."))
    } else {
        None
    };
    let rows = if enabled {
        standings(&state.db, cid).await?
    } else {
        vec![]
    };
    let html = crate::campaign_gallery_page::render(
        &state,
        &name,
        &slug,
        account_id,
        enabled,
        per_voter,
        hint.as_deref(),
        &rows,
    )
    .await;
    Ok(Html(html))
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
pub(crate) async fn tenant_scope(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<Uuid>, AppError> {
    let host = crate::subdomains::request_host(headers);
    Ok(crate::subdomains::resolve_host(&state.db, &host)
        .await?
        .map(|t| t.workspace_id))
}
