//! Viral campaign engine ??? handlers for earn links, share links, referrals.
//!
//! Phase 1:
//!   GET /earn/{channel_code} ??? click-through earn (honor-system points) PUBLIC
//!   GET /c/{campaign_slug}?ref={code} ??? campaign share link with referral PUBLIC
//!   GET /api/v1/campaigns/{slug}/referral-stats ??? admin referral stats
//!   GET /api/v1/campaigns/{slug}/earn-channels ??? list earn channels
//!   POST /api/v1/campaigns/{slug}/earn-channels ??? create earn channel
//!   PATCH /earn-channels/{channel_id} ??? update earn channel
//!   DELETE /earn-channels/{channel_id} ??? delete earn channel

use crate::db::{campaigns, contacts, viral};
use crate::error::AppError;
use crate::handlers::campaigns::campaign_for_caller;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Query / Body types
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct ShareQuery {
    pub r#ref: Option<String>,
    pub source: Option<String>,
    pub utm_source: Option<String>,
    pub utm_medium: Option<String>,
    pub utm_campaign: Option<String>,
}

#[derive(Deserialize)]
pub struct EarnQuery {
    pub r#ref: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub contact_id: Option<Uuid>,
    pub utm_source: Option<String>,
    pub utm_medium: Option<String>,
    pub utm_campaign: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateReferralCodeBody {
    pub contact_id: Uuid,
    pub source: Option<String>,
    pub campaign_slug: String,
}

#[derive(Deserialize)]
pub struct CreateEarnChannelBody {
    pub channel_code: String,
    pub label: String,
    pub description: Option<String>,
    pub points_per_click: i32,
    pub max_clicks_per_contact: Option<i32>,
    pub redirect_url: String,
    pub verification_type: Option<String>,
    pub expected_answer: Option<String>,
    pub verification_label: Option<String>,
    pub approval_notes: Option<String>,
}

#[derive(Deserialize)]
pub struct ReferralStatsQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct VerifyEarnBody {
    pub channel_id: String,
    /// Preferred identity: the contact id the participant's own card already carries.
    #[serde(default)]
    pub contact_id: Option<String>,
    /// Fallback identity for a participant who has not played yet but has typed their email into
    /// the campaign's form. Resolved to a contact of THIS campaign's account, never another's.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub answer: Option<String>,
}

// ---------------------------------------------------------------------------
// Helper: extract IP and UA from headers
// ---------------------------------------------------------------------------

fn extract_headers(headers: &HeaderMap) -> (Option<String>, Option<String>) {
    let ip = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .or_else(|| headers.get("x-real-ip").and_then(|v| v.to_str().ok()))
        .map(|s| s.to_string());

    let ua = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    (ip, ua)
}

/// Resolve or create a contact from earn query params.
/// `account_id` is the campaign owner's account; the contact is linked to it (contact_tenants,
/// kanban t_369cb159) and a caller-supplied `contact_id` must already be visible to it.
async fn resolve_earn_contact(
    state: &AppState,
    query: &EarnQuery,
    account_id: &Uuid,
) -> Result<Option<Uuid>, AppError> {
    if let Some(cid) = query.contact_id {
        contacts::get_contact(&state.db, account_id, &cid).await?;
        return Ok(Some(cid));
    }
    if let Some(ref email) = query.email {
        let input = contacts::ContactInput {
            first_name: None,
            last_name: None,
            email: Some(email.clone()),
            phone: None,
            website: None,
            business_name: None,
        };
        let id = contacts::upsert_contact(&state.db, &input, Some(*account_id), "earn").await?;
        return Ok(Some(id));
    }
    if let Some(ref phone) = query.phone {
        let input = contacts::ContactInput {
            first_name: None,
            last_name: None,
            email: None,
            phone: Some(phone.clone()),
            website: None,
            business_name: None,
        };
        let id = contacts::upsert_contact(&state.db, &input, Some(*account_id), "earn").await?;
        return Ok(Some(id));
    }
    Ok(None)
}

/// Credit referrer if a valid referral code is present.
///
/// The code must name a `campaign_referrals` row for THIS campaign whose `referrer_contact_id` is
/// a `contacts.id` (see `viral::ensure_campaign_referral`). A code that matches nothing is a no-op
/// but is no longer SILENT — `audit` mode's `if let Ok(Some(..))` swallowed every miss, which is how
/// the whole attribution end could sit dead without a log line (kanban t_ad98b6ab).
pub(crate) async fn handle_referral_credit(
    state: &AppState,
    campaign_id: &Uuid,
    ref_code: Option<&str>,
    earning_contact_id: &Uuid,
    action_type: &str,
    signup_ip: Option<&str>,
    referee_email: Option<&str>,
) -> Result<(), AppError> {
    let Some(code) = ref_code.filter(|c| !c.is_empty()) else {
        return Ok(());
    };
    match viral::find_referral_by_code(&state.db, campaign_id, code).await {
        Ok(Some(referral)) => {
            // TRACKING (kanban: per-campaign referral links). The friend who arrived through this
            // code has now joined AND completed the qualifying action — this function only runs on
            // a qualifying submit (entry / quiz / spin / raffle / earn). Exactly-once and
            // self-referral-excluded inside; a best-effort write so it can never turn a valid
            // capture into a 500.
            if let Err(e) = viral::record_referral_friend(
                &state.db,
                &referral.id,
                referral.referrer_contact_id,
                earning_contact_id,
            )
            .await
            {
                tracing::warn!(
                    "referral code {code:?} on campaign {campaign_id}: could not record the \
                     {action_type} friend: {e}"
                );
            }
            // THE LADDER AND THE ABUSE RULES (kanban t_9fb638ee, item 1). Everything that used to
            // live in this function — the one-sided award, the self-referral `debug!` — is now
            // `referral_engine::credit`: double-sided points from the owner's programme, a
            // milestone bonus, and a REFUSAL that writes a `referral_fraud_flags` row instead of
            // being invisible.
            match crate::referral_engine::credit(
                state,
                crate::referral_engine::Credit {
                    campaign_id: *campaign_id,
                    referral_id: referral.id,
                    referrer_contact_id: referral.referrer_contact_id,
                    earning_contact_id: *earning_contact_id,
                    already_converted: referral.converted,
                    referee_email,
                    ip: signup_ip,
                    action_type,
                },
            )
            .await
            {
                Ok(outcome) if outcome.status == "refused" => tracing::warn!(
                    "referral code {code:?} on campaign {campaign_id} refused ({}); no points paid",
                    outcome.fraud_reason.as_deref().unwrap_or("fraud rule")
                ),
                Ok(_) => {}
                Err(e) => tracing::warn!(
                    "referral credit for code {code:?} on campaign {campaign_id} failed: {e} — the \
                     {action_type} credit did not happen"
                ),
            }
        }
        // Not silent any more: a code that reaches the server but matches no campaign_referrals row
        // is exactly the shape that hid this dead attribution end (kanban t_ad98b6ab).
        Ok(None) => tracing::warn!(
            "referral code {code:?} matches no campaign_referrals row for campaign {campaign_id} \
             — the {action_type} credit did not happen"
        ),
        Err(e) => tracing::warn!(
            "referral lookup for code {code:?} on campaign {campaign_id} failed: {e} — the \
             {action_type} credit did not happen"
        ),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// GET /earn/{channel_code}
// Public click-through earn link ??? "Honor System"
// ---------------------------------------------------------------------------

pub async fn earn_click_through(
    State(state): State<AppState>,
    Path(channel_code): Path<String>,
    headers: HeaderMap,
    Query(query): Query<EarnQuery>,
) -> Result<Json<Value>, AppError> {
    let channel = viral::get_active_channel_by_code(&state.db, &channel_code).await?;
    let campaign = campaigns::get_campaign_by_id(&state.db, &channel.campaign_id).await?;

    if campaign.status != "active" {
        return Err(AppError::Forbidden("Campaign is not active".to_string()));
    }

    let (ip, ua) = extract_headers(&headers);

    // Try to resolve contact
    let contact_id = resolve_earn_contact(&state, &query, &campaign.account_id).await?;

    match contact_id {
        None => {
            // Anonymous ??? log the click but don't award points
            viral::log_earn_click(
                &state.db,
                &channel.id,
                None,
                &channel.campaign_id,
                ip.as_deref(),
                ua.as_deref(),
                None,
                query.utm_source.as_deref(),
                query.utm_medium.as_deref(),
                query.utm_campaign.as_deref(),
                0,
            )
            .await?;

            let redirect = if channel.redirect_url.is_empty() {
                crate::campaign_paths::public_path(&campaign.r#type, &campaign.path)
            } else {
                channel.redirect_url.clone()
            };

            Ok(Json(json!({
                "status": "logged",
                "points_awarded": 0,
                "message": "Click logged. Provide email or contact_id to earn points.",
                "redirect": redirect,
            })))
        }
        Some(cid) => {
            // Check max clicks
            if channel.max_clicks_per_contact > 0 {
                let count =
                    viral::count_contact_clicks_for_channel(&state.db, &channel.id, &cid).await?;
                if count >= channel.max_clicks_per_contact {
                    let redirect = if channel.redirect_url.is_empty() {
                        crate::campaign_paths::public_path(&campaign.r#type, &campaign.path)
                    } else {
                        channel.redirect_url.clone()
                    };
                    return Ok(Json(json!({
                        "status": "limit_reached",
                        "points_awarded": 0,
                        "message": "You've already earned from this channel.",
                        "redirect": redirect,
                    })));
                }
            }

            // Award points
            let points = channel.points_per_click;

            viral::log_earn_click(
                &state.db,
                &channel.id,
                Some(&cid),
                &channel.campaign_id,
                ip.as_deref(),
                ua.as_deref(),
                None,
                query.utm_source.as_deref(),
                query.utm_medium.as_deref(),
                query.utm_campaign.as_deref(),
                points,
            )
            .await?;

            // Campaign-specific points balance
            let new_balance =
                viral::upsert_campaign_points(&state.db, &channel.campaign_id, &cid, points)
                    .await?;

            // Milestone check
            let triggered_milestones = crate::mechanics::milestone_engine::check_milestones(
                &state,
                &channel.campaign_id,
                &cid,
                new_balance,
            )
            .await?;

            // Loyalty bridge: award loyalty points if linked
            if let Some(prog_id) = campaign.loyalty_program_id {
                let _ = crate::mechanics::loyalty_checkin::award_points_from_action(
                    &state,
                    &prog_id.to_string(),
                    &cid.to_string(),
                    points,
                    "earn",
                    &channel_code,
                )
                .await;
            }

            // Referral credit
            handle_referral_credit(
                &state,
                &channel.campaign_id,
                query.r#ref.as_deref(),
                &cid,
                "earn",
                ip.as_deref(),
                query.email.as_deref(),
            )
            .await?;

            let redirect = if channel.redirect_url.is_empty() {
                crate::campaign_paths::public_path(&campaign.r#type, &campaign.path)
            } else {
                channel
                    .redirect_url
                    .replace("{code}", &channel_code)
                    .replace("{points}", &points.to_string())
                    .replace("{contact_id}", &cid.to_string())
            };

            let milestone_names: Vec<&str> = triggered_milestones
                .iter()
                .map(|(n, _)| n.as_str())
                .collect();

            Ok(Json(json!({
                "status": "success",
                "points_awarded": points,
                "campaign_points_balance": new_balance,
                "redirect": redirect,
                "contact_id": cid,
                "milestones_triggered": milestone_names,
            })))
        }
    }
}

// ---------------------------------------------------------------------------
// GET /c/{campaign_slug}?ref={code}
// Campaign share link ??? public, redirects to campaign play page
// ---------------------------------------------------------------------------

pub async fn campaign_share_link(
    State(state): State<AppState>,
    Path(campaign_slug): Path<String>,
    headers: HeaderMap,
    Query(query): Query<ShareQuery>,
) -> Result<Response, AppError> {
    let campaign = campaigns::get_campaign_by_slug(&state.db, &campaign_slug).await?;

    if campaign.status != "active" {
        // On the platform host `/c/` is only a doorway: a paused campaign still moves the visitor
        // to the workspace's own page, which renders the owner's branded "taking a break" notice.
        if crate::subdomains::is_platform_host(&crate::subdomains::request_host(&headers)) {
            let mut target = crate::campaign_paths::public_path(&campaign.r#type, &campaign.path);
            if let Some(ws) = campaign.workspace_id {
                if let Some(a) = crate::subdomains::address_for_workspace(&state.db, ws).await? {
                    if let Some(label) = a.subdomain.as_deref() {
                        target = crate::subdomains::campaign_url(
                            label,
                            &campaign.r#type,
                            &campaign.path,
                        );
                    }
                }
            }
            return Ok(Redirect::to(&target).into_response());
        }
        return Err(AppError::Forbidden("Campaign is not active".to_string()));
    }

    // Track referral click. The code is only carried into the redirect when it actually named a
    // campaign_referrals row: a link with a dead code must not look like a referral to the play
    // page (and a miss is logged, not swallowed — kanban t_ad98b6ab).
    let mut carried: Option<String> = None;
    if let Some(ref_code) = query.r#ref.as_deref().filter(|c| !c.is_empty()) {
        match viral::find_referral_by_code(&state.db, &campaign.id, ref_code).await {
            Ok(Some(referral)) => {
                viral::increment_referral_click(&state.db, &referral.id).await?;
                carried = Some(ref_code.to_string());
            }
            Ok(None) => tracing::warn!(
                "share link for campaign {} carried referral code {ref_code:?} that matches no \
                 campaign_referrals row — no click recorded",
                campaign.slug
            ),
            Err(e) => tracing::warn!(
                "share link for campaign {} failed to look up referral code {ref_code:?}: {e}",
                campaign.slug
            ),
        }
    }

    let target = crate::campaign_paths::public_path(&campaign.r#type, &campaign.path);
    // On the PLATFORM host the same relative path would land back on this host (and `/c/` there
    // proxies to this very handler), so the move is ABSOLUTE, to the campaign's workspace address.
    // On a workspace host / custom domain the relative path keeps the visitor on that host.
    let mut base = target.clone();
    if crate::subdomains::is_platform_host(&crate::subdomains::request_host(&headers)) {
        if let Some(ws) = campaign.workspace_id {
            if let Some(a) = crate::subdomains::address_for_workspace(&state.db, ws).await? {
                if let Some(label) = a.subdomain.as_deref() {
                    base = crate::subdomains::campaign_url(label, &campaign.r#type, &campaign.path);
                }
            }
        }
    }
    let redirect = match carried.as_deref() {
        Some(code) => format!("{base}?ref={code}"),
        None => base,
    };

    // A share link is a HUMAN link: answer with a real redirect, so the recipient who clicks
    // `https://app.incentiveswift.com/c/<slug>?ref=<code>` lands on the campaign page instead of a
    // JSON document. SEE_OTHER keeps the follow-up a GET on /play/<slug>, which is what the play
    // page expects (it reads ?ref= and renders the "share this campaign" affordance from it).
    // The referral click has already been counted above, so the stats stay truthful.
    Ok(Redirect::to(&redirect).into_response())
}

// ---------------------------------------------------------------------------
// GET /r/{code}  and  GET /{campaign_path}/r/{code}
// Per-campaign referral links: the short alias and the campaign-scoped form. Both record a click
// and send the visitor to the campaign's public page with the referrer attributed (?ref=<code>).
// ---------------------------------------------------------------------------

/// Resolve a referral code on the request's own host, record the click, and return the relative
/// redirect target. The host decides the workspace; the CODE decides the campaign — never the path
/// segment — so a code used under the WRONG campaign path still resolves to the campaign it belongs
/// to (and never credits a different one). A dead/ambiguous code or a draft campaign is `None`.
async fn resolve_referral_click(
    state: &AppState,
    headers: &HeaderMap,
    code: &str,
) -> Result<Option<String>, AppError> {
    let host = crate::subdomains::request_host(headers);
    let Some(served) = crate::subdomains::resolve_host(&state.db, &host).await? else {
        return Ok(None);
    };
    let Some(route) =
        viral::find_referral_by_code_in_workspace(&state.db, &served.workspace_id, code).await?
    else {
        return Ok(None);
    };
    // A DRAFT campaign has no public page, so its links are dead; an active or paused campaign
    // resolves to its page (the play page answers a paused campaign with its branded hold page).
    if route.campaign_status == "draft" {
        return Ok(None);
    }
    viral::increment_referral_click(&state.db, &route.referral_id).await?;
    // A RELATIVE redirect keeps the visitor on whichever host served the link — the workspace
    // address or the account's custom domain — which is the host-agnostic behaviour the URL model
    // requires.
    Ok(Some(format!(
        "{}?ref={}",
        crate::workspace_redirect::public_path(&route.campaign_type, &route.campaign_path),
        route.referral_code
    )))
}

/// `GET /r/{code}` — the short alias, AND the raffle folder (`/r/<campaign-path>`).
///
/// A referral code wins when the segment names one; otherwise the segment is read as a raffle
/// campaign's public path and the player is served (with the same wrong-mechanic 301 the other
/// letter folders give). Two links share one folder by the owner's map, and neither may dead-end.
pub async fn referral_link_short(
    State(state): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Result<Response, AppError> {
    match resolve_referral_click(&state, &headers, &code).await? {
        Some(target) => Ok(Redirect::to(&target).into_response()),
        None => crate::short_paths::serve(&state, "r", code, headers, uri).await,
    }
}

/// `GET /{campaign_path}/r/{code}` — the campaign-scoped form. The path segment gives the link its
/// shape; the code is authoritative, so a wrong path still lands on the code's own campaign.
pub async fn referral_link_scoped(
    State(state): State<AppState>,
    Path((_campaign_path, code)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    match resolve_referral_click(&state, &headers, &code).await? {
        Some(target) => Ok(Redirect::to(&target).into_response()),
        None => Ok(axum::http::StatusCode::NOT_FOUND.into_response()),
    }
}

// ---------------------------------------------------------------------------
// RETIRED (kanban t_9d983e50): POST /api/v1/campaigns/{slug}/referral-codes
//
// `create_referral_code` lived here until 2026-09-26. It was retired, not fixed:
//
//   * the route took no `contact_id` and no `AuthenticatedUser`, so the only value it could
//     bind into `campaign_referrals.referrer_contact_id` was NULL — and that column is NOT NULL
//     with no default, so every call was a guaranteed 500 (live-reproduced, with the app's own
//     `null value in column "referrer_contact_id" ... violates not-null constraint` log line);
//   * no served surface ever called it: 0 hits for `/referral-codes` across www/, www-app/,
//     www-admin/ and the nginx served root (/opt/swift/nginx/www/incentiveswift);
//   * the referral contract the served product actually documents is the account/loyalty pair
//     (www/guide.html "Referral System" -> GET|POST /api/v1/loyalty/referrals[/create], plus
//     `referral_code` on POST /api/v1/auth/register) — all of which exist and are wired.
//
// Making it honest would have meant inventing a referrer identity (accounts.id vs contacts.id),
// an auth requirement and a UI caller for a route no served page promises; the attribution end
// (`GET /c/{slug}?ref=` click counting and `handle_referral_credit` via `?ref=` on the earn
// link) is a separate decision, carded on its own.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// GET /api/v1/campaigns/{slug}/referral-stats
// Admin: referral stats + list
// ---------------------------------------------------------------------------

pub async fn get_referral_stats(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthenticatedUser,
    Query(query): Query<ReferralStatsQuery>,
) -> Result<Json<Value>, AppError> {
    // Scoped to the caller's own campaign (kanban t_734f1f94).
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let limit = query.limit.unwrap_or(50).min(200);
    let offset = query.offset.unwrap_or(0);

    let stats = viral::get_campaign_referral_stats(&state.db, &campaign.id).await?;

    // The referrals list is the ranked leaderboard — every referrer with their three numbers
    // (clicks / sign-ups / qualified) and rank — from the ONE shared function the MCP tool also
    // calls, so the two doors can never disagree.
    let mut referrals = viral::campaign_referral_list(&state.db, &campaign.id).await?;
    let total = referrals.len();
    let offset_usize = offset.max(0) as usize;
    let limit_usize = limit.max(0) as usize;
    if offset_usize >= total {
        referrals = Vec::new();
    } else {
        referrals = referrals
            .drain(offset_usize..(offset_usize + limit_usize).min(total))
            .collect();
    }

    Ok(Json(json!({
        "stats": stats,
        "referrals": referrals,
        "total": total,
        "limit": limit,
        "offset": offset,
    })))
}

// ---------------------------------------------------------------------------
// GET /api/v1/campaigns/{slug}/earn-channels
// Admin: list earn channels
// ---------------------------------------------------------------------------

pub async fn list_earn_channels(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let channels = viral::list_campaign_earn_channels(&state.db, &campaign.id).await?;
    Ok(Json(json!({ "earn_channels": channels })))
}

// ---------------------------------------------------------------------------
// POST /api/v1/campaigns/{slug}/earn-channels
// Admin: create earn channel
// ---------------------------------------------------------------------------

pub async fn create_earn_channel(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthenticatedUser,
    Json(body): Json<CreateEarnChannelBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    let channel_id = Uuid::new_v4();
    let code = body.channel_code.to_uppercase();

    sqlx::query(
        r#"INSERT INTO earn_channels
           (id, account_id, campaign_id, channel_code, label, description,
            points_per_click, max_clicks_per_contact, redirect_url,
            verification_type, expected_answer, verification_label, approval_notes)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"#,
    )
    .bind(channel_id)
    .bind(account_id)
    .bind(campaign.id)
    .bind(&code)
    .bind(&body.label)
    .bind(body.description.unwrap_or_default())
    .bind(body.points_per_click)
    .bind(body.max_clicks_per_contact.unwrap_or(0))
    .bind(&body.redirect_url)
    .bind(
        body.verification_type
            .as_deref()
            .unwrap_or("auto_approve_all"),
    )
    .bind(body.expected_answer.as_deref().unwrap_or(""))
    .bind(body.verification_label.as_deref().unwrap_or(""))
    .bind(body.approval_notes.as_deref().unwrap_or(""))
    .execute(&state.db)
    .await
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("unique") || msg.contains("duplicate") {
            AppError::BadRequest(format!("Channel code '{}' already exists", code))
        } else {
            AppError::Internal(msg)
        }
    })?;

    let channel = viral::get_active_channel_by_code(&state.db, &code).await?;

    Ok(Json(json!({
        "earn_channel": channel,
        "earn_url": format!("/earn/{}", code),
    })))
}

// ---------------------------------------------------------------------------
// PATCH /api/v1/campaigns/{slug}/earn-channels/{channel_id}
// Admin: update earn channel
// ---------------------------------------------------------------------------

pub async fn update_earn_channel(
    State(state): State<AppState>,
    Path((slug, channel_id)): Path<(String, String)>,
    user: AuthenticatedUser,
    Json(body): Json<CreateEarnChannelBody>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let ch_id = Uuid::parse_str(&channel_id)
        .map_err(|_| AppError::BadRequest("Invalid channel ID".to_string()))?;

    let code = body.channel_code.to_uppercase();

    sqlx::query(
        r#"UPDATE earn_channels
           SET channel_code = $1, label = $2, description = $3,
               points_per_click = $4, max_clicks_per_contact = $5,
               redirect_url = $6,
               verification_type = $7, expected_answer = $8, verification_label = $9,
               approval_notes = $10,
               updated_at = now()
           WHERE id = $11 AND campaign_id = $12"#,
    )
    .bind(&code)
    .bind(&body.label)
    .bind(body.description.unwrap_or_default())
    .bind(body.points_per_click)
    .bind(body.max_clicks_per_contact.unwrap_or(0))
    .bind(&body.redirect_url)
    .bind(
        body.verification_type
            .as_deref()
            .unwrap_or("auto_approve_all"),
    )
    .bind(body.expected_answer.as_deref().unwrap_or(""))
    .bind(body.verification_label.as_deref().unwrap_or(""))
    .bind(body.approval_notes.as_deref().unwrap_or(""))
    .bind(ch_id)
    .bind(campaign.id)
    .execute(&state.db)
    .await?;

    let channel = viral::get_active_channel_by_code(&state.db, &code).await?;

    Ok(Json(json!({ "earn_channel": channel })))
}

// ---------------------------------------------------------------------------
// DELETE /api/v1/campaigns/{slug}/earn-channels/{channel_id}
// Admin: delete earn channel
// ---------------------------------------------------------------------------
// POST /api/v1/campaigns/{slug}/earn/verify
// Public: verify and complete an earn action (for 2-step verification)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct PublicActionsQuery {
    pub contact_id: Option<String>,
}

/// GET /api/v1/play/{slug}/actions — PUBLIC.
///
/// The participant half of the viral engine. Until this route existed, `earn_channels` had an API
/// an operator could write and a click-through route a link could hit, but no surface ever told a
/// participant which actions their campaign offers or how many points they hold: a "do these five
/// things" campaign was unplayable. The response deliberately omits `expected_answer` — that is
/// the proof the participant must find, not something to hand back with the list.
pub async fn public_campaign_actions(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<PublicActionsQuery>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaigns::get_campaign_by_slug(&state.db, &slug).await?;
    let channels = viral::list_campaign_earn_channels(&state.db, &campaign.id).await?;
    let actions: Vec<Value> = channels
        .into_iter()
        .filter(|c| c.is_active)
        .map(|c| {
            json!({
                "id": c.id,
                "channel_code": c.channel_code,
                "label": c.label,
                "description": c.description,
                "points": c.points_per_click,
                "max_clicks_per_contact": c.max_clicks_per_contact,
                "redirect_url": c.redirect_url,
                "verification_type": c.verification_type,
                "verification_label": c.verification_label,
            })
        })
        .collect();

    // The participant's own standing. A malformed id is treated as "not signed in yet" rather
    // than a 400: this route is read by a public page whose first paint happens before the
    // visitor has given an address.
    let contact_id = q
        .contact_id
        .as_deref()
        .and_then(|s| Uuid::parse_str(s).ok());
    let (balance, lifetime): (i32, i32) = match contact_id {
        Some(cid) => sqlx::query_as(
            "SELECT COALESCE(points_balance, 0), COALESCE(lifetime_points, 0) \
                 FROM campaign_points_balance WHERE campaign_id = $1 AND contact_id = $2",
        )
        .bind(campaign.id)
        .bind(cid)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or((0, 0)),
        None => (0, 0),
    };

    let generic_rows = sqlx::query(
        "SELECT a.id, a.action_type, a.label, a.description, a.points, a.cooldown_seconds,
                a.max_completions,
                (SELECT COUNT(*) FROM campaign_action_completions c
                  WHERE c.action_id = a.id AND c.contact_id = $2 AND c.status = 'awarded') AS done
           FROM campaign_actions a
          WHERE a.campaign_id = $1 AND a.is_active
          ORDER BY a.created_at",
    )
    .bind(campaign.id)
    .bind(contact_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let generic: Vec<Value> = generic_rows
        .iter()
        .map(|r| {
            let done: i64 = r.get("done");
            let max: i32 = r.get("max_completions");
            json!({
                "id": r.get::<Uuid, _>("id"),
                "action_type": r.get::<String, _>("action_type"),
                "label": r.get::<String, _>("label"),
                "description": r.get::<String, _>("description"),
                "points": r.get::<i32, _>("points"),
                "cooldown_seconds": r.get::<i32, _>("cooldown_seconds"),
                "max_completions": max,
                "completed": done,
                "available": done < max as i64,
            })
        })
        .collect();

    Ok(Json(json!({
        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
        "actions": actions,
        "points_balance": balance,
        "lifetime_points": lifetime,
        // The generic action model (kanban t_570d3193): the five adopted types live in
        // `campaign_actions`, completed through POST /play/:slug/actions/:id/complete.
        "generic_actions": generic,
        // Turnstile, when a campaign asks for it. The site key is public by design; the play page
        // renders the widget only when `required` is true.
        "captcha": {
            "required": crate::captcha::required_for(&campaign.config),
            "site_key": crate::captcha::site_key(),
        },
    })))
}

pub async fn verify_earn_action(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<VerifyEarnBody>,
) -> Result<Json<Value>, AppError> {
    // Anti-fraud: this door awards POINTS, so it is the one a script would hammer.
    crate::anti_fraud::guard_capture("earn_verify", &headers, body.email.as_deref())?;
    let campaign = campaigns::get_campaign_by_slug(&state.db, &slug).await?;
    let channel_id = Uuid::parse_str(&body.channel_id)
        .map_err(|_| AppError::BadRequest("Invalid channel ID".to_string()))?;
    // Resolve the participant. A contact id wins; otherwise the email the play form carries is
    // resolved to a contact linked to THIS campaign's account (`contact_tenants`) — never a global
    // email lookup, or one business could award points to another business's contact.
    let contact_id: Uuid = match body
        .contact_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Uuid::parse_str(raw)
            .map_err(|_| AppError::BadRequest("Invalid contact ID".to_string()))?,
        None => {
            let email = body.email.as_deref().map(str::trim).unwrap_or("");
            if email.is_empty() {
                return Err(AppError::BadRequest(
                    "Enter the email you used for this campaign, then press the action again."
                        .to_string(),
                ));
            }
            sqlx::query_scalar::<_, Uuid>(
                "SELECT c.id FROM contacts c JOIN contact_tenants ct ON ct.contact_id = c.id \
                 WHERE lower(c.email) = lower($1) AND ct.account_id = $2 LIMIT 1",
            )
            .bind(email)
            .bind(campaign.account_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| {
                AppError::NotFound(
                    "We do not have that email for this campaign yet — enter it in the form and play once."
                        .to_string(),
                )
            })?
        }
    };

    // Fetch the earn channel
    let channel = sqlx::query_as::<_, crate::db::viral::EarnChannel>(
        "SELECT * FROM earn_channels WHERE id = $1 AND campaign_id = $2",
    )
    .bind(channel_id)
    .bind(campaign.id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Earn channel not found".to_string()))?;

    if !channel.is_active {
        return Err(AppError::BadRequest("Earn channel is inactive".to_string()));
    }

    // THE CAP IS ENFORCED HERE, in the door the participant actually uses.
    //
    // Measured 2026-12-02: `max_clicks_per_contact` was only consulted by the click-through route
    // (`GET /earn/:code`), while the play page completes an action through THIS handler — which
    // wrote no `earn_click_log` row at all. An action capped at 1 therefore paid out on every
    // press (25 → 200 points in the live probe). Points are money; an uncapped press is a hole.
    if channel.max_clicks_per_contact > 0 {
        let done =
            viral::count_contact_clicks_for_channel(&state.db, &channel.id, &contact_id).await?;
        if done >= channel.max_clicks_per_contact {
            return Err(AppError::BadRequest(
                "You have already completed this action.".to_string(),
            ));
        }
    }

    match channel.verification_type.as_str() {
        "auto_approve_all" => {
            // Award points immediately, no verification needed
            let cur_pts = crate::db::viral::upsert_campaign_points(
                &state.db,
                &campaign.id,
                &contact_id,
                channel.points_per_click,
            )
            .await?;

            // Record the completion so the cap is a real cap: `count_contact_clicks_for_channel`
            // is what the check above reads, and nothing else writes this row on this door.
            let _ = viral::log_earn_click(
                &state.db,
                &channel.id,
                Some(&contact_id),
                &campaign.id,
                None,
                None,
                None,
                None,
                None,
                None,
                channel.points_per_click,
            )
            .await;

            let _ = crate::mechanics::milestone_engine::check_milestones(
                &state,
                &campaign.id,
                &contact_id,
                cur_pts,
            )
            .await;

            Ok(Json(json!({
                "verified": true,
                "verification_type": "auto_approve_all",
                "points_awarded": channel.points_per_click,
                "new_balance": cur_pts,
            })))
        }
        "auto_approve_answer" => {
            // Require exact answer match
            let expected = channel.expected_answer.unwrap_or_default().to_uppercase();
            let given = body.answer.as_deref().unwrap_or("").to_uppercase();

            if given != expected {
                return Err(AppError::BadRequest("Incorrect answer".to_string()));
            }

            let cur_pts = crate::db::viral::upsert_campaign_points(
                &state.db,
                &campaign.id,
                &contact_id,
                channel.points_per_click,
            )
            .await?;

            // Record the completion so the cap is a real cap: `count_contact_clicks_for_channel`
            // is what the check above reads, and nothing else writes this row on this door.
            let _ = viral::log_earn_click(
                &state.db,
                &channel.id,
                Some(&contact_id),
                &campaign.id,
                None,
                None,
                None,
                None,
                None,
                None,
                channel.points_per_click,
            )
            .await;

            let _ = crate::mechanics::milestone_engine::check_milestones(
                &state,
                &campaign.id,
                &contact_id,
                cur_pts,
            )
            .await;

            Ok(Json(json!({
                "verified": true,
                "verification_type": "auto_approve_answer",
                "points_awarded": channel.points_per_click,
                "new_balance": cur_pts,
            })))
        }
        "manual_approve" => {
            // Create a pending approval ??? points not awarded until admin approves
            // For now, log the request and return pending
            let cur_pts =
                crate::db::viral::get_campaign_points(&state.db, &campaign.id, &contact_id).await?;

            Ok(Json(json!({
                "verified": false,
                "verification_type": "manual_approve",
                "points_awarded": 0,
                "new_balance": cur_pts,
                "message": "Pending manual approval",
            })))
        }
        _ => Err(AppError::BadRequest(format!(
            "Unknown verification type: {}",
            channel.verification_type
        ))),
    }
}

pub async fn delete_earn_channel(
    State(state): State<AppState>,
    Path((slug, channel_id)): Path<(String, String)>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    // This handler used to take the slug and never look at it, deleting by channel id alone
    // (kanban t_734f1f94). Resolve the caller's own campaign and bind it into the DELETE.
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let ch_id = Uuid::parse_str(&channel_id)
        .map_err(|_| AppError::BadRequest("Invalid channel ID".to_string()))?;

    sqlx::query("DELETE FROM earn_channels WHERE id = $1 AND campaign_id = $2")
        .bind(ch_id)
        .bind(campaign.id)
        .execute(&state.db)
        .await?;

    Ok(Json(json!({ "status": "deleted" })))
}

// ---------------------------------------------------------------------------
// GET /api/v1/campaigns/{slug}/leaderboard
// Public: campaign points leaderboard
// ---------------------------------------------------------------------------

pub async fn campaign_leaderboard(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<ReferralStatsQuery>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaigns::get_campaign_by_slug(&state.db, &slug).await?;
    let limit = query.limit.unwrap_or(20).min(100);

    let leaderboard = viral::get_campaign_leaderboard(&state.db, &campaign.id, limit).await?;

    let mut entries = Vec::new();
    for (contact_id, campaign_id, lifetime_points, balance) in &leaderboard {
        let contact = contacts::get_contact(&state.db, &campaign.account_id, contact_id)
            .await
            .ok();
        let name = contact
            .as_ref()
            .map(|c| {
                format!(
                    "{} {}",
                    c.first_name.as_deref().unwrap_or(""),
                    c.last_name.as_deref().unwrap_or("")
                )
                .trim()
                .to_string()
            })
            .filter(|n| !n.is_empty());
        let email = contact.and_then(|c| c.email);
        entries.push(json!({
            "contact_id": contact_id,
            "name": name,
            "email": email,
            "lifetime_points": lifetime_points,
            "current_balance": balance,
        }));
    }

    Ok(Json(json!({
        "campaign_slug": slug,
        "leaderboard": entries,
        "count": entries.len(),
    })))
}
