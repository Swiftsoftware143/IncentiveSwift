//! Campaign database operations.

use crate::error::AppError;
use crate::mechanics::prize_draw;
use serde_json::Value as JsonValue;
use sqlx::PgPool;
use uuid::Uuid;

/// Valid mechanic types.
pub const VALID_MECHANIC_TYPES: &[&str] = &[
    "score_reveal",
    "spin_wheel",
    "scratch_card",
    "personality",
    "calculator",
    "mystery",
    "countdown",
    "poll",
    "chat",
    "leaderboard",
    "raffle",
    "long_form_qualifier",
    "quiz",
    "loyalty",
    "b2b_loyalty",
];

/// Input for creating a campaign.
#[derive(Debug, serde::Deserialize)]
pub struct CreateCampaignInput {
    pub name: String,
    pub r#type: String,
    pub tag_namespace: String,
    pub config: Option<JsonValue>,
    pub outcome_tags: Option<JsonValue>,
    pub delivery_method: Option<String>,
    pub delivery_config: Option<JsonValue>,
    pub account_id: Uuid,
    /// The workspace that owns it. The handler resolves the session's active workspace and the hard
    /// block guarantees it has an address before this struct is built.
    pub workspace_id: Uuid,
    /// The campaign's public path segment (David, 2026-12-09). Stored, never a baked host; the
    /// handler validates and checks uniqueness, the column is NOT NULL and the
    /// `campaigns_account_path_uidx` index is the backstop. `None` on this INPUT means "use the
    /// generated slug", which is what every pre-path caller and every clone wants.
    pub path: Option<String>,
    pub loyalty_program_id: Option<Uuid>,
    pub loyalty_points_per_play: Option<i32>,
    pub auto_enroll_loyalty: Option<bool>,
    pub theme: Option<JsonValue>,
    /// IQS funnel to gate this campaign with at creation. `None` = no gate. Written in the same
    /// INSERT as the rest of the row (kanban t_6c8d8e40): the route used to ACCEPT this field and
    /// silently drop it, which is the same "write that cannot happen" the PUT clear was.
    pub iqs_funnel_id: Option<String>,
}

/// A campaign record.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Campaign {
    pub id: uuid::Uuid,
    pub name: String,
    pub slug: String,
    /// The public path segment — what `/play/<segment>` matches on a tenant host. Backfilled from
    /// `slug` by migrations/zzzzzzz_is47_campaign_path.sql and unique per account.
    pub path: String,
    pub r#type: String,
    pub status: String,
    #[serde(rename = "config")]
    pub config: serde_json::Value,
    pub tag_namespace: String,
    pub outcome_tags: serde_json::Value,
    pub delivery_method: String,
    pub delivery_config: serde_json::Value,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub account_id: uuid::Uuid,
    /// The WORKSPACE this campaign belongs to (David, 2026-12-11). Every campaign lives on its
    /// workspace's address; the column is what makes "one workspace cannot see another's" true.
    pub workspace_id: Option<uuid::Uuid>,
    /// Optional loyalty program linked to this campaign
    pub loyalty_program_id: Option<uuid::Uuid>,
    /// Points awarded per play that goes to the linked loyalty program
    pub loyalty_points_per_play: i32,
    /// Auto-enroll players into the loyalty program when they play
    pub auto_enroll_loyalty: bool,
    /// Optional IQS funnel linked to this campaign (stores funnel UUID as string; column is VARCHAR)
    pub iqs_funnel_id: Option<String>,
    /// The campaign clock (migration 20261202_campaign_clock.sql). `ends_at` is what the
    /// midpoint / last-chance / wrap-up emails fire against; NULL means the campaign never closes.
    pub starts_at: Option<chrono::DateTime<chrono::Utc>>,
    pub ends_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Validate mechanic type string.
pub fn validate_mechanic_type(type_str: &str) -> bool {
    VALID_MECHANIC_TYPES.contains(&type_str)
}

/// Is `tag_namespace` already taken by another campaign in this account? (kanban t_a56c03a1)
///
/// Case-INSENSITIVE on purpose: every outcome tag a campaign applies is `{tag_namespace}_*`
/// (`entries.rs` determine_outcome, `score_reveal_handler.rs`, `long_form_qualifier_handler.rs`,
/// `mystery_handler.rs`) and `public.tags` is `UNIQUE (account_id, lower(name))`, so `Summer` and
/// `summer` name the SAME tag vocabulary. Two campaigns sharing it makes their audiences
/// indistinguishable. The `campaigns_account_tag_namespace_uidx` index
/// (migrations/20261002_campaign_identity_not_blank.sql) is the class-wide backstop; this is the
/// check that turns the collision into a 400 instead of a unique-violation 500.
pub async fn tag_namespace_taken(
    pool: &PgPool,
    account_id: &Uuid,
    tag_namespace: &str,
) -> Result<bool, AppError> {
    let taken: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM campaigns \
         WHERE account_id = $1 AND lower(tag_namespace) = lower($2) LIMIT 1",
    )
    .bind(account_id)
    .bind(tag_namespace)
    .fetch_optional(pool)
    .await?;

    Ok(taken.is_some())
}

/// A tag namespace for a CLONE that cannot collide with its source (kanban t_a56c03a1).
///
/// `clone_campaign` used to copy `tag_namespace` verbatim, so EVERY clone produced a second campaign
/// whose outcome tags are the same strings as its source's — and since `tags` is unique per account
/// (and `entries.tags_applied` is what segments an audience), the copy and the original were
/// indistinguishable. Bounded retry against the live table; the unique index is the backstop.
pub async fn clone_tag_namespace(
    pool: &PgPool,
    account_id: &Uuid,
    source: &str,
) -> Result<String, AppError> {
    for _ in 0..8 {
        let candidate = format!("{}-clone-{}", source, &Uuid::new_v4().to_string()[..8]);
        if !tag_namespace_taken(pool, account_id, &candidate).await? {
            return Ok(candidate);
        }
    }
    Ok(Uuid::new_v4().to_string())
}

/// Get a campaign by its slug.
pub async fn get_campaign_by_slug(pool: &PgPool, slug: &str) -> Result<Campaign, AppError> {
    let campaign = sqlx::query_as::<_, Campaign>(
        r#"SELECT id, name, slug, path, type as "type", status,
                  config, tag_namespace,
                  outcome_tags,
                  delivery_method, delivery_config,
                  created_at,
                  account_id,
                  workspace_id,
                  loyalty_program_id,
                  loyalty_points_per_play,
                  auto_enroll_loyalty,
                  iqs_funnel_id,
                  starts_at, ends_at
           FROM campaigns WHERE slug = $1"#,
    )
    .bind(slug)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;

    Ok(campaign)
}

/// Get a campaign by its slug, but ONLY when it belongs to `account_id` — otherwise 404.
///
/// SECURITY (kanban t_b7f3c191): `get_campaign_by_slug` above takes no caller, so every route that
/// resolves a campaign from a path slug alone answers about another account's campaign. This is the
/// scoped variant; the integration-binding routes use it so a foreign slug cannot reach the
/// `integration_targets` rows behind it. 404 (never 403) is this app's convention: a 403 would
/// confirm the slug exists somewhere.
pub async fn get_campaign_by_slug_for_account(
    pool: &PgPool,
    slug: &str,
    account_id: &Uuid,
) -> Result<Campaign, AppError> {
    let campaign = sqlx::query_as::<_, Campaign>(
        r#"SELECT id, name, slug, path, type as "type", status,
                  config, tag_namespace,
                  outcome_tags,
                  delivery_method, delivery_config,
                  created_at,
                  account_id,
                  workspace_id,
                  loyalty_program_id,
                  loyalty_points_per_play,
                  auto_enroll_loyalty,
                  iqs_funnel_id,
                  starts_at, ends_at
           FROM campaigns WHERE slug = $1 AND account_id = $2"#,
    )
    .bind(slug)
    .bind(account_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;

    Ok(campaign)
}

/// Resolve a campaign a caller named by slug OR uuid, but only when `account_id` owns it —
/// otherwise 404.
///
/// SECURITY (kanban t_734f1f94): every console authoring route takes the campaign in its path, and
/// the sibling resolvers (`get_campaign_by_slug`, `get_campaign_by_id`) take no caller — so each of
/// them answered about ANOTHER account's campaign. Measured live on the pre-fix binary
/// (86725ea0…, two real tenants): a `company_admin` PUT a foreign slug -> 200 and the row's
/// `surface_config` moved, GET read the foreign row back, and the same slug could even be CLONED
/// into the caller's account. This is the resolver every authoring arm must use for a tenant
/// caller; a miss is a 404, never a 403, because an ownership failure must not leak existence.
/// The operator audience (`admin`/`super_admin`) is resolved on the handler side, in
/// `handlers::campaigns::campaign_for_caller`.
pub async fn resolve_campaign_for_account(
    pool: &PgPool,
    ident: &str,
    account_id: &Uuid,
) -> Result<Campaign, AppError> {
    let campaign = sqlx::query_as::<_, Campaign>(
        r#"SELECT id, name, slug, path, type as "type", status,
                  config, tag_namespace,
                  outcome_tags,
                  delivery_method, delivery_config,
                  created_at,
                  account_id,
                  workspace_id,
                  loyalty_program_id,
                  loyalty_points_per_play,
                  auto_enroll_loyalty,
                  iqs_funnel_id,
                  starts_at, ends_at
           FROM campaigns WHERE (slug = $1 OR id::text = $1) AND account_id = $2"#,
    )
    .bind(ident)
    .bind(account_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;

    Ok(campaign)
}

/// List campaigns scoped to an account.
pub async fn list_campaigns(pool: &PgPool, account_id: &Uuid) -> Result<Vec<Campaign>, AppError> {
    let campaigns = sqlx::query_as::<_, Campaign>(
        r#"SELECT id, name, slug, path, type as "type", status,
                  config, tag_namespace,
                  outcome_tags,
                  delivery_method, delivery_config,
                  created_at,
                  account_id,
                  workspace_id,
                  loyalty_program_id,
                  loyalty_points_per_play,
                  auto_enroll_loyalty,
                  iqs_funnel_id,
                  starts_at, ends_at
           FROM campaigns WHERE account_id = $1
           ORDER BY created_at DESC"#,
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;

    Ok(campaigns)
}

/// Campaigns belonging to ONE workspace — the console's list. The switcher changes which workspace
/// the session is on, and this is the read that makes the change real: a second workspace must never
/// see the first one's rows (David, 2026-12-11).
pub async fn list_campaigns_for_workspace(
    pool: &PgPool,
    account_id: &Uuid,
    workspace_id: &Uuid,
) -> Result<Vec<Campaign>, AppError> {
    let campaigns = sqlx::query_as::<_, Campaign>(
        r#"SELECT id, name, slug, path, type as "type", status,
                  config, tag_namespace,
                  outcome_tags,
                  delivery_method, delivery_config,
                  created_at,
                  account_id,
                  workspace_id,
                  loyalty_program_id,
                  loyalty_points_per_play,
                  auto_enroll_loyalty,
                  iqs_funnel_id,
                  starts_at, ends_at
           FROM campaigns WHERE account_id = $1 AND workspace_id = $2
           ORDER BY created_at DESC"#,
    )
    .bind(account_id)
    .bind(workspace_id)
    .fetch_all(pool)
    .await?;
    Ok(campaigns)
}

/// Look up an account by its subdomain slug.
pub async fn get_account_by_slug(pool: &PgPool, slug: &str) -> Result<Uuid, AppError> {
    let account_id: Option<Uuid> = sqlx::query_scalar("SELECT id FROM accounts WHERE slug = $1")
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .flatten();

    account_id.ok_or_else(|| AppError::NotFound("Tenant not found".to_string()))
}

/// Create a new campaign.
pub async fn create_campaign(
    pool: &PgPool,
    input: &CreateCampaignInput,
) -> Result<Campaign, AppError> {
    // Validate mechanic type
    if !validate_mechanic_type(&input.r#type) {
        return Err(AppError::BadRequest(format!(
            "Invalid mechanic type: {}. Must be one of: {:?}",
            input.r#type, VALID_MECHANIC_TYPES
        )));
    }

    // Generate slug from name
    let slug = generate_slug(&input.name);
    // The public path defaults to that generated slug (every pre-path caller and every clone); a
    // caller that named one has already had it normalised and checked free by the request door via
    // src/campaign_path.rs. Stored lower-case, so the unique index sees one spelling.
    let path = input.path.clone().unwrap_or_else(|| slug.clone());

    let id = Uuid::new_v4();
    let delivery_method = input
        .delivery_method
        .clone()
        .unwrap_or_else(|| "webhook".to_string());
    let config = input
        .config
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let outcome_tags = input
        .outcome_tags
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let delivery_config = input
        .delivery_config
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));

    let loyalty_program_id = input.loyalty_program_id;
    let loyalty_points_per_play = input.loyalty_points_per_play.unwrap_or(0);
    let auto_enroll_loyalty = input.auto_enroll_loyalty.unwrap_or(false);
    let surface_config = match &input.theme {
        Some(t) => serde_json::json!({ "theme": t }),
        None => serde_json::json!({}),
    };
    // A PRIZE-PAYING CAMPAIGN IS BORN A DRAFT WHEN IT HAS NOTHING TO PAY (cron 2026-11-16).
    // This INSERT hard-coded 'active', so a brand-new spin-wheel or scratch-card campaign was live
    // the moment it existed — while its pool was still empty, so every player was refused with
    // "This campaign isn't ready to play yet — please check back soon" and NOTHING on the owner's
    // screen said so. Measured live tonight: `POST /api/v1/campaigns {type: spin_wheel}` → 200,
    // status `active`, then `POST /campaigns/<slug>/spin` → 409 "isn't ready to play". The owner
    // adds prizes, then publishes (the publish control lands here); the campaign is not advertised
    // as live in the meantime. Mechanics that pay from somewhere else are untouched.
    let status = if prize_draw::pays_from_prize_pool(&input.r#type)
        && prize_draw::pool_prize_count(&config) == 0
    {
        "draft"
    } else {
        "active"
    };

    sqlx::query(
        r#"INSERT INTO campaigns (id, account_id, workspace_id, name, slug, path, type, status, config, tag_namespace, outcome_tags, delivery_method, delivery_config, loyalty_program_id, loyalty_points_per_play, auto_enroll_loyalty, surface_config, iqs_funnel_id, created_by)
           VALUES ($1, $2, $18, $3, $4, $17, $5, $16, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $19)"#
    )
    .bind(id)
    .bind(input.account_id)
    .bind(&input.name)
    .bind(&slug)
    .bind(&input.r#type)
    .bind(&config)
    .bind(&input.tag_namespace)
    .bind(&outcome_tags)
    .bind(&delivery_method)
    .bind(&delivery_config)
    .bind(loyalty_program_id)
    .bind(loyalty_points_per_play)
    .bind(auto_enroll_loyalty)
    .bind(&surface_config)
    .bind(input.iqs_funnel_id.as_deref())
    .bind(status)
    .bind(&path)
    .bind(input.workspace_id)
    // A team member's own campaign carries who made it (the `max_campaigns` seat limit counts these).
    .bind(crate::team_ctx::member_created_by())
    .execute(pool)
    .await
    .map_err(|e| map_campaign_write_violation(e, Some(&path)))?;

    // Fetch back the created campaign
    get_campaign_by_slug(pool, &slug).await
}

/// Get a campaign by its id.
pub async fn get_campaign_by_id(pool: &PgPool, id: &Uuid) -> Result<Campaign, AppError> {
    let campaign = sqlx::query_as::<_, Campaign>(
        r#"SELECT id, name, slug, path, type as "type", status,
                  config, tag_namespace,
                  outcome_tags,
                  delivery_method, delivery_config,
                  created_at,
                  account_id,
                  workspace_id,
                  loyalty_program_id,
                  loyalty_points_per_play,
                  auto_enroll_loyalty,
                  iqs_funnel_id,
                  starts_at, ends_at
           FROM campaigns WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Campaign not found".to_string()))?;

    Ok(campaign)
}

/// The IQS gate a campaign write asked for (kanban t_6c8d8e40).
///
/// Tri-state on purpose: "the field was absent" and "the field was explicitly null" are different
/// instructions, and collapsing them is exactly the bug — `{"iqs_funnel_id": null}` was read as
/// "keep", so a campaign's survey could never be detached.
#[derive(Debug, Clone, Copy)]
pub enum IqsGate {
    /// The request did not mention the gate — leave `campaigns.iqs_funnel_id` untouched.
    Keep,
    /// Explicit JSON null / blank string — detach the survey.
    Clear,
    /// Attach this funnel (already validated by the handler: it exists, it belongs to the campaign's
    /// account, and no other campaign holds it).
    Set(Uuid),
}

/// The field-level refusal a caller-supplied `loyalty_program_id` earns when the caller cannot use
/// it (kanban t_28431966). ONE message for "no such program" and "another account's program", so the
/// response cannot be used as an existence oracle (skill fk-write-refusal-field-level-4xx).
pub const LOYALTY_PROGRAM_REFUSAL: &str =
    "loyalty_program_id must name a loyalty program of this account.";

/// The exact constraint `campaigns.loyalty_program_id` can trip (kanban t_28431966).
///
/// Measured live 2026-10-02 (binary 5d0f5a81166787ed): binding an id that references no
/// `loyalty_programs` row raised `23503` on `campaigns_loyalty_program_id_fkey` and surfaced as
/// `500 {"error":"Internal server error"}`. The handler's pre-check refuses that id first; this is
/// the check→write race backstop. Kept PURE so it is unit-tested both ways — a blanket `23503`
/// translation would turn every FK failure (including this table's tenant integrity defects) into a
/// 4xx and hide real bugs.
pub(crate) fn is_loyalty_program_fk_violation(
    code: Option<&str>,
    constraint: Option<&str>,
) -> bool {
    code == Some("23503") && constraint == Some("campaigns_loyalty_program_id_fkey")
}

/// One mapping for a campaign write's error arm: the IQS gate's unique index becomes the handler's
/// own 409, and the loyalty-program pointer becomes the handler's own 4xx. Everything else keeps
/// the generic database arm.
///
/// `campaigns_iqs_funnel_id_uidx` (migrations/20261002_iqs_one_campaign_per_funnel.sql) can only
/// fire when two writers race past the pre-check; without this mapping the loser would see a 500 for
/// a request the API already knows how to explain.
fn map_campaign_write_violation(e: sqlx::Error, path: Option<&str>) -> AppError {
    if crate::campaign_path::is_unique_violation(&e) {
        // The index decided between two concurrent writers. The handler's pre-check names the
        // winning campaign in the ordinary case; here the winner is not visible to this statement,
        // so the sentence names the PATH and still answers 409 — never a 500, never an overwrite.
        let segment = path.unwrap_or("this");
        return AppError::Conflict(crate::campaign_path::refusal_taken(segment));
    }
    if let sqlx::Error::Database(db) = &e {
        if db.constraint() == Some("campaigns_iqs_funnel_id_uidx") {
            return AppError::Conflict(
                "That survey is already attached to another campaign. A survey runs in one campaign \
                 at a time — detach it from the other campaign first."
                    .to_string(),
            );
        }
        if is_loyalty_program_fk_violation(db.code().as_deref(), db.constraint()) {
            return AppError::NotFound(LOYALTY_PROGRAM_REFUSAL.to_string());
        }
    }
    AppError::from(e)
}

/// Update a campaign's name, config, and other fields.
pub async fn update_campaign(
    pool: &PgPool,
    id: &Uuid,
    name: Option<&str>,
    config: Option<&JsonValue>,
    outcome_tags: Option<&JsonValue>,
    delivery_method: Option<&str>,
    delivery_config: Option<&JsonValue>,
    loyalty_program_id: Option<Option<Uuid>>,
    loyalty_points_per_play: Option<i32>,
    auto_enroll_loyalty: Option<bool>,
    iqs_funnel_id: IqsGate,
    // The public path, already normalised and checked free by the handler (src/campaign_path.rs).
    // `None` leaves the column untouched, which is what every caller that does not edit the path
    // wants — a rename of the NAME must never silently move a live link.
    path: Option<&str>,
    // `active` / `paused`, already validated by the handler (cron 2026-11-16). `None` leaves the
    // column untouched — which is what every other caller of this function wants.
    status: Option<&str>,
) -> Result<Campaign, AppError> {
    let existing = get_campaign_by_id(pool, id).await?;

    let new_name = name.unwrap_or(&existing.name);
    let new_config = config.unwrap_or(&existing.config);
    let new_outcome_tags = outcome_tags.unwrap_or(&existing.outcome_tags);
    let new_delivery_method = delivery_method.unwrap_or(&existing.delivery_method);
    let new_delivery_config = delivery_config.unwrap_or(&existing.delivery_config);
    let new_loyalty_program_id = loyalty_program_id.unwrap_or(existing.loyalty_program_id);
    let new_loyalty_points_per_play =
        loyalty_points_per_play.unwrap_or(existing.loyalty_points_per_play);
    let new_auto_enroll_loyalty = auto_enroll_loyalty.unwrap_or(existing.auto_enroll_loyalty);
    // A path edit is an explicit instruction; absent keeps the live link exactly where it is.
    let new_path = path.unwrap_or(&existing.path);
    // Keep / Clear / Set — the three instructions the request boundary now distinguishes
    // (kanban t_6c8d8e40). `unwrap_or(existing)` used to collapse "null" into "absent" here.
    let new_iqs_funnel_id: Option<String> = match iqs_funnel_id {
        IqsGate::Keep => existing.iqs_funnel_id.clone(),
        IqsGate::Clear => None,
        IqsGate::Set(fid) => Some(fid.to_string()),
    };

    sqlx::query(
        r#"UPDATE campaigns
           SET name = $1, config = $2, outcome_tags = $3,
               delivery_method = $4, delivery_config = $5,
               loyalty_program_id = $6,
               loyalty_points_per_play = $7,
               auto_enroll_loyalty = $8,
               iqs_funnel_id = $10,
               path = $12,
               status = COALESCE($11, status)
           WHERE id = $9"#,
    )
    .bind(new_name)
    .bind(new_config)
    .bind(new_outcome_tags)
    .bind(new_delivery_method)
    .bind(new_delivery_config)
    .bind(new_loyalty_program_id)
    .bind(new_loyalty_points_per_play)
    .bind(new_auto_enroll_loyalty)
    .bind(id)
    .bind(new_iqs_funnel_id)
    .bind(status)
    .bind(new_path)
    .execute(pool)
    .await
    .map_err(|e| map_campaign_write_violation(e, Some(new_path)))?;

    get_campaign_by_id(pool, id).await
}

/// Delete a campaign by id.
pub async fn delete_campaign(pool: &PgPool, id: &Uuid) -> Result<bool, AppError> {
    let result = sqlx::query("DELETE FROM campaigns WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;

    Ok(result.rows_affected() > 0)
}

/// Merge a theme object into a campaign's `surface_config.theme` (deep merge),
/// preserving other surface_config keys and any existing theme keys not
/// present in the incoming object.
pub async fn merge_campaign_theme(
    pool: &PgPool,
    id: &Uuid,
    theme: &JsonValue,
) -> Result<(), AppError> {
    let existing: Option<JsonValue> =
        sqlx::query_scalar("SELECT surface_config FROM campaigns WHERE id = $1")
            .bind(id)
            .fetch_optional(pool)
            .await?
            .flatten();

    let mut surface = existing.unwrap_or_else(|| serde_json::json!({}));
    let mut theme_obj = surface
        .get("theme")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    crate::theme::deep_merge(&mut theme_obj, theme);

    if let Some(obj) = surface.as_object_mut() {
        obj.insert("theme".to_string(), theme_obj);
    }

    sqlx::query("UPDATE campaigns SET surface_config = $1 WHERE id = $2")
        .bind(&surface)
        .bind(id)
        .execute(pool)
        .await?;

    Ok(())
}

/// Generate a clone slug by appending a short id to a slugified name.
pub fn generate_clone_slug(name: &str) -> String {
    let base: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '-' => c,
            ' ' | '_' => '-',
            _ => '-',
        })
        .collect();
    let base: String = base
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if base.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        format!("{}-clone-{}", base, &Uuid::new_v4().to_string()[..6])
    }
}

/// Generate a URL-safe slug from a name.
fn generate_slug(name: &str) -> String {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '-' => c,
            ' ' | '_' => '-',
            _ => '-',
        })
        .collect();

    // Trim leading/trailing hyphens and collapse multiple hyphens
    let slug: String = slug
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    if slug.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        format!("{}-{}", slug, &Uuid::new_v4().to_string()[..8])
    }
}

#[cfg(test)]
mod tests {
    use super::{is_loyalty_program_fk_violation, LOYALTY_PROGRAM_REFUSAL};

    /// The 23503 backstop cannot be probed live (it only fires inside the pre-check→write window),
    /// so the DECISION is pinned here both ways (kanban t_28431966).
    #[test]
    fn only_the_loyalty_program_pointer_earns_the_4xx() {
        assert!(is_loyalty_program_fk_violation(
            Some("23503"),
            Some("campaigns_loyalty_program_id_fkey")
        ));
        // This table's other foreign keys keep the generic 500.
        assert!(!is_loyalty_program_fk_violation(
            Some("23503"),
            Some("campaigns_account_id_fkey")
        ));
        // A different SQLSTATE (e.g. a unique violation) is not this rule.
        assert!(!is_loyalty_program_fk_violation(
            Some("23505"),
            Some("campaigns_loyalty_program_id_fkey")
        ));
        // An unnamed constraint or no code at all must not be guessed at.
        assert!(!is_loyalty_program_fk_violation(Some("23503"), None));
        assert!(!is_loyalty_program_fk_violation(
            None,
            Some("campaigns_loyalty_program_id_fkey")
        ));
    }

    /// The refusal message names the offending FIELD (the card's acceptance item 3).
    #[test]
    fn the_refusal_names_the_field() {
        assert!(LOYALTY_PROGRAM_REFUSAL.contains("loyalty_program_id"));
    }
}
