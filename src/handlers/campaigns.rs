//! Campaign handlers — list, get by slug, create.

use crate::access::feature_gate;
use crate::db::campaigns::{self, Campaign, IqsGate};
use crate::error::AppError;
use crate::features;
use crate::handlers::tri_state::double_option;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

/// The workspace this session is working in, always inside the caller's own account.
///
/// `wsid` is the token's active workspace (the switcher re-mints it). A token minted before the
/// switcher shipped, an API key or an impersonation session carries none, so the account's default
/// workspace answers — the same floor the console shows. An account with no workspace at all gets
/// the onboarding sentence instead of a 404.
pub async fn active_workspace(
    state: &AppState,
    user: &AuthenticatedUser,
    account_id: uuid::Uuid,
) -> Result<uuid::Uuid, AppError> {
    if let Some(wsid) = user.wsid.as_deref() {
        if let Ok(id) = uuid::Uuid::parse_str(wsid) {
            let found: Option<uuid::Uuid> =
                sqlx::query_scalar("SELECT id FROM workspaces WHERE id = $1 AND tenant_id = $2")
                    .bind(id)
                    .bind(account_id)
                    .fetch_optional(&state.db)
                    .await?;
            if let Some(id) = found {
                return Ok(id);
            }
        }
    }
    crate::subdomains::default_workspace(&state.db, account_id)
        .await?
        .ok_or_else(|| AppError::Conflict(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string()))
}

/// Resolve and validate an IQS-gate request into the write (kanban t_6c8d8e40).
///
/// Measured defect (live, 2026-10-01, kanban t_7f2d2995): `PUT /api/v1/campaigns/<slug>
/// {"iqs_funnel_id": null}` — the served IQS builder's own ungate arm (www-app/iqs.html,
/// `previouslyGated`) — answered **200** and kept the old value, so a campaign's survey gate could
/// never be detached. Two campaigns ended up pointing at one funnel, and because the submit path
/// (`delivery::coreswift_external::find_campaign_by_iqs_funnel`, `LIMIT 1`, no `ORDER BY`) then
/// resolved that funnel's campaign arbitrarily, IQS submissions were routed to whichever of the two
/// the planner happened to return first.
///
/// DECIDED here (the card's arm (a)) — one funnel gates at most one campaign. An absent field means
/// `Keep` (this request does not mention the column); `null` or a blank string means `Clear` (the
/// detach the builder sends); a funnel id means `Set`, but only when it parses as a UUID, names a
/// funnel that exists and belongs to THIS account, and no other campaign holds it (409).
/// A refusal rather than a silent move: no request may strip a survey from a campaign it never
/// mentioned, and the builder already detaches the old holder before attaching the new one, so the
/// UI flow is unchanged and its loop becomes belt-and-braces instead of the only guard.
///
/// The same rule exists as a partial unique index (`campaigns_iqs_funnel_id_uidx`,
/// migrations/20261002_iqs_one_campaign_per_funnel.sql), which is what closes the check-then-write
/// race; `db::campaigns::map_iqs_gate_unique_violation` turns that race into the identical 409.
async fn resolve_iqs_gate(
    state: &AppState,
    account_id: &uuid::Uuid,
    requested: Option<&Option<String>>,
    writing: Option<&uuid::Uuid>,
) -> Result<IqsGate, AppError> {
    let raw = match requested {
        None => return Ok(IqsGate::Keep),
        Some(None) => return Ok(IqsGate::Clear),
        Some(Some(raw)) => raw.trim(),
    };
    if raw.is_empty() {
        return Ok(IqsGate::Clear);
    }

    let funnel_id = uuid::Uuid::parse_str(raw).map_err(|_| {
        AppError::BadRequest(
            "iqs_funnel_id must be the id of an IQS funnel, or null to detach the survey."
                .to_string(),
        )
    })?;

    // A gate has to point at a funnel the caller can actually see: the column is a plain VARCHAR
    // with no FK, and `GET /campaigns/:slug/iqs-funnel-questions` then reads the funnel by id alone,
    // so an unvalidated write could attach a campaign to ANOTHER tenant's survey.
    let owned: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM iqs_funnels WHERE id = $1 AND account_id = $2")
            .bind(funnel_id)
            .bind(account_id)
            .fetch_one(&state.db)
            .await?;
    if owned == 0 {
        return Err(AppError::NotFound("IQS funnel not found".to_string()));
    }

    let holder: Option<String> = sqlx::query_scalar(
        "SELECT slug FROM campaigns WHERE iqs_funnel_id = $1 AND ($2::uuid IS NULL OR id <> $2) \
         ORDER BY created_at ASC, id ASC LIMIT 1",
    )
    .bind(funnel_id.to_string())
    .bind(writing.copied())
    .fetch_optional(&state.db)
    .await?;
    if let Some(other) = holder {
        return Err(AppError::Conflict(format!(
            "That survey is already attached to campaign '{other}'. A survey runs in one campaign \
             at a time — detach it there first."
        )));
    }

    Ok(IqsGate::Set(funnel_id))
}

/// Validate a caller-supplied `loyalty_program_id` BEFORE the write (kanban t_28431966).
///
/// Measured live 2026-10-02 (binary 5d0f5a81166787ed): `PUT /api/v1/campaigns/<slug>
/// {"loyalty_program_id":"<random uuid>"}` answered `500 {"error":"Internal server error"}` —
/// `campaigns_loyalty_program_id_fkey` raises SQLSTATE 23503 and nothing mapped it. Same rule as the
/// survey gate above (its sibling on this handler) and the same shape: the request boundary refuses
/// a bad id with a field-level 4xx BEFORE any write, so the row is left untouched.
///
/// The predicate is the console picker's OWN (src/handlers/loyalty.rs `list_programs`): the editor
/// offers `lp` where `c.account_id = $1 OR lp.campaign_id IS NULL`, so everything that screen offers
/// must stay writable and everything it does not offer is refused. That second clause matters: the
/// FK references `loyalty_programs(id)` GLOBALLY, so another tenant's real program SATISFIES it —
/// only a pre-write ownership check can refuse that (measured: it was accepted -> 200 before this).
///
/// Tri-state spelling is the writer's own (`Option<Option<Uuid>>`): only `Some(Some(id))` is a
/// caller-supplied pointer worth validating; `None` (absent) keeps and `Some(None)` (null) clears.
async fn resolve_loyalty_program_gate(
    state: &AppState,
    account_id: &uuid::Uuid,
    requested: Option<Option<uuid::Uuid>>,
) -> Result<(), AppError> {
    let Some(id) = requested.flatten() else {
        return Ok(());
    };
    let usable: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM loyalty_programs lp \
         LEFT JOIN campaigns c ON c.id = lp.campaign_id \
         WHERE lp.id = $1 AND (c.account_id = $2 OR lp.campaign_id IS NULL)",
    )
    .bind(id)
    .bind(account_id)
    .fetch_one(&state.db)
    .await?;
    if usable == 0 {
        // ONE message for "no such program" and "another account's program": a distinct response for
        // each would let a caller probe which ids exist (skill fk-write-refusal-field-level-4xx).
        return Err(AppError::NotFound(
            campaigns::LOYALTY_PROGRAM_REFUSAL.to_string(),
        ));
    }
    Ok(())
}

/// Does this caller act ACROSS accounts? (kanban t_734f1f94)
///
/// The operator audience is `admin`/`super_admin` — the same pair `security::auth::admin_guard`
/// admits. The role comes from a signed JWT claim or an `api_keys` row (`security::auth`), so a
/// tenant cannot mint it; an API-key caller carries the role `api_key` and is scoped like any tenant.
pub(crate) fn is_operator(user: &AuthenticatedUser) -> bool {
    user.role == "admin" || user.role == "super_admin"
}

/// Resolve the campaign named in the path for THIS caller (kanban t_734f1f94).
///
/// A tenant is scoped to its own `account_id`; a foreign slug/uuid is a 404. The operator audience
/// keeps acting across accounts, which is what the console's operator catalogue and the pre-existing
/// behaviour rely on. The scope value is the caller's RAW `account_id` — the value `list_campaigns`
/// filters on and `create_campaign` writes into the row — deliberately NOT
/// `resolve_owner_account_id`, which maps the multi-account tenants to their `accounts.tenant_id`
/// and would 404 a tenant on its own campaign (measured on a tenant's own
/// `campaigns.account_id` is its own id while its `accounts.tenant_id` names another row).
pub(crate) async fn campaign_for_caller(
    state: &AppState,
    ident: &str,
    user: &AuthenticatedUser,
) -> Result<Campaign, AppError> {
    if is_operator(user) {
        return if let Ok(id) = uuid::Uuid::parse_str(ident) {
            campaigns::get_campaign_by_id(&state.db, &id).await
        } else {
            campaigns::get_campaign_by_slug(&state.db, ident).await
        };
    }
    let account_id = uuid::Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;
    campaigns::resolve_campaign_for_account(&state.db, ident, &account_id).await
}

/// GET /api/v1/campaigns — list campaigns scoped to authenticated user's account.
pub async fn list_campaigns(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let account_id = uuid::Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;
    let workspace_id = active_workspace(&state, &user, account_id).await?;
    let address = crate::subdomains::address_for_workspace(&state.db, workspace_id).await?;
    let campaigns =
        campaigns::list_campaigns_for_workspace(&state.db, &account_id, &workspace_id).await?;
    let label = address.as_ref().and_then(|a| a.subdomain.clone());
    let items: Vec<Value> = campaigns
        .iter()
        .map(|c| {
            let mut v = json!(c);
            if let Some(obj) = v.as_object_mut() {
                if let (Some(label), Some(ws)) = (label.as_deref(), address.as_ref()) {
                    obj.insert(
                        "public_url".into(),
                        json!(crate::subdomains::campaign_url(label, &c.r#type, &c.path)),
                    );
                    obj.insert("workspace_name".into(), json!(ws.name));
                } else {
                    obj.insert("public_url".into(), Value::Null);
                }
            }
            v
        })
        .collect();
    Ok(Json(json!({
        "campaigns": items,
        "workspace": address.as_ref().map(|a| json!({
            "id": a.workspace_id,
            "name": a.name,
            "subdomain": a.subdomain,
            "url": a.subdomain.as_deref().map(crate::subdomains::url_for),
        })),
        // The public path map (David, 2027-01-01): the console, the API and the MCP door all read
        // the ONE table in `campaign_paths`, and this hands it to the interface so a customer can
        // see which folder each mechanic lives in.
        "path_map": crate::campaign_paths::listing(),
        "needs_workspace": label.is_none(),
        "message": if label.is_none() { Value::String(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.to_string()) } else { Value::Null },
    })))
}

/// GET /api/v1/campaigns/:slug — the caller's OWN campaign (kanban t_734f1f94).
///
/// This route used to be registered without an `AuthenticatedUser` extractor, so it answered
/// ANONYMOUSLY about any campaign (`GET /campaigns/<slug>` -> 200 with the whole row, measured live
/// on the pre-fix binary) — the widest arm of the class. It is a console read: the served shells
/// read the public per-campaign contracts instead (`/api/v1/embed/campaign/:slug`, `/api/v1/play/:id`),
/// which are untouched and still answer anonymous callers.
pub async fn get_campaign(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    Ok(Json(json!({ "campaign": campaign })))
}

/// GET /api/v1/campaigns/by-subdomain/:slug — public campaigns for a tenant subdomain.
///
/// Listed from the callers', not the tenant's, point of view — but the ROWS are the tenant's, so the
/// projection is redacted exactly like the other anonymous surface arms (kanban t_eeed1bba): the
/// whole `campaigns.config` blob used to answer here, carrying the tenant's Marketing Boost
/// credential to any caller with no token at all.
pub async fn get_campaigns_by_subdomain(
    State(state): State<AppState>,
    Path(t_slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let account_id = campaigns::get_account_by_slug(&state.db, &t_slug).await?;
    let mut campaigns = campaigns::list_campaigns(&state.db, &account_id).await?;
    for campaign in campaigns.iter_mut() {
        campaign.config = crate::security::public_projection::public_config(&campaign.config);
        // Same projection, second credential column (kanban t_10559717): the row serialises the
        // whole `delivery_config` jsonb, which carries the direct-API `api_key` / `webhook_url`
        // vocabulary. Anonymous route, so it is projected; the tenant's own authenticated list
        // (`GET /api/v1/campaigns`) keeps the raw column, as the IQS / delivery panels expect.
        campaign.delivery_config =
            crate::security::public_projection::public_delivery_config(&campaign.delivery_config);
    }
    Ok(Json(json!({ "campaigns": campaigns })))
}

/// Input for creating a campaign.
#[derive(Deserialize)]
pub struct CreateCampaignBody {
    pub name: String,
    pub r#type: String,
    pub tag_namespace: String,
    pub config: Option<Value>,
    pub outcome_tags: Option<Value>,
    pub delivery_method: Option<String>,
    pub delivery_config: Option<Value>,
    pub loyalty_program_id: Option<uuid::Uuid>,
    pub loyalty_points_per_play: Option<i32>,
    pub auto_enroll_loyalty: Option<bool>,
    pub theme: Option<Value>,
    /// The campaign's public path (David, 2026-12-09). Absent = use the generated slug. Present =
    /// normalised and checked free in the create door before any gate, then bound into the INSERT.
    pub path: Option<String>,
    /// IQS survey gate, tri-state: absent = leave it, `null` or `""` = detach, an id = attach.
    /// See `double_option` for why the plain `Option<Option<String>>` shape was not enough.
    #[serde(default, deserialize_with = "double_option")]
    pub iqs_funnel_id: Option<Option<String>>,
}

/// POST /api/v1/campaigns — create campaign (authenticated + feature-gated).
pub async fn create_campaign(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<CreateCampaignBody>,
) -> Result<Json<Value>, AppError> {
    // Feature gate: check if account can create campaigns of this mechanic type.
    // Honors the `all_mechanics` catch-all with explicit-disable override.
    let account_id = uuid::Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    // ── The address gate (David, 2026-12-11, kanban t_a3b25c31) ────────────────────────────────
    // HARD BLOCK: a WORKSPACE without an address cannot create anything customers are meant to
    // open, because every campaign lives on that workspace's own link. The refusal is a 409 with
    // the sentence the console shows ("Create your workspace first…"), checked FIRST so nothing is
    // inserted first.
    let workspace_id = active_workspace(&state, &user, account_id).await?;
    crate::subdomains::require_address(&state.db, workspace_id).await?;

    // ── Identity validation (kanban t_a56c03a1) ────────────────────────────────────────────
    // Measured live 2026-10-02 on binary f03d7fe8: this route answered 200 for `name: ""` and
    // created a campaign whose console row renders as a blank <td>, and 200 for `tag_namespace: ""`,
    // whose outcome tags are `_entrant`/`_winner` — one shared vocabulary for the whole account.
    // Both columns are NOT NULL with no default, so an empty string is the only way a caller can
    // omit them, and nothing rejected it.
    //
    // Arm picked by measurement: REJECT (400). The fleet's only caller, www-admin/index.html,
    // always sends `name` and turns a 400 into `alert(e.message)` — the same path the mechanic-403
    // takes (API.handle throws `new Error(d.error)`, Campaigns.save's catch alerts it) — so the
    // operator is told. Defaulting would silently create rows an operator still cannot tell apart.
    // The DB keeps the same invariant (campaigns_name_not_blank / campaigns_tag_namespace_not_blank
    // + campaigns_account_tag_namespace_uidx, migrations/20261002_campaign_identity_not_blank.sql).
    let name = body.name.trim();
    if name.is_empty() {
        return Err(AppError::BadRequest(
            "Campaign name is required.".to_string(),
        ));
    }
    let tag_namespace = body.tag_namespace.trim();
    if tag_namespace.is_empty() {
        return Err(AppError::BadRequest(
            "Campaign tag namespace is required.".to_string(),
        ));
    }
    if campaigns::tag_namespace_taken(&state.db, &account_id, tag_namespace).await? {
        return Err(AppError::BadRequest(format!(
            "Tag namespace '{}' is already used by another campaign in this account. \
             Every outcome tag of this campaign is prefixed with it, so it must be unique per account.",
            tag_namespace
        )));
    }

    // ── The public path (David, 2026-12-09, bus 4885) ─────────────────────────────────────────
    // Format rules and reserved words answer FIRST (a 400 from a helper that names the rule), then
    // uniqueness (a 409 naming the campaign that already owns the path). The DB index
    // campaigns_account_path_uidx decides the same question under concurrency; this pre-check exists
    // so the ordinary caller gets a sentence instead of a constraint name.
    let public_path = match body
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(raw) => {
            Some(crate::campaign_path::require_free(&state.db, workspace_id, raw, None).await?)
        }
        None => None,
    };

    let has_access =
        feature_gate::has_mechanic_access(&state, &user.account_id, &body.r#type).await?;
    if !has_access {
        // A type that names no `mechanic_<type>` feature anywhere is a BAD REQUEST, not an upgrade.
        // Measured live 2026-10-30: `type:"spin"` (this install's vocabulary is `spin_wheel`) was
        // answered `403 "Your plan does not include the 'spin' mechanic. Upgrade to access this
        // feature."` — i.e. the customer was asked to pay for a mechanic that does not exist. An
        // `all_mechanics` holder never reaches this arm (the catch-all allows them), so converting
        // an unknown type to 400 cannot regress them.
        if !feature_gate::mechanic_type_is_known(&state, &body.r#type).await? {
            return Err(AppError::BadRequest(format!(
                "Unknown campaign type '{}'. A campaign type must be one of this install's \
                 mechanics (for example `spin_wheel`, `quiz`, `raffle`).",
                body.r#type
            )));
        }
        return Err(AppError::Forbidden(format!(
            "Your plan does not include the '{}' mechanic. Upgrade to access this feature.",
            body.r#type
        )));
    }

    // The plan's CAMPAIGN allowance, enforced on the creation door (measured 2026-10-17, cron
    // `default`): the Free tier advertises `max_campaigns = 1`, `/me/usage` counts against it, and
    // `enforce_feature_limit` already guards `max_tags` — but nothing on this path read the number,
    // so an account at 1/1 created a SECOND campaign and answered 200. Same call, same key
    // vocabulary and the same 402 sentence as the tags door, so the operator is told which limit
    // was hit and what raises it. Unlimited tiers (-1) and tier-less accounts pass untouched, and
    // the UPDATE path is deliberately NOT gated: an account at its cap can still edit what it has.
    features::enforce_feature_limit(&state.db, &user.account_id, "max_campaigns", "Campaigns")
        .await?;
    // A team member's own campaign cap (the owner sets it per seat).
    crate::team_ctx::enforce_member_campaign_limit(&state.db).await?;

    // A creation request may gate the new campaign in the same INSERT (kanban t_6c8d8e40). This
    // field used to be accepted and silently dropped — the same "write that cannot happen" the PUT
    // clear was. A campaign that does not exist yet can never be the funnel's current holder, so
    // only the id/ownership rules can refuse here.
    let iqs_gate = resolve_iqs_gate(&state, &account_id, body.iqs_funnel_id.as_ref(), None).await?;

    // The same rule applies on the creation door (kanban t_28431966): this INSERT binds the same
    // campaign.loyalty_program_id FK, so an id this caller cannot use must be refused here too
    // instead of surfacing the INSERT's 23503 as a 500. Reached only after the plan gate above, so
    // the mechanic-403 a plan-less tenant sees is unchanged.
    resolve_loyalty_program_gate(&state, &account_id, Some(body.loyalty_program_id)).await?;

    let input = campaigns::CreateCampaignInput {
        name: name.to_string(),
        r#type: body.r#type,
        tag_namespace: tag_namespace.to_string(),
        config: body.config,
        outcome_tags: body.outcome_tags,
        delivery_method: body.delivery_method,
        delivery_config: body.delivery_config,
        account_id,
        workspace_id,
        path: public_path,
        loyalty_program_id: body.loyalty_program_id,
        loyalty_points_per_play: body.loyalty_points_per_play,
        auto_enroll_loyalty: body.auto_enroll_loyalty,
        theme: body.theme,
        iqs_funnel_id: match iqs_gate {
            IqsGate::Set(fid) => Some(fid.to_string()),
            IqsGate::Keep | IqsGate::Clear => None,
        },
    };

    let campaign = match campaigns::create_campaign(&state.db, &input).await {
        Ok(c) => c,
        Err(AppError::Conflict(msg)) => {
            // The pre-check names the owner; if the index decided a race instead, re-read to name
            // the winner too. Any other conflict (e.g. the IQS funnel gate) is re-thrown unchanged.
            if let Some(p) = input.path.as_deref() {
                if let Some(owner) =
                    crate::campaign_path::owner(&state.db, workspace_id, p, None).await?
                {
                    return Err(AppError::Conflict(crate::campaign_path::refusal(p, &owner)));
                }
            }
            return Err(AppError::Conflict(msg));
        }
        Err(e) => return Err(e),
    };
    // Every new campaign starts with its six lifecycle emails, pre-filled for the mechanic the
    // tenant picked (David 2026-12-02). Seeding is idempotent and never overwrites an edit, so a
    // failure here must not fail the campaign: the operator panel re-seeds on first open.
    if let Err(e) =
        crate::campaign_emails::seed_defaults(&state.db, campaign.id, &campaign.r#type).await
    {
        tracing::warn!(campaign = %campaign.slug, "campaign email seeding failed: {e}");
    }
    Ok(Json(json!({ "campaign": campaign })))
}

/// Input for updating a campaign.
#[derive(Deserialize)]
pub struct UpdateCampaignBody {
    pub name: Option<String>,
    pub config: Option<Value>,
    pub outcome_tags: Option<Value>,
    pub delivery_method: Option<String>,
    pub delivery_config: Option<Value>,
    pub branding: Option<Value>,
    /// Tri-state loyalty program (kanban t_2371942d): absent = leave it, `null` = detach, an id =
    /// attach. The plain `Option<Option<Uuid>>` read `null` as "keep", so a campaign's loyalty
    /// program could never be detached. See `double_option`.
    #[serde(default, deserialize_with = "double_option")]
    pub loyalty_program_id: Option<Option<uuid::Uuid>>,
    pub loyalty_points_per_play: Option<i32>,
    pub auto_enroll_loyalty: Option<bool>,
    pub theme: Option<Value>,
    /// IQS survey gate, tri-state: absent = leave it, `null` or `""` = detach, an id = attach.
    /// See `double_option` for why the plain `Option<Option<String>>` shape was not enough.
    #[serde(default, deserialize_with = "double_option")]
    pub iqs_funnel_id: Option<Option<String>>,
    /// The campaign's public path (David, 2026-12-09). Absent = leave the live link untouched, so
    /// renaming a campaign never silently moves a link customers already have. Present = normalised,
    /// format/reserved checked, and refused with a 409 when ANOTHER campaign still owns it.
    pub path: Option<String>,
    /// The operator's own publish / pause control (cron 2026-11-16).
    ///
    /// `campaigns.status` was a write-only column: the signup-side INSERT hard-codes `'active'` and
    /// the CLONE door INSERTs `'draft'`, so the console's own words — *"it is a draft, publish it
    /// when you are ready"* — named an action NO surface could perform. A cloned campaign could
    /// never be played, and a live campaign could not be stopped for a season without DELETING it
    /// (which throws its entries away). The play door already refuses anything that is not `active`
    /// and the play page already renders that refusal as "This campaign is not accepting entries
    /// right now", so only the writer was missing.
    ///
    /// Accepted: `active` (accepting entries) and `paused` (not accepting entries). A clone's
    /// `draft` is published by sending `active`. Absent = leave the column untouched.
    pub status: Option<String>,
}

/// PUT /api/v1/campaigns/:slug — update campaign (authenticated).
pub async fn update_campaign(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
    Json(body): Json<UpdateCampaignBody>,
) -> Result<Json<Value>, AppError> {
    // Resolve the campaign by slug or UUID, scoped to the caller (kanban t_734f1f94): a tenant may
    // only write its own row, the operator audience still acts across accounts.
    let campaign = campaign_for_caller(&state, &slug, &user).await?;

    // A rename to "" (or to whitespace) left the row exactly as blank as an empty create did:
    // measured live 2026-10-02 (binary f03d7fe8) `PUT /api/v1/campaigns/:slug {"name":""}` -> 200
    // with `name=''` in the DB, and the console's Edit form sends whatever the operator typed
    // (www-admin/index.html doSave: `{ name: cf.name, config }`), so clearing the Name box and
    // saving produced a nameless campaign. Same refusal and same shape as the create path
    // (kanban t_a56c03a1). A non-empty rename is still trimmed and stored.
    let new_name: Option<String> = match body.name.as_deref() {
        Some(n) => {
            let trimmed = n.trim();
            if trimmed.is_empty() {
                return Err(AppError::BadRequest(
                    "Campaign name is required.".to_string(),
                ));
            }
            Some(trimmed.to_string())
        }
        None => None,
    };

    // Merge branding into existing campaign config if provided
    let config: Option<Value> = if let Some(ref branding) = body.branding {
        let mut merged = body
            .config
            .clone()
            .unwrap_or_else(|| campaign.config.clone());
        if let Some(obj) = merged.as_object_mut() {
            obj.insert("branding".to_string(), branding.clone());
        }
        Some(merged)
    } else {
        body.config.clone()
    };

    // Validate the requested survey gate BEFORE any write: a refusal here (bad id / foreign funnel /
    // funnel already held) must leave the row untouched (kanban t_6c8d8e40).
    let iqs_gate = resolve_iqs_gate(
        &state,
        &campaign.account_id,
        body.iqs_funnel_id.as_ref(),
        Some(&campaign.id),
    )
    .await?;

    // The operator's publish / pause control (cron 2026-11-16). Validated BEFORE any write, exactly
    // like the gates above: an unknown word must 400 with the two words that work, never reach the
    // column (there is no CHECK on `campaigns.status`, so the API is the only guard).
    let new_status: Option<&'static str> = match body.status.as_deref().map(str::trim) {
        None => None,
        Some(s) if s.eq_ignore_ascii_case("active") => Some("active"),
        Some(s) if s.eq_ignore_ascii_case("paused") => Some("paused"),
        Some(other) => {
            return Err(AppError::BadRequest(format!(
                "Unknown campaign status '{other}'. Send 'active' to accept entries again, or \
                 'paused' to stop accepting them."
            )))
        }
    };

    // The public path (David, 2026-12-09, bus 4885): validated and checked free BEFORE any write,
    // excluding this campaign so saving its own path is not a conflict with itself. A rename must
    // refuse a path another campaign still owns (409 naming it) and never move the link silently.
    let workspace_id = match campaign.workspace_id {
        Some(w) => w,
        None => active_workspace(&state, &user, campaign.account_id).await?,
    };
    let new_path: Option<String> = match body
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(raw) => Some(
            crate::campaign_path::require_free(
                &state.db,
                campaign.workspace_id.unwrap_or(workspace_id),
                raw,
                Some(campaign.id),
            )
            .await?,
        ),
        None => None,
    };

    // NOTHING TO PAY MEANS NOT PUBLISHABLE (cron 2026-11-16). The play doors answer a player with
    // "This campaign isn't ready to play yet — please check back soon" when the prize pool is empty
    // (`handlers::spin_handler`, `handlers::scratch_handler`), and no owner screen said so: the row
    // read `active` and the operator believed it was live while every player hit a wall. Publishing
    // is refused here, by name, with the fix, and the row is left exactly as it was. The pool that
    // will exist afterwards is what is judged — the same request may carry the prizes.
    if new_status == Some("active")
        && crate::mechanics::prize_draw::pays_from_prize_pool(&campaign.r#type)
    {
        let effective_config = config.as_ref().unwrap_or(&campaign.config);
        if crate::mechanics::prize_draw::pool_prize_count(effective_config) == 0 {
            return Err(AppError::BadRequest(format!(
                "This campaign has no prizes yet, so nobody could play it. Add at least one prize \
                 under Prizes, then publish — it stays '{}' until you do.",
                campaign.status
            )));
        }
    }

    // Validate the requested loyalty program BEFORE any write (kanban t_28431966), same shape as the
    // survey gate above: an id this caller cannot use must never reach the FK (a 500), and the
    // refusal must leave the row untouched.
    resolve_loyalty_program_gate(&state, &campaign.account_id, body.loyalty_program_id).await?;

    let campaign = match campaigns::update_campaign(
        &state.db,
        &campaign.id,
        new_name.as_deref(),
        config.as_ref(),
        body.outcome_tags.as_ref(),
        body.delivery_method.as_deref(),
        body.delivery_config.as_ref(),
        body.loyalty_program_id,
        body.loyalty_points_per_play,
        body.auto_enroll_loyalty,
        iqs_gate,
        new_path.as_deref(),
        new_status,
    )
    .await
    {
        Ok(c) => c,
        Err(AppError::Conflict(msg)) => {
            // Same refinement as the create door: name the campaign that won the race, if any.
            if let Some(p) = new_path.as_deref() {
                if let Some(owner) = crate::campaign_path::owner(
                    &state.db,
                    campaign.workspace_id.unwrap_or(workspace_id),
                    p,
                    Some(campaign.id),
                )
                .await?
                {
                    return Err(AppError::Conflict(crate::campaign_path::refusal(p, &owner)));
                }
            }
            return Err(AppError::Conflict(msg));
        }
        Err(e) => return Err(e),
    };

    // Persist an optional theme into surface_config.theme (deep merge).
    if let Some(ref theme) = body.theme {
        campaigns::merge_campaign_theme(&state.db, &campaign.id, theme).await?;
    }

    Ok(Json(json!({ "campaign": campaign })))
}

/// GET /api/v1/campaigns/:slug/impact — the REAL numbers a delete dialog must state before it
/// destroys anything: how many entries, how many distinct leads, how many recorded results, how
/// many kiosk plays, and whether this workspace's leads are already safe in CoreSwift.
///
/// David, 2026-12-11 (kanban t_3afd8d6a, comment 4): "There should be a warning when deleting a
/// campaign — tell them to download that data... Plus that will be a good sell, because all that
/// information gets pushed to CoreSwift if they have an account and are connected." The CoreSwift
/// sentence is therefore CONDITIONAL on a real connection, never a reassuring lie.
pub async fn campaign_impact(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let (entries, leads, results): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(DISTINCT contact_id)::bigint,
                count(*) FILTER (WHERE outcome IS NOT NULL OR score IS NOT NULL)::bigint
           FROM entries WHERE campaign_id = $1",
    )
    .bind(campaign.id)
    .fetch_one(&state.db)
    .await?;
    // A database that predates the kiosk surface answers 0 rather than failing the dialog: the
    // warning must still be able to open.
    let kiosk_plays: i64 =
        sqlx::query_scalar("SELECT count(*)::bigint FROM kiosk_submissions WHERE campaign_id = $1")
            .bind(campaign.id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
    let coreswift_connected =
        crate::delivery::coreswift_external::get_coreswift_connection(&state, &campaign.account_id)
            .await
            .is_some();

    Ok(Json(json!({
        "campaign": {
            "id": campaign.id,
            "name": campaign.name,
            "slug": campaign.slug,
            "status": campaign.status,
        },
        "entries": entries,
        "leads": leads,
        "results": results,
        "kiosk_plays": kiosk_plays,
        "coreswift_connected": coreswift_connected,
    })))
}

/// GET /api/v1/campaigns/:slug/export.csv — this campaign's data as a CSV the owner can keep.
///
/// One row per entry, carrying the lead a human would want (name, email, phone, business), what
/// happened (score, outcome, tags) and when, plus the campaign it came from. This is a RETENTION
/// feature, not a feature of deleting: the same action sits on every campaign row and on the Leads
/// screen, so a customer can take their data any time (David, 2026-12-11).
pub async fn export_campaign_csv(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<axum::response::Response, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let rows: Vec<(
        chrono::DateTime<chrono::Utc>,
        Option<i32>,
        Option<String>,
        Option<Vec<String>>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT e.created_at, e.score, e.outcome, e.tags_applied,
                c.first_name, c.last_name, c.email, c.phone, c.business_name
           FROM entries e
           JOIN contacts c ON c.id = e.contact_id
          WHERE e.campaign_id = $1
          ORDER BY e.created_at",
    )
    .bind(campaign.id)
    .fetch_all(&state.db)
    .await?;

    let mut out =
        String::from("campaign,entered_at,name,email,phone,business,score,outcome,tags\n");
    for (at, score, outcome, tags, first, last, email, phone, business) in rows {
        let name = format!(
            "{} {}",
            first.unwrap_or_default().trim(),
            last.unwrap_or_default().trim()
        )
        .trim()
        .to_string();
        let cells = [
            campaign.name.clone(),
            at.to_rfc3339(),
            name,
            email.unwrap_or_default(),
            phone.unwrap_or_default(),
            business.unwrap_or_default(),
            score.map(|s| s.to_string()).unwrap_or_default(),
            outcome.unwrap_or_default(),
            tags.unwrap_or_default().join("; "),
        ];
        out.push_str(
            &cells
                .iter()
                .map(|c| csv_cell(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }

    let filename = format!(
        "{}-data.csv",
        campaign
            .slug
            .replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "-")
    );
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/csv; charset=utf-8".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", filename),
            ),
        ],
        out,
    )
        .into_response())
}

/// One CSV cell: quote when the value carries a comma, quote or newline; double the quotes. A
/// leading =, +, - or @ is prefixed with a single quote so a spreadsheet cannot execute a lead's
/// own text as a formula (the file is opened by a human in Excel/Sheets).
pub(crate) fn csv_cell(value: &str) -> String {
    let mut v = value.to_string();
    if v.starts_with(['=', '+', '-', '@']) {
        v.insert(0, '\'');
    }
    if v.contains(',') || v.contains('"') || v.contains('\n') || v.contains('\r') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

/// DELETE /api/v1/campaigns/:slug — delete campaign by slug (authenticated).
pub async fn delete_campaign_by_id(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    // Slug or UUID, scoped to the caller (kanban t_734f1f94) — a foreign campaign is a 404, so a
    // guessed slug can no longer delete another tenant's row.
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let deleted = campaigns::delete_campaign(&state.db, &campaign.id).await?;
    if !deleted {
        return Err(AppError::NotFound("Campaign not found".to_string()));
    }

    Ok(Json(json!({ "status": "deleted" })))
}

/// POST /api/v1/campaigns/:slug/clone — Clone a campaign with all config
pub async fn clone_campaign(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
) -> Result<Json<Value>, AppError> {
    // The SOURCE must be the caller's own campaign (kanban t_734f1f94): before this check any
    // tenant could clone another tenant's campaign — config, delivery_config, theme and all — into
    // its own account (measured live: a foreign slug cloned -> 200, the copy landed under the
    // caller's account_id).
    let original = campaign_for_caller(&state, &slug, &user).await?;
    let new_name = format!("{} (Copy)", original.name);
    let new_slug = campaigns::generate_clone_slug(&original.name);
    let account_id = uuid::Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;
    let new_id = uuid::Uuid::new_v4();
    let workspace_id = match original.workspace_id {
        Some(w) => w,
        None => active_workspace(&state, &user, account_id).await?,
    };
    let clone_path =
        crate::campaign_path::default_for_new(&state.db, workspace_id, &new_slug).await?;

    // The clone must NOT inherit its source's `tag_namespace` (kanban t_a56c03a1): every outcome tag
    // is `{tag_namespace}_*` and `tags` is UNIQUE per account, so copying it made the copy's audience
    // the same tag rows as the original's — the two campaigns were indistinguishable downstream.
    // Derive a fresh, collision-checked namespace (the unique index is the backstop).
    let new_tag_namespace =
        campaigns::clone_tag_namespace(&state.db, &account_id, &original.tag_namespace).await?;

    // A CLONE is a new campaign, so it spends the same allowance the create door does (measured
    // 2026-10-17: this INSERT had no gate either, so an account at its cap could clone its way past
    // the limit). Refused before the INSERT, and the foreign-slug 404 above still answers first.
    features::enforce_feature_limit(&state.db, &user.account_id, "max_campaigns", "Campaigns")
        .await?;

    sqlx::query(
        r#"INSERT INTO campaigns (id, account_id, workspace_id, name, slug, path, type, status, config, tag_namespace, outcome_tags, delivery_method, delivery_config, loyalty_program_id, loyalty_points_per_play, auto_enroll_loyalty)
           VALUES ($1, $2, $15, $3, $4, $14, $5, 'draft', $6, $7, $8, $9, $10, $11, $12, $13)"#
    )
    .bind(new_id)
    .bind(account_id)
    .bind(&new_name)
    .bind(&new_slug)
    .bind(&original.r#type)
    .bind(&original.config)
    .bind(&new_tag_namespace)
    .bind(&original.outcome_tags)
    .bind(&original.delivery_method)
    .bind(&original.delivery_config)
    .bind(original.loyalty_program_id)
    .bind(original.loyalty_points_per_play)
    .bind(original.auto_enroll_loyalty)
    .bind(&clone_path)
    .bind(workspace_id)
    .execute(&state.db)
    .await?;

    // The copy must carry the SOURCE's entry-form fields (cron 2026-10-18): they live in
    // `campaign_custom_fields`, not in `campaigns.config`, so an INSERT of the campaign alone
    // produced a clone that silently asked its customers for none of the questions the original
    // asked. New row ids, the operator's own order and labels kept, and the expiry of the source's
    // pointer decided per field — a clone is a new campaign, so nothing is shared between them.
    // A failure here is not fatal to the clone: an operator who can see a campaign missing its
    // extra questions can add them back, whereas a half-finished clone they cannot see is worse.
    if let Err(e) = sqlx::query(
        r#"INSERT INTO campaign_custom_fields
                (id, campaign_id, field_key, field_label, field_type, sort_order, required, options)
           SELECT gen_random_uuid(), $1, field_key, field_label, field_type, sort_order, required, options
             FROM campaign_custom_fields WHERE campaign_id = $2"#,
    )
    .bind(new_id)
    .bind(original.id)
    .execute(&state.db)
    .await
    {
        tracing::warn!(
            campaign = %new_id,
            source = %original.id,
            error = %e,
            "campaign cloned without its entry-form fields"
        );
    }

    let cloned = campaigns::get_campaign_by_slug(&state.db, &new_slug).await?;
    Ok(Json(json!({ "campaign": cloned })))
}
