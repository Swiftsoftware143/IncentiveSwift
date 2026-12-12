use axum::{
    extract::{Path, State},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

use crate::access::claims::Claims;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct CreateWorkspace {
    pub name: String,
    /// Where a dead link on this workspace goes (David, 2026-12-11). Blank means "the marketing
    /// site"; a bare domain is normalised to https:// by `crate::workspace_redirect`.
    #[serde(default)]
    pub redirect_url: Option<String>,
    /// What a visitor sees at the bare workspace address (David, 2026-12-12, kanban t_eb21abda).
    /// A campaign id (or path/slug) of THIS workspace, or blank for the marketing page.
    #[serde(default)]
    pub home_campaign_id: Option<String>,
    /// The workspace's address. David's rule: the workspace NAME's slug becomes its subdomain, and
    /// the customer confirms or edits it. Optional only so an older caller can create a bare
    /// workspace; onboarding always sends it.
    pub subdomain: Option<String>,
}

#[derive(Deserialize)]
pub struct OnboardWorkspace {
    pub name: String,
    pub subdomain: String,
    /// Offered on the SAME create step as the name and address (David's decision).
    #[serde(default)]
    pub redirect_url: Option<String>,
    /// The bare-address home campaign (kanban t_eb21abda). Blank means the marketing page.
    #[serde(default)]
    pub home_campaign_id: Option<String>,
}

#[derive(Deserialize)]
pub struct SetAddress {
    pub subdomain: String,
}

#[derive(Deserialize)]
pub struct RenameWorkspace {
    pub name: String,
    /// An optional address re-point on the same save. Absent (or empty) leaves the address alone;
    /// the dedicated address door (`set_workspace_address`) is what the address screen calls.
    /// Both paths go through the ONE writer, `crate::subdomains::claim_address`.
    pub subdomain: Option<String>,
    /// Redirect URL on the SAME save. Absent leaves it alone; an empty string clears it; a value
    /// is normalised and stored. The validator is the ONE in `crate::workspace_redirect`.
    #[serde(default)]
    pub redirect_url: Option<String>,
    /// The bare-address home campaign (kanban t_eb21abda). Absent leaves it alone; an empty string
    /// clears it (the marketing page is then used); otherwise the campaign must be in this
    /// workspace and published. Validated by the ONE resolver in `crate::workspace_redirect`.
    #[serde(default)]
    pub home_campaign_id: Option<String>,
}

fn tenant(claims: &Claims) -> Result<Uuid, AppError> {
    Uuid::parse_str(&claims.aid).map_err(|_| AppError::Unauthorized("Invalid session".into()))
}

fn clean_name(raw: &str) -> Result<String, AppError> {
    let n = raw.trim();
    if n.is_empty() {
        return Err(AppError::Validation("A workspace needs a name.".into()));
    }
    if n.chars().count() > 120 {
        return Err(AppError::Validation(
            "That name is too long (120 characters maximum).".into(),
        ));
    }
    Ok(n.to_string())
}

/// May this session rename / delete / re-point the default workspace? The account's owner
/// (`company_admin`, the role signup mints) and the platform operator (`admin` / `super_admin`).
/// A plain member may only switch and add — never rename, delete or change the default.
fn may_manage(claims: &Claims) -> bool {
    crate::security::auth::is_platform_admin(&claims.role) || claims.role == "company_admin"
}

/// The portfolio businesses (ZaarHub, SwiftImpact, Giraudy Capital, SwiftSoftware) always keep
/// their account, whatever their workspace count (David's standing rule: the sister companies
/// always keep their account). Matched on the account's own name and slug.
fn protected_marker(name: &str, slug: &str) -> Option<&'static str> {
    const MARKERS: &[&str] = &[
        "incentiveswift",
        "swiftsoftware",
        "swiftimpact",
        "zaarhub",
        "giraudy",
    ];
    let hay = format!("{name} {slug}").to_ascii_lowercase();
    MARKERS.iter().copied().find(|m| hay.contains(m))
}

fn row_json(r: &sqlx::postgres::PgRow) -> serde_json::Value {
    let subdomain: Option<String> = r.try_get("subdomain").ok().flatten();
    let redirect_url: Option<String> = r.try_get("redirect_url").ok().flatten();
    let home_campaign_id: Option<Uuid> = r.try_get("home_campaign_id").ok().flatten();
    // Present only when the caller's SELECT joined the campaign (the list read does; a bare
    // RETURNING cannot), so the console can paint "Home page: <name>" without a second round trip.
    let home_campaign_name: Option<String> = r.try_get("home_campaign_name").ok().flatten();
    json!({
        "id": r.get::<Uuid, _>("id"),
        "name": r.get::<String, _>("name"),
        "is_default": r.get::<bool, _>("is_default"),
        "subdomain": subdomain,
        "redirect_url": redirect_url,
        "home_campaign_id": home_campaign_id,
        "home_campaign_name": home_campaign_name,
        "url": subdomain.as_deref().map(crate::subdomains::url_for),
    })
}

/// Apply the "Home page" picker on a just-created workspace (create / onboard).
///
/// The picker is validated by the ONE resolver in `crate::workspace_redirect`, which needs the
/// workspace id — so it runs after the row exists. A refusal answers a 400 in words and leaves the
/// workspace in place, the same precedent as an address claim: the row is still a valid workspace,
/// the screen simply asks again. `None` (field absent) and a blank value both mean "no change".
async fn apply_home_campaign(
    state: &AppState,
    tid: Uuid,
    workspace_id: Uuid,
    raw: Option<&str>,
) -> Result<(), AppError> {
    let Some(raw) = raw else { return Ok(()) };
    if raw.trim().is_empty() {
        return Ok(());
    }
    let id = crate::workspace_redirect::resolve_home_campaign(&state.db, workspace_id, tid, raw)
        .await
        .map_err(AppError::BadRequest)?;
    sqlx::query("UPDATE workspaces SET home_campaign_id = $1, updated_at = now() WHERE id = $2 AND tenant_id = $3")
        .bind(id)
        .bind(workspace_id)
        .bind(tid)
        .execute(&state.db)
        .await
        .map_err(crate::error::db_error)?;
    Ok(())
}

/// GET /api/workspaces
pub async fn list_workspaces(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    let rows = sqlx::query(
        "SELECT w.id, w.name, w.is_default, w.subdomain, w.redirect_url, w.home_campaign_id, \
                c.name AS home_campaign_name \
           FROM workspaces w LEFT JOIN campaigns c ON c.id = w.home_campaign_id \
          WHERE w.tenant_id = $1 \
          ORDER BY w.is_default DESC, lower(w.name)",
    )
    .bind(tid)
    .fetch_all(&state.db)
    .await
    .map_err(crate::error::db_error)?;

    let items: Vec<serde_json::Value> = rows.iter().map(row_json).collect();
    Ok(Json(json!({ "count": items.len(), "workspaces": items })))
}

/// GET /api/workspaces/:id/campaigns — the Home page picker's OWN list (kanban t_eb21abda).
///
/// `GET /api/v1/campaigns` answers for the workspace the caller is CURRENTLY switched into, and the
/// Edit screen opens for ANY of the caller's workspaces — so that read would offer workspace A's
/// campaigns while editing workspace B, and the save would then be refused by the resolver in
/// `crate::workspace_redirect`. This read is scoped to the row being edited (tenant-checked first)
/// and projects only what the picker paints — id, name, status, path — so no campaign delivery
/// credentials leave the app through a settings screen.
pub async fn list_workspace_campaigns(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    let owned: Option<String> =
        sqlx::query_scalar("SELECT name FROM workspaces WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(tid)
            .fetch_optional(&state.db)
            .await
            .map_err(crate::error::db_error)?;
    let workspace_name = owned
        .ok_or_else(|| AppError::NotFound("No workspace of yours has that id.".to_string()))?;
    let campaigns =
        crate::db::campaigns::list_campaigns_for_workspace(&state.db, &tid, &id).await?;
    let items: Vec<serde_json::Value> = campaigns
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "status": c.status,
                "path": c.path,
            })
        })
        .collect();
    Ok(Json(json!({
        "workspace": { "id": id, "name": workspace_name },
        "campaigns": items,
    })))
}

/// POST /api/workspaces
pub async fn create_workspace(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(req): Json<CreateWorkspace>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    let name = clean_name(&req.name)?;
    // Validated BEFORE the row is written: a refused Redirect URL must not leave a half-created
    // workspace behind. Blank clears (there is nothing to clear on create) and is allowed.
    let redirect_url =
        crate::workspace_redirect::normalise(req.redirect_url.as_deref().unwrap_or(""))
            .map_err(AppError::BadRequest)?;

    // ONE PRESS AT A TIME PER ACCOUNT (cron 2026-11-17). The ceiling count, the duplicate-name
    // probe and the INSERT are three separate statements, so two overlapping presses — a
    // double-click on "Create workspace" — both read dup = none and the loser then hits
    // `ux_workspaces_tenant_name`, which surfaced to the customer as HTTP 500 "Internal server
    // error" (measured live on this app, before this fix: 8 simultaneous same-name creates ->
    // 1 x 200, 6 x 409, 1 x 500). A transaction-scoped advisory lock on the tenant makes the
    // reads and the write one critical section, so the second press sees the first row and gets
    // the ordinary 409 ("you already have a workspace with that name"), and the plan ceiling
    // cannot be beaten by parallelism either.
    let mut tx = state.db.begin().await.map_err(crate::error::db_error)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1::text))")
        .bind(tid.to_string())
        .execute(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;

    // Plan ceiling, when the plan states one. IncentiveSwift sells its allowances as
    // `plan_tiers` -> `tier_features` -> `features` (the tier `accounts.plan_tier_id` names); a
    // tier that names no `max_workspaces` is uncapped, because a ceiling exists only where one was
    // sold.
    let ceiling: Option<i64> = crate::module_registry::limit(&state.db, tid, "max_workspaces")
        .await?
        .map(|n| n as i64);

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM workspaces WHERE tenant_id = $1")
        .bind(tid)
        .fetch_one(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;

    if let Some(cap) = ceiling {
        if count >= cap {
            return Err(AppError::UpgradeRequired(format!(
                "Your plan includes {cap} workspace(s). Upgrade to add more."
            )));
        }
    }

    let dup: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workspaces WHERE tenant_id = $1 AND lower(name) = lower($2)",
    )
    .bind(tid)
    .bind(&name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(crate::error::db_error)?;
    if dup.is_some() {
        return Err(AppError::Duplicate(
            "You already have a workspace with that name.".into(),
        ));
    }

    // the very first workspace is always the default. The home campaign is applied right after the
    // row exists (see `apply_home_campaign`): "in THIS workspace" is a question that cannot be
    // asked about a workspace that has not been written yet.
    let make_default = count == 0;
    let row = sqlx::query(
        "INSERT INTO workspaces (tenant_id, name, is_default, redirect_url, home_campaign_id) \
         VALUES ($1, $2, $3, $4, NULL) RETURNING id, name, is_default, subdomain, redirect_url, home_campaign_id",
    )
    .bind(tid)
    .bind(&name)
    .bind(make_default)
    .bind(&redirect_url)
    .fetch_one(&mut *tx)
    .await
    // The advisory lock above already serialises this per account, so this arm should be
    // unreachable — keep it so ANY other write path into `workspaces` (a second door, a future
    // handler) still answers the customer's own sentence instead of a 500.
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::Duplicate("You already have a workspace with that name.".into())
        }
        _ => crate::error::db_error(e),
    })?;

    let workspace_id: Uuid = row.get("id");
    tx.commit().await.map_err(crate::error::db_error)?;

    // The address is claimed through the ONE writer (src/subdomains.rs), never a second INSERT
    // path: pass the same reserved-label refusal, shape rules and availability check every door
    // uses. A refusal here leaves the workspace row in place (it is still a valid workspace; the
    // onboarding screen simply asks again), and the customer is told what to change.
    if let Some(raw) = req
        .subdomain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        crate::subdomains::claim_address(&state.db, tid, workspace_id, raw).await?;
    }
    apply_home_campaign(&state, tid, workspace_id, req.home_campaign_id.as_deref()).await?;
    let row = sqlx::query(
        "SELECT w.id, w.name, w.is_default, w.subdomain, w.redirect_url, w.home_campaign_id, \
                c.name AS home_campaign_name \
           FROM workspaces w LEFT JOIN campaigns c ON c.id = w.home_campaign_id \
          WHERE w.id = $1",
    )
    .bind(workspace_id)
    .fetch_one(&state.db)
    .await
    .map_err(crate::error::db_error)?;
    Ok(Json(json!({ "workspace": row_json(&row) })))
}

/// POST /api/workspaces/onboard — the REQUIRED "Create your workspace" step (David, 2026-12-11).
///
/// After signup, and on any login where the account has no workspace with an address, the console
/// shows this form: a name field, a live slug preview, an editable slug, and Save. Saving creates
/// the workspace and its address TOGETHER (or, when the signup trigger already minted an unnamed
/// default workspace, names that one and gives it the address). Both halves land or neither does.
pub async fn onboard_workspace(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(req): Json<OnboardWorkspace>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    let name = clean_name(&req.name)?;
    let label = crate::subdomains::validate(&req.subdomain).map_err(AppError::BadRequest)?;
    let redirect_url =
        crate::workspace_redirect::normalise(req.redirect_url.as_deref().unwrap_or(""))
            .map_err(AppError::BadRequest)?;

    // The account's existing / new workspace. A plain member may complete onboarding too: this is
    // setup, not administration, and refusing it would strand a member whose workspace has no
    // address yet.
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workspaces WHERE tenant_id = $1 ORDER BY is_default DESC, created_at ASC LIMIT 1",
    )
    .bind(tid)
    .fetch_optional(&state.db)
    .await
    .map_err(crate::error::db_error)?;

    let workspace_id = match existing {
        Some(id) => {
            sqlx::query("UPDATE workspaces SET name = $1, redirect_url = $4, updated_at = now() WHERE id = $2 AND tenant_id = $3")
                .bind(&name)
                .bind(id)
                .bind(tid)
                .bind(&redirect_url)
                .execute(&state.db)
                .await
                .map_err(|e| match &e {
                    sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
                        AppError::Duplicate("You already have a workspace with that name.".into())
                    }
                    _ => crate::error::db_error(e),
                })?;
            id
        }
        None => {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO workspaces (tenant_id, name, is_default, redirect_url, home_campaign_id) \
                 VALUES ($1, $2, true, $3, NULL) RETURNING id",
            )
            .bind(tid)
            .bind(&name)
            .bind(&redirect_url)
            .fetch_one(&state.db)
            .await
            .map_err(crate::error::db_error)?;
            id
        }
    };

    let label = crate::subdomains::claim_address(&state.db, tid, workspace_id, &label).await?;
    apply_home_campaign(&state, tid, workspace_id, req.home_campaign_id.as_deref()).await?;
    let info = crate::subdomains::info(&state.db, tid, workspace_id).await?;
    Ok(Json(json!({
        "ok": true,
        "workspace": {
            "id": workspace_id,
            "name": name,
            "subdomain": label,
            "url": crate::subdomains::url_for(&label),
        },
        "address": info,
    })))
}

/// PUT /api/workspaces/:id/address — set or change one workspace's address.
pub async fn set_workspace_address(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    Json(req): Json<SetAddress>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    let label = crate::subdomains::claim_address(&state.db, tid, id, &req.subdomain).await?;
    let info = crate::subdomains::info(&state.db, tid, id).await?;
    Ok(Json(json!({
        "ok": true,
        "subdomain": label,
        "url": crate::subdomains::url_for(&label),
        "address": info,
    })))
}

/// GET /api/workspaces/address — the active workspace's address picture.
pub async fn get_active_address(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    let workspace_id = match claims.wsid.as_deref().and_then(|s| Uuid::parse_str(s).ok()) {
        Some(id) => id,
        None => crate::subdomains::default_workspace(&state.db, tid)
            .await?
            .ok_or_else(|| {
                AppError::Conflict(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string())
            })?,
    };
    let info = crate::subdomains::info(&state.db, tid, workspace_id).await?;
    Ok(Json(json!(info)))
}

/// PATCH /api/workspaces/:id  (rename)
pub async fn rename_workspace(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
    Json(req): Json<RenameWorkspace>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    if !may_manage(&claims) {
        return Err(AppError::Forbidden(
            "Only the account owner or an admin can rename a workspace.".into(),
        ));
    }
    let name = clean_name(&req.name)?;

    // The Redirect URL and the Home page ride the SAME save as the name (David, 2026-12-12,
    // kanban t_eb21abda). `None` means the field was not in the body, so the column is LEFT ALONE
    // (an older caller, or a screen that does not show it); an empty string clears it; a value goes
    // through the ONE validator each field already has. This is the write the settings screen's
    // Save button uses, and — before this — `redirect_url` was deserialised here and then ignored,
    // so the field the customer edited never reached the database.
    let set_redirect = req.redirect_url.is_some();
    let redirect_url =
        crate::workspace_redirect::normalise(req.redirect_url.as_deref().unwrap_or(""))
            .map_err(AppError::BadRequest)?;
    let set_home = req.home_campaign_id.is_some();
    let home_campaign = match req.home_campaign_id.as_deref() {
        Some(raw) => crate::workspace_redirect::resolve_home_campaign(&state.db, id, tid, raw)
            .await
            .map_err(AppError::BadRequest)?,
        None => None,
    };

    // The SAME per-account critical section as create: two overlapping renames onto one name both
    // read dup = none and the loser hits `ux_workspaces_tenant_name` (a 500 before this fix).
    let mut tx = state.db.begin().await.map_err(crate::error::db_error)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1::text))")
        .bind(tid.to_string())
        .execute(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;

    let dup: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workspaces WHERE tenant_id = $1 AND lower(name) = lower($2) AND id <> $3",
    )
    .bind(tid)
    .bind(&name)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(crate::error::db_error)?;
    if dup.is_some() {
        return Err(AppError::Duplicate(
            "You already have a workspace with that name.".into(),
        ));
    }

    let row = sqlx::query(
        "UPDATE workspaces SET name = $1, \
                redirect_url = CASE WHEN $4 THEN $5 ELSE redirect_url END, \
                home_campaign_id = CASE WHEN $6 THEN $7 ELSE home_campaign_id END, \
                updated_at = now() \
          WHERE id = $2 AND tenant_id = $3 RETURNING id",
    )
    .bind(&name)
    .bind(id)
    .bind(tid)
    .bind(set_redirect)
    .bind(&redirect_url)
    .bind(set_home)
    .bind(home_campaign)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::Duplicate("You already have a workspace with that name.".into())
        }
        _ => crate::error::db_error(e),
    })?
    .ok_or_else(|| AppError::NotFound("Workspace not found.".into()))?;

    let workspace_id: Uuid = row.get("id");
    tx.commit().await.map_err(crate::error::db_error)?;

    // The address is claimed through the ONE writer (src/subdomains.rs), never a second INSERT
    // path: pass the same reserved-label refusal, shape rules and availability check every door
    // uses. A refusal here leaves the workspace row in place (it is still a valid workspace; the
    // onboarding screen simply asks again), and the customer is told what to change.
    if let Some(raw) = req
        .subdomain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        crate::subdomains::claim_address(&state.db, tid, workspace_id, raw).await?;
    }
    let row = sqlx::query(
        "SELECT w.id, w.name, w.is_default, w.subdomain, w.redirect_url, w.home_campaign_id, \
                c.name AS home_campaign_name \
           FROM workspaces w LEFT JOIN campaigns c ON c.id = w.home_campaign_id \
          WHERE w.id = $1",
    )
    .bind(workspace_id)
    .fetch_one(&state.db)
    .await
    .map_err(crate::error::db_error)?;
    Ok(Json(json!({ "workspace": row_json(&row) })))
}

/// POST /api/workspaces/:id/default
pub async fn set_default_workspace(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    if !may_manage(&claims) {
        return Err(AppError::Forbidden(
            "Only the account owner or an admin can change the default workspace.".into(),
        ));
    }

    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM workspaces WHERE id = $1 AND tenant_id = $2")
            .bind(id)
            .bind(tid)
            .fetch_optional(&state.db)
            .await
            .map_err(crate::error::db_error)?;
    if exists.is_none() {
        return Err(AppError::NotFound("Workspace not found.".into()));
    }

    // ONE PRESS AT A TIME PER ACCOUNT (kanban t_7f79647c). The clear and the set are two separate
    // statements, so two overlapping presses aimed at DIFFERENT workspaces both clear the old
    // default and then both set their own -- and the partial unique index
    // `ux_workspaces_one_default` (one default workspace per tenant) refuses the loser. Measured
    // live on the pre-fix binary: 24 simultaneous presses answered 11 x 200 and 13 x HTTP 500
    // ("Database error": duplicate key ... "ux_workspaces_one_default", plus cross-arm deadlocks),
    // which is exactly what a double-click on the default control showed the customer. The
    // tenant-scoped advisory lock `create_workspace` already takes makes the clear+set pair one
    // critical section, so overlapping presses serialise and every one of them answers 200. The
    // constraint arm below is the belt: any future path reaching this UPDATE without the lock
    // answers a readable 409 instead of a raw database error.
    let mut tx = state.db.begin().await.map_err(crate::error::db_error)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1::text))")
        .bind(tid.to_string())
        .execute(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;
    sqlx::query("UPDATE workspaces SET is_default = false, updated_at = now() WHERE tenant_id = $1 AND is_default")
        .bind(tid)
        .execute(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;
    let promoted = sqlx::query("UPDATE workspaces SET is_default = true, updated_at = now() WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(tid)
        .execute(&mut *tx)
        .await;
    match promoted {
        Ok(_) => {}
        Err(sqlx::Error::Database(db)) if db.constraint() == Some("ux_workspaces_one_default") => {
            return Err(AppError::Duplicate(
                "Another workspace was made the default at the same moment. Try again.".into(),
            ));
        }
        Err(e) => return Err(crate::error::db_error(e)),
    }
    tx.commit().await.map_err(crate::error::db_error)?;

    Ok(Json(json!({ "ok": true, "default_workspace_id": id })))
}

/// DELETE /api/workspaces/:id
pub async fn delete_workspace(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;
    if !may_manage(&claims) {
        return Err(AppError::Forbidden(
            "Only the account owner or an admin can delete a workspace.".into(),
        ));
    }

    // Portfolio businesses are never removed, whatever their workspace count (David's standing
    // rule: the sister companies always keep their account). Matched on the account's own name and
    // slug — the SAME marker set the tenant purge door uses.
    let (aname, aslug): (String, String) =
        sqlx::query_as("SELECT name, slug FROM accounts WHERE id = $1")
            .bind(tid)
            .fetch_optional(&state.db)
            .await
            .map_err(crate::error::db_error)?
            .ok_or_else(|| AppError::NotFound("Workspace not found.".into()))?;
    if let Some(marker) = protected_marker(&aname, &aslug) {
        return Err(AppError::Conflict(format!(
            "This is a portfolio business ('{marker}') and its workspaces cannot be deleted."
        )));
    }

    let rows = sqlx::query("SELECT id, is_default FROM workspaces WHERE tenant_id = $1")
        .bind(tid)
        .fetch_all(&state.db)
        .await
        .map_err(crate::error::db_error)?;

    if rows.len() <= 1 {
        return Err(AppError::BadRequest(
            "An account must always keep at least one workspace.".into(),
        ));
    }

    let target = rows
        .iter()
        .find(|r| r.get::<Uuid, _>("id") == id)
        .ok_or_else(|| AppError::NotFound("Workspace not found.".into()))?;
    let was_default = target.get::<bool, _>("is_default");

    // Refuse deleting the workspace the caller is signed into: the session's `wsid`, or — for a
    // token minted before the switcher shipped — the account's default. Deleting the floor you are
    // standing on would strand the session; switch away first.
    let signed_in = claims
        .wsid
        .as_deref()
        .and_then(|s| Uuid::parse_str(s).ok())
        .filter(|w| rows.iter().any(|r| r.get::<Uuid, _>("id") == *w))
        .or_else(|| {
            rows.iter()
                .find(|r| r.get::<bool, _>("is_default"))
                .map(|r| r.get::<Uuid, _>("id"))
        });
    if signed_in == Some(id) {
        return Err(AppError::Conflict(
            "You are signed into this workspace. Switch to a different workspace before deleting it."
                .into(),
        ));
    }

    let has_campaigns: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM campaigns WHERE workspace_id = $1 LIMIT 1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(crate::error::db_error)?;
    if has_campaigns.is_some() {
        return Err(AppError::Conflict(
            "This workspace still has campaigns. Move or delete them before deleting the workspace."
                .into(),
        ));
    }

    let mut tx = state.db.begin().await.map_err(crate::error::db_error)?;
    // The SAME tenant-scoped lock `set_default_workspace` takes, and taken FIRST so both writers
    // acquire it before touching workspace rows — the other order lets a press hold the advisory
    // lock while waiting for this row, and this delete hold the row while waiting for the lock (a
    // deadlock the customer would see as a 500). Without it, the replacement-default UPDATE below
    // is a second, unlocked writer of the one-default rule and can race a press into
    // `ux_workspaces_one_default`. Measured live before the fix: with the tenant lock held by
    // another session a delete answered in 0.01s, i.e. it never took it.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1::text))")
        .bind(tid.to_string())
        .execute(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;
    sqlx::query("DELETE FROM workspaces WHERE id = $1 AND tenant_id = $2")
        .bind(id)
        .bind(tid)
        .execute(&mut *tx)
        .await
        .map_err(crate::error::db_error)?;

    // never leave the account without a default
    if was_default {
        let promoted = sqlx::query(
            "UPDATE workspaces SET is_default = true, updated_at = now() \
             WHERE id = (SELECT id FROM workspaces WHERE tenant_id = $1 ORDER BY created_at LIMIT 1)",
        )
        .bind(tid)
        .execute(&mut *tx)
        .await;
        match promoted {
            Ok(_) => {}
            Err(sqlx::Error::Database(db))
                if db.constraint() == Some("ux_workspaces_one_default") =>
            {
                return Err(AppError::Conflict(
                    "Another workspace was made the default at the same moment. Try again.".into(),
                ));
            }
            Err(e) => return Err(crate::error::db_error(e)),
        }
    }
    tx.commit().await.map_err(crate::error::db_error)?;

    Ok(Json(json!({ "ok": true, "deleted": id })))
}

/// POST /api/workspaces/:id/switch — move this session's active workspace.
///
/// The switcher re-mints the session token with `wsid` set to the target workspace, reusing the
/// SAME `create_jwt` the login/signup handlers use — no second auth route. The caller may only
/// switch to a workspace inside their OWN account (`aid`); any other id answers 404. The session
/// keeps its subject, role and account — only the workspace the console shows changes.
pub async fn switch_workspace(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let tid = tenant(&claims)?;

    let row = sqlx::query(
        "SELECT id, name, is_default, subdomain FROM workspaces WHERE id = $1 AND tenant_id = $2",
    )
    .bind(id)
    .bind(tid)
    .fetch_optional(&state.db)
    .await
    .map_err(crate::error::db_error)?
    .ok_or_else(|| AppError::NotFound("Workspace not found.".into()))?;

    let session_epoch: i64 =
        sqlx::query_scalar("SELECT COALESCE(session_epoch, 1)::bigint FROM accounts WHERE id = $1")
            .bind(tid)
            .fetch_optional(&state.db)
            .await
            .map_err(crate::error::db_error)?
            .unwrap_or(1);

    let wsid = id.to_string();
    let token = crate::handlers::auth_handler::create_jwt(
        &claims.aid,
        &claims.email,
        &claims.role,
        &state.config.jwt_secret,
        Some(session_epoch),
        Some(&wsid),
    )?;

    Ok(Json(json!({
        "token": token,
        "workspace": row_json(&row),
    })))
}
