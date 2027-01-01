//! IncentiveSwift's MCP door: read + write tools over a customer's own data.
//!
//! Credential: `api_keys` (`prefix`, `is_active`, `expires_at`). The trap this door resolves is
//! that the key table's `tenant_id` column is an `accounts.id` (FK `tenant_id -> accounts(id)`)
//! while the data tables split between an `account_id` column (campaigns, credit_transactions,
//! inbound_messages, tags, loyalty_programs) and a `tenant_id` column (offers, support_tickets) —
//! BOTH hold the account id in this app. The resolver maps the key row to `accounts.id` via its
//! `tenant_id` (FK-backed) and every tool filters on that single id.
//!
//! Read tools plus create/update/archive write tools, all scoped to the key's own account (a
//! foreign id answers `not_found`; nothing is ever hard-deleted without an explicit flag). No
//! cross-workspace or platform-admin tool is exposed — those actions stay on the admin surface.
//!
//! A key maps to exactly ONE account, so every read and write is a fully parameterized `= $1` on
//! that id — no SQL string is ever assembled from caller input or a scope clause (the fleet gate
//! forbids it).

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::http::HeaderMap;
use axum::response::Response;
use chrono::{DateTime, Utc};
use mcp_door::credential::constant_time_eq;
use mcp_door::{
    AuthError, Caller, CredentialResolver, Ctx, Door, Registry, Role, ToolError, ToolSpec,
};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::state::AppState;

/// The door's protocol identity.
pub const DOOR_NAME: &str = "incentiveswift";
/// The audit file. Lives inside the container (WORKDIR `/app`, owned by the `incentiveswift`
/// user) and is created `0600` on the first audited call.
pub const AUDIT_PATH: &str = "/app/mcp-audit.log";
/// `tools/list` page size: the WHOLE inventory in one answer. The transport default is 50, which
/// splits this door's inventory (well over a hundred tools) across several pages — invisible to
/// any client that does not follow `nextCursor`, and a one-page reading then sees only the first
/// 50 and files a false "declared but never served" (the same trap t_8d54e37e fixed on
/// MissedCall). A page big enough for the inventory removes the trap; `one_page_lists_every_tool`
/// fails the build the moment the inventory outgrows it.
pub const TOOLS_PAGE_SIZE: usize = 200;

const KEY_MARKER: &str = "is_key_";
const KEY_PREFIX_LEN: usize = 8;
/// Untrusted customer text (inbound message bodies, ticket descriptions) is excerpt-capped.
const EXCERPT_CAP: usize = 200;

// ─────────────────────────────────────────────────────────────────────────────
// Resolver
// ─────────────────────────────────────────────────────────────────────────────

struct ApiKeyResolver {
    pool: PgPool,
}

/// The first `KEY_PREFIX_LEN` chars of the random part of an `is_key_<…>` token.
fn issued_prefix(token: &str) -> Option<&str> {
    token
        .strip_prefix(KEY_MARKER)
        .and_then(|s| s.get(..KEY_PREFIX_LEN))
}

/// Compare a bearer against a stored key hash: the fleet sha256 (lowercase hex) in constant time,
/// with a legacy bcrypt fallback (the two historic formats this app's own resolver reads).
fn secret_matches(token: &str, stored: &str) -> bool {
    if stored.len() == 64 && stored.bytes().all(|b| b.is_ascii_hexdigit()) {
        let digest = mcp_door::hash_token(token);
        constant_time_eq(digest.as_bytes(), stored.as_bytes())
    } else {
        bcrypt::verify(token, stored).unwrap_or(false)
    }
}

#[async_trait]
impl CredentialResolver for ApiKeyResolver {
    async fn resolve(&self, bearer: &str) -> Result<Caller, AuthError> {
        let Some(prefix) = issued_prefix(bearer) else {
            return Err(AuthError::Invalid);
        };

        let rows: Vec<(String, Uuid, bool, Option<DateTime<Utc>>, String)> = sqlx::query_as(
            "SELECT k.key_hash, k.tenant_id, k.is_active, k.expires_at, COALESCE(a.role, '') \
               FROM api_keys k \
               LEFT JOIN accounts a ON a.id = k.tenant_id \
              WHERE k.prefix = $1",
        )
        .bind(prefix)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AuthError::Unavailable(e.to_string()))?;

        if rows.is_empty() {
            return Err(AuthError::Invalid);
        }

        let now = Utc::now();
        let mut has_live = false;
        let mut has_dead = false;
        for (key_hash, account_id, is_active, expires_at, account_role) in rows {
            let expired = expires_at.is_some_and(|e| e <= now);
            if !is_active || expired {
                has_dead = true;
                continue;
            }
            has_live = true;
            if secret_matches(bearer, &key_hash) {
                if !self.account_live(account_id).await? {
                    return Err(AuthError::Revoked);
                }
                // The account's own role (`accounts.role`, the column login mints into the token
                // and the guard re-reads) decides whether the caller holds the account-
                // administrator role, so the admin-only consent tools share the gate the console
                // already uses (`consent_admin_role` in `src/handlers/consent_handler.rs`:
                // account roles `admin`, `super_admin`, `company_admin` are administrators).
                // `api_keys.tenant_id` is a FK to `accounts(id)`; `api_keys.user_id` is NOT a
                // users.id in this app (measured: 0 of the live keys join users, every one joins
                // accounts). Every existing tool still filters on the single account id below;
                // only the consent admin tools require `Role::Admin`.
                let role = if matches!(
                    account_role.as_str(),
                    "admin" | "super_admin" | "company_admin"
                ) {
                    Role::Admin
                } else {
                    Role::Workspace
                };
                let caller = Caller::new(format!("api_key:{prefix}"), role).with_tenant(account_id);
                return Ok(caller);
            }
        }

        // A live key with the wrong secret is a bad credential, not a revoked one. Revoked is only
        // the honest label when every row carrying this prefix is dead (inactive/expired).
        if has_live {
            Err(AuthError::Invalid)
        } else if has_dead {
            Err(AuthError::Revoked)
        } else {
            Err(AuthError::Invalid)
        }
    }
}

impl ApiKeyResolver {
    async fn account_live(&self, account_id: Uuid) -> Result<bool, AuthError> {
        let live: Option<bool> =
            sqlx::query_scalar("SELECT (closed_at IS NULL) FROM accounts WHERE id = $1")
                .bind(account_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| AuthError::Unavailable(e.to_string()))?;
        Ok(live == Some(true))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tools
// ─────────────────────────────────────────────────────────────────────────────

/// Build a write tool with its JSON schema in one call. Every custom-domain arm below uses it, so
/// the four doors pass the same argument shape to the same server functions.
fn spec_with_schema(name: &str, description: &str, schema: Value) -> ToolSpec {
    ToolSpec::write(name, description).schema(schema)
}

/// Map the shared domain module's [`crate::error::AppError`] onto the door's error vocabulary, so a
/// refusal reads the same over MCP as it does in the console (a bad host is INVALID, a missing row is
/// NOT FOUND, a database failure is UNAVAILABLE) instead of every arm inventing its own sentence.
fn tool_err(e: crate::error::AppError) -> ToolError {
    use crate::error::AppError as A;
    match e {
        A::NotFound(m) => ToolError::Invalid(m),
        A::BadRequest(m) | A::Validation(m) | A::UnprocessableEntity(m) | A::Conflict(m) => {
            ToolError::Invalid(m)
        }
        other => ToolError::Unavailable(other.to_string()),
    }
}

/// The single account id a key resolves to. A key maps to exactly one account, so every read is a
/// fully parameterized `= $1` on this id (never a scope clause assembled into a SQL string).
fn account_id(ctx: &Ctx) -> Result<Uuid, ToolError> {
    ctx.scope
        .ids()
        .first()
        .copied()
        .ok_or_else(|| ToolError::Invalid("no workspace bound to this credential".into()))
}

/// `(slug, tenant_id)` for a campaign the caller's account actually owns.
///
/// One statement, scoped by `account_id = $2`, so a foreign id answers `not_found` and never a
/// partial write. The tenant id is what the redirects INSERT binds: the row's own tenant keeps the
/// forced-RLS policy honest even when the write runs under a service scope.
async fn campaign_scope(
    pool: &PgPool,
    account: &Uuid,
    id: &Uuid,
) -> Result<(String, Uuid), ToolError> {
    let row =
        sqlx::query("SELECT slug, tenant_id FROM campaigns WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(account)
            .fetch_optional(pool)
            .await
            .map_err(|e| ToolError::Unavailable(e.to_string()))?
            .ok_or(ToolError::NotFound)?;
    Ok((row.get("slug"), row.get("tenant_id")))
}

/// A campaign's public short path (`/<letter>/<path>`), read from the ONE map
/// (`crate::campaign_paths`) so a tool's answer cannot disagree with the console or the player.
async fn campaign_public_path(pool: &PgPool, id: &Uuid) -> Result<String, ToolError> {
    let row = sqlx::query("SELECT type, path FROM campaigns WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| ToolError::Unavailable(e.to_string()))?
        .ok_or(ToolError::NotFound)?;
    Ok(crate::campaign_paths::public_path(
        row.get::<String, _>("type").as_str(),
        row.get::<String, _>("path").as_str(),
    ))
}

/// The slug for a campaign or funnel created through the door: a slugified name plus a short
/// random suffix, so two same-named rows never collide on their unique slug column.
fn slugify(name: &str) -> String {
    let base: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let base = base.trim_matches('-').to_string();
    let suffix = &Uuid::new_v4().to_string()[..6];
    if base.is_empty() {
        format!("campaign-{suffix}")
    } else {
        format!("{base}-{suffix}")
    }
}

/// `args[key]` when it is a string, otherwise `None`.
fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

/// `args[key]` when it names a UUID, `None` when absent/null/empty. A present-but-unparseable
/// value is refused rather than silently ignored, so a typo cannot award to the wrong thing.
fn opt_uuid_arg(args: &Value, key: &str) -> Result<Option<Uuid>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Uuid::parse_str(s.trim())
            .map(Some)
            .map_err(|_| ToolError::Invalid(format!("`{key}` is not a uuid"))),
        Some(_) => Err(ToolError::Invalid(format!("`{key}` must be a uuid string"))),
    }
}

/// `args[key]` as a bool, defaulting to `false`.
fn opt_bool(args: &Value, key: &str) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// `args[key]` as a string array (`text[]`), or `None` when absent/non-array.
fn str_array(args: &Value, key: &str) -> Option<Vec<String>> {
    args.get(key).and_then(|v| v.as_array()).map(|arr| {
        arr.iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect()
    })
}

/// `args[key]` as an RFC3339 timestamp, or `None` when absent.
fn opt_ts(args: &Value, key: &str) -> Result<Option<DateTime<Utc>>, ToolError> {
    match opt_str(args, key) {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|d| Some(d.with_timezone(&Utc)))
            .map_err(|e| ToolError::Invalid(format!("{key} must be an RFC3339 timestamp: {e}"))),
    }
}

/// A scoped ownership probe used on the CREATE path for a sub-entity: the SQL must return the
/// parent's id only when `$1` (the parent id) names a row the caller's `$2` account owns. A hit
/// means "owned"; a miss means the parent is foreign or absent — both answer `not_found`.
async fn scoped_owned(
    pool: &PgPool,
    probe: &str,
    id: Uuid,
    account: Uuid,
) -> Result<bool, ToolError> {
    let hit: Option<Uuid> = sqlx::query_scalar(probe)
        .bind(id)
        .bind(account)
        .fetch_optional(pool)
        .await
        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
    Ok(hit.is_some())
}

/// One of the caller's campaigns, resolved by id OR slug, with the stored mechanic config.
///
/// Every action->reward tool resolves its campaign through this, so a foreign or missing ident
/// answers `not_found` in exactly one place (the 404-not-403 rule).
struct CampaignRef {
    id: Uuid,
    name: String,
    slug: String,
    config: Value,
}

async fn campaign_ref(pool: &PgPool, account: Uuid, ident: &str) -> Result<CampaignRef, ToolError> {
    let ident = ident.trim();
    let row: Option<(Uuid, String, String, Value)> = sqlx::query_as(
        "SELECT id, name, slug, COALESCE(config, '{}'::jsonb)
           FROM campaigns
          WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
    )
    .bind(account)
    .bind(ident)
    .fetch_optional(pool)
    .await
    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
    let (id, name, slug, config) = row.ok_or(ToolError::NotFound)?;
    Ok(CampaignRef {
        id,
        name,
        slug,
        config,
    })
}

fn excerpt(text: Option<&str>) -> Option<String> {
    text.and_then(|t| {
        let t = t.trim();
        if t.is_empty() {
            None
        } else {
            let mut chars = t.chars();
            let head: String = chars.by_ref().take(EXCERPT_CAP).collect();
            if chars.next().is_some() {
                Some(format!("{head}…"))
            } else {
                Some(head)
            }
        }
    })
}

fn registry(state: AppState, rt: crate::delivery::coreswift_external::SyncRuntime) -> Registry {
    let mut reg = Registry::new();
    // Every read/write below is scoped to the key's account through `pool`; the award tool also
    // takes a clone of `state` (kanban t_c526161a) so it can call the SAME shared server function
    // the console's REST door calls.
    let pool = state.db.clone();
    // The `move` tool closures each take `rt` by value; clone it up front so the two capture doors
    // (create_lead, create_contact) each get their own, and the first capture does not starve the
    // second.
    let rt_contact = rt.clone();

    // 1 ── list_campaigns ─────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_campaigns",
                "List incentive campaigns in this workspace, newest first. Returns name, status and dates.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    // ONE implementation: the console's own list function, not a second SQL copy
                    // (gate 3 — "no second implementation"). It has no limit of its own, so the
                    // tool's cap is applied here.
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let campaigns = crate::db::campaigns::list_campaigns_for_workspace(&pool, &account, &workspace)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = campaigns
                        .into_iter()
                        .take(limit as usize)
                        .map(|c| {
                            json!({
                                "id": c.id,
                                "name": c.name,
                                "slug": c.slug,
                                "type": c.r#type,
                                "path": c.path,
                                "public_path": crate::campaign_paths::public_path(&c.r#type, &c.path),
                                "status": c.status,
                                "created_at": c.created_at,
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 1b ── get_campaign_paths ───────────────────────────────────────────────
    {
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_campaign_paths",
                "The public short-address map: which one-letter folder serves each mechanic and what its path looks like. Every campaign link the console, API and MCP hand out is built from this table.",
            ),
            move |_ctx, _args| {
                Box::pin(async move {
                    Ok(json!({
                        "path_map": crate::campaign_paths::listing(),
                        "note": "A campaign's public address is https://<workspace-address>/<letter>/<campaign-path>. A mechanic with no folder keeps /play/<campaign-path>.",
                    }))
                })
            },
        );
    }

    // 2 ── get_campaign ───────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_campaign",
                "Fetch one campaign by id with its referral totals (total and converted).",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let id = ctx.uuid_arg(&args, "id")?;
                    let row = sqlx::query(
                        "SELECT id, name, slug, type, path, status, account_id, created_at \
                         FROM campaigns WHERE id = $1",
                    )
                    .bind(id)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;

                    let owner = row.get::<Uuid, _>("account_id");
                    // The 404-not-403 rule: a foreign campaign answers not_found.
                    ctx.require_scope(owner)?;

                    let (total, converted): (i64, i64) = sqlx::query_as(
                        "SELECT count(*), count(*) FILTER (WHERE converted) \
                         FROM campaign_referrals WHERE campaign_id = $1",
                    )
                    .bind(id)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;

                    Ok(json!({
                        "id": row.get::<Uuid, _>("id"),
                        "name": row.get::<String, _>("name"),
                        "slug": row.get::<String, _>("slug"),
                        "type": row.get::<String, _>("type"),
                        "path": row.get::<String, _>("path"),
                        "public_path": crate::campaign_paths::public_path(
                            row.get::<String, _>("type").as_str(),
                            row.get::<String, _>("path").as_str(),
                        ),
                        "status": row.get::<String, _>("status"),
                        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
                        "referrals_total": total,
                        "referrals_converted": converted,
                    }))
                })
            },
        );
    }

    // 3 ── list_participants ──────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_participants",
                "List campaign participants (referrals) with their contact details for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT r.id, r.campaign_id, r.referral_code, r.converted, r.points_earned, \
                                r.created_at, con.first_name, con.last_name, con.email, con.phone \
                         FROM campaign_referrals r \
                         JOIN campaigns c ON c.id = r.campaign_id \
                         LEFT JOIN contacts con ON con.id = r.referrer_contact_id \
                         WHERE c.account_id = $1 ORDER BY r.created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                                "referral_code": r.get::<Option<String>, _>("referral_code"),
                                "converted": r.get::<bool, _>("converted"),
                                "points_earned": r.get::<i32, _>("points_earned"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                                "contact": {
                                    "first_name": r.get::<Option<String>, _>("first_name"),
                                    "last_name": r.get::<Option<String>, _>("last_name"),
                                    "email": r.get::<Option<String>, _>("email"),
                                    "phone": r.get::<Option<String>, _>("phone"),
                                },
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 4 ── campaign_referrals ────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_campaign_referrals",
                "The per-campaign referral leaderboard: every referrer with their three numbers \
                 (links opened, friends who joined, confirmed referrals) and rank, biggest \
                 confirmed-referrer first. Same numbers the REST stats endpoint returns.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owner: Uuid =
                        sqlx::query_scalar("SELECT account_id FROM campaigns WHERE id = $1")
                            .bind(id)
                            .fetch_optional(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                            .ok_or(ToolError::NotFound)?;
                    // The 404-not-403 rule: a foreign campaign answers not_found.
                    ctx.require_scope(owner)?;

                    // The ONE server function the REST handler calls too — no second implementation.
                    let list = crate::db::viral::campaign_referral_list(&pool, &id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;

                    Ok(json!({ "campaign_id": id, "referrals": list }))
                })
            },
        );
    }

    // 4b ── referral_credit_counts ─────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_referral_credit_counts",
                "Pending vs vested referral-credit counts for one campaign (waiting / credited / \
                 reversed / total rows). The ONE server function the REST referral-credits list \
                 calls too, so the two surfaces can never disagree.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owner: Uuid =
                        sqlx::query_scalar("SELECT account_id FROM campaigns WHERE id = $1")
                            .bind(id)
                            .fetch_optional(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                            .ok_or(ToolError::NotFound)?;
                    // The 404-not-403 rule: a foreign campaign answers not_found.
                    ctx.require_scope(owner)?;

                    // The ONE server function the REST handler calls too — no second implementation.
                    let (pending, vested, reversed, total) =
                        crate::referral_vesting::credit_counts(&pool, id)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?;

                    Ok(json!({
                        "campaign_id": id,
                        "pending": pending,
                        "vested": vested,
                        "reversed": reversed,
                        "total": total,
                    }))
                })
            },
        );
    }

    // 5 ── list_scans ─────────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_scans",
                "List loyalty scans for this workspace's programs. Zero rows is a real zero.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT s.id, s.business_name, s.scan_type, s.points_awarded, \
                                s.points_balance, s.transaction_amount::text AS transaction_amount, \
                                s.scanned_at \
                         FROM loyalty_scans s JOIN loyalty_programs p ON p.id = s.program_id \
                         WHERE p.account_id = $1 ORDER BY s.scanned_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "business_name": r.get::<Option<String>, _>("business_name"),
                                "scan_type": r.get::<String, _>("scan_type"),
                                "points_awarded": r.get::<i32, _>("points_awarded"),
                                "points_balance": r.get::<i32, _>("points_balance"),
                                "transaction_amount": r.get::<Option<String>, _>("transaction_amount"),
                                "scanned_at": r.get::<DateTime<Utc>, _>("scanned_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 6 ── list_point_ledger ──────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_point_ledger",
                "List point transactions (the credit ledger) for this workspace, with the running balance.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, amount, balance_after, action, reference_type, description, created_at \
                         FROM credit_transactions WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let balance: i64 = sqlx::query_scalar(
                        "SELECT COALESCE(SUM(amount), 0)::bigint FROM credit_transactions \
                         WHERE account_id = $1",
                    )
                    .bind(account)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "amount": r.get::<i32, _>("amount"),
                                "balance_after": r.get::<i32, _>("balance_after"),
                                "action": r.get::<String, _>("action"),
                                "reference_type": r.get::<Option<String>, _>("reference_type"),
                                "description": r.get::<Option<String>, _>("description"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "balance": balance, "items": items }))
                })
            },
        );
    }

    // 7 ── list_payout_state ──────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_payout_state",
                "Report payout/clearinghouse state (holds, funding, supplier milestones) for this workspace.",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    // Holds ARE account-scoped (treasury_holds.campaign_id -> campaigns.account_id);
                    // funding and supplier milestones key a Multi-Directory business id with no
                    // account owner derivable in this app, so they report a real zero, never a row.
                    let account = account_id(&ctx)?;
                    let (holds, holds_points): (i64, i64) = sqlx::query_as(
                        "SELECT count(*)::bigint, COALESCE(SUM(h.points), 0)::bigint \
                         FROM treasury_holds h JOIN campaigns c ON c.id = h.campaign_id \
                         WHERE c.account_id = $1",
                    )
                    .bind(account)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;

                    Ok(json!({
                        "holds": { "count": holds, "total_points": holds_points },
                        "funding": { "count": 0, "total_amount": "0" },
                        "milestones": { "count": 0, "total_points": 0 },
                    }))
                })
            },
        );
    }

    // 8 ── list_offers ────────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_offers",
                "List discount offers for this workspace (discount percent, cap and active flag only).",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    // offers.tenant_id holds the account id in this app.
                    let rows = sqlx::query(
                        "SELECT id, name, discount_percent, cap_dollars, active, created_at \
                         FROM offers WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "name": r.get::<String, _>("name"),
                                "discount_percent": r.get::<i32, _>("discount_percent"),
                                "cap_dollars": r.get::<Option<i32>, _>("cap_dollars"),
                                "active": r.get::<bool, _>("active"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 9 ── list_inbound_messages ──────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_inbound_messages",
                "List inbound messages for this workspace, with untrusted body text excerpted.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, from_number, to_number, direction, campaign_slug, processed, \
                                body, created_at \
                         FROM inbound_messages WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "from_number": r.get::<Option<String>, _>("from_number"),
                                "to_number": r.get::<Option<String>, _>("to_number"),
                                "direction": r.get::<Option<String>, _>("direction"),
                                "campaign_slug": r.get::<Option<String>, _>("campaign_slug"),
                                "processed": r.get::<bool, _>("processed"),
                                "body_excerpt": excerpt(r.get::<Option<String>, _>("body").as_deref()),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 10 ── list_tickets ──────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_tickets",
                "List support tickets for this workspace, with untrusted description text excerpted.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    // support_tickets.tenant_id holds the account id in this app.
                    let rows = sqlx::query(
                        "SELECT id, subject, status, priority, category, description, created_at \
                         FROM support_tickets WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "subject": r.get::<String, _>("subject"),
                                "status": r.get::<String, _>("status"),
                                "priority": r.get::<Option<String>, _>("priority"),
                                "category": r.get::<Option<String>, _>("category"),
                                "description_excerpt": excerpt(r.get::<Option<String>, _>("description").as_deref()),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 11 ── list_loyalty_programs (+tiers) ────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_loyalty_programs",
                "List loyalty programs with their member tiers and earn/streak settings for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let lprogs = sqlx::query(
                        "SELECT id, name, slug, currency_name, currency_icon, is_active, \
                                tiers_enabled, milestones_enabled, streak_enabled, \
                                points_per_checkin, points_per_visit, referral_bonus, \
                                birthday_bonus, points_expire_days, \
                                purchase_credit_rate::text AS purchase_credit_rate, created_at \
                         FROM loyalty_programs WHERE account_id = $1 ORDER BY created_at LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let mut items = Vec::with_capacity(lprogs.len());
                    for pr in &lprogs {
                        let pid = pr.get::<Uuid, _>("id");
                        let tier_rows = sqlx::query(
                            "SELECT name, min_points, color, multiplier::text AS multiplier, \
                                    COALESCE(perks, '{}'::jsonb) AS perks \
                             FROM loyalty_tiers WHERE loyalty_program_id = $1 ORDER BY min_points",
                        )
                        .bind(pid)
                        .fetch_all(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                        let tiers: Vec<Value> = tier_rows
                            .iter()
                            .map(|t| {
                                json!({
                                    "name": t.get::<String, _>("name"),
                                    "min_points": t.get::<i64, _>("min_points"),
                                    "color": t.get::<String, _>("color"),
                                    "multiplier": t.get::<String, _>("multiplier"),
                                    "perks": t.get::<Value, _>("perks"),
                                })
                            })
                            .collect();
                        items.push(json!({
                            "id": pr.get::<Uuid, _>("id"),
                            "name": pr.get::<String, _>("name"),
                            "slug": pr.get::<Option<String>, _>("slug"),
                            "currency_name": pr.get::<String, _>("currency_name"),
                            "currency_icon": pr.get::<String, _>("currency_icon"),
                            "is_active": pr.get::<Option<bool>, _>("is_active"),
                            "tiers_enabled": pr.get::<bool, _>("tiers_enabled"),
                            "milestones_enabled": pr.get::<bool, _>("milestones_enabled"),
                            "streak_enabled": pr.get::<bool, _>("streak_enabled"),
                            "points_per_checkin": pr.get::<Option<i32>, _>("points_per_checkin"),
                            "points_per_visit": pr.get::<i32, _>("points_per_visit"),
                            "referral_bonus": pr.get::<i32, _>("referral_bonus"),
                            "birthday_bonus": pr.get::<i32, _>("birthday_bonus"),
                            "points_expire_days": pr.get::<i32, _>("points_expire_days"),
                            "purchase_credit_rate": pr.get::<Option<String>, _>("purchase_credit_rate"),
                            "created_at": pr.get::<Option<DateTime<Utc>>, _>("created_at"),
                            "tiers": tiers,
                        }));
                    }
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 12 ── list_loyalty_members ───────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_loyalty_members",
                "List loyalty members (balances, streaks, referrals) across this workspace's programs.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT m.id, m.program_id, m.contact_id, m.points_balance, \
                                m.lifetime_points, m.current_streak, m.longest_streak, \
                                m.total_referrals, m.referral_code, m.member_since, \
                                m.last_checkin_at, m.tier_id, \
                                con.first_name, con.last_name, con.email, con.phone \
                         FROM loyalty_members m \
                         JOIN loyalty_programs p ON p.id = m.program_id \
                         LEFT JOIN contacts con ON con.id = m.contact_id \
                         WHERE p.account_id = $1 ORDER BY m.member_since DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "program_id": r.get::<Uuid, _>("program_id"),
                                "contact_id": r.get::<Uuid, _>("contact_id"),
                                "points_balance": r.get::<Option<i32>, _>("points_balance"),
                                "lifetime_points": r.get::<Option<i32>, _>("lifetime_points"),
                                "current_streak": r.get::<i32, _>("current_streak"),
                                "longest_streak": r.get::<i32, _>("longest_streak"),
                                "total_referrals": r.get::<i32, _>("total_referrals"),
                                "referral_code": r.get::<Option<String>, _>("referral_code"),
                                "member_since": r.get::<DateTime<Utc>, _>("member_since"),
                                "last_checkin_at": r.get::<Option<DateTime<Utc>>, _>("last_checkin_at"),
                                "tier_id": r.get::<Option<Uuid>, _>("tier_id"),
                                "first_name": r.get::<Option<String>, _>("first_name"),
                                "last_name": r.get::<Option<String>, _>("last_name"),
                                "email": r.get::<Option<String>, _>("email"),
                                "phone": r.get::<Option<String>, _>("phone"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 13 ── list_raffles (+prize inventory) ────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_raffles",
                "List raffle-type campaigns with their prize inventory and remaining stock for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let raffle_rows = sqlx::query(
                        "SELECT id, name, slug, status, created_at FROM campaigns \
                         WHERE account_id = $1 AND type = 'raffle' \
                         ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let mut items = Vec::with_capacity(raffle_rows.len());
                    for rf in &raffle_rows {
                        let cid = rf.get::<Uuid, _>("id");
                        let prize_rows = sqlx::query(
                            "SELECT prize_id, label, prize_type, total, remaining, claimed, created_at \
                             FROM campaign_prize_inventory WHERE campaign_id = $1 ORDER BY created_at",
                        )
                        .bind(cid)
                        .fetch_all(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                        let prizes: Vec<Value> = prize_rows
                            .iter()
                            .map(|p| {
                                json!({
                                    "prize_id": p.get::<String, _>("prize_id"),
                                    "label": p.get::<String, _>("label"),
                                    "prize_type": p.get::<String, _>("prize_type"),
                                    "total": p.get::<Option<i32>, _>("total"),
                                    "remaining": p.get::<Option<i32>, _>("remaining"),
                                    "claimed": p.get::<i32, _>("claimed"),
                                    "created_at": p.get::<DateTime<Utc>, _>("created_at"),
                                })
                            })
                            .collect();
                        items.push(json!({
                            "id": rf.get::<Uuid, _>("id"),
                            "name": rf.get::<String, _>("name"),
                            "slug": rf.get::<String, _>("slug"),
                            "status": rf.get::<String, _>("status"),
                            "created_at": rf.get::<DateTime<Utc>, _>("created_at"),
                            "prize_inventory": prizes,
                        }));
                    }
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 14 ── list_milestones (+achieved) ────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_milestones",
                "List campaign milestones with how many contacts achieved each, for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT m.id, m.campaign_id, m.name, m.description, m.points_required, \
                                m.action_type, m.is_repeatable, m.max_repeats, m.cooldown_hours, \
                                m.is_active, m.sort_order, m.created_at, \
                                (SELECT count(*) FROM campaign_milestones_achieved a \
                                 WHERE a.milestone_id = m.id) AS achieved_count \
                         FROM campaign_milestones m \
                         JOIN campaigns c ON c.id = m.campaign_id \
                         WHERE c.account_id = $1 ORDER BY m.sort_order, m.created_at LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                                "name": r.get::<String, _>("name"),
                                "description": r.get::<Option<String>, _>("description"),
                                "points_required": r.get::<i32, _>("points_required"),
                                "action_type": r.get::<String, _>("action_type"),
                                "is_repeatable": r.get::<bool, _>("is_repeatable"),
                                "max_repeats": r.get::<Option<i32>, _>("max_repeats"),
                                "cooldown_hours": r.get::<Option<i32>, _>("cooldown_hours"),
                                "is_active": r.get::<bool, _>("is_active"),
                                "sort_order": r.get::<i32, _>("sort_order"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                                "achieved_count": r.get::<i64, _>("achieved_count"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 15 ── list_secret_codes (+redemptions) ───────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_secret_codes",
                "List campaign secret codes with their redemption counts for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT sc.id, sc.campaign_id, sc.code, sc.points, sc.max_uses, \
                                sc.uses_count, sc.is_active, sc.expires_at, sc.created_at, \
                                (SELECT count(*) FROM campaign_secret_code_redemptions r \
                                 WHERE r.secret_code_id = sc.id) AS redemption_count \
                         FROM campaign_secret_codes sc \
                         JOIN campaigns c ON c.id = sc.campaign_id \
                         WHERE c.account_id = $1 ORDER BY sc.created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                                "code": r.get::<String, _>("code"),
                                "points": r.get::<i32, _>("points"),
                                "max_uses": r.get::<Option<i32>, _>("max_uses"),
                                "uses_count": r.get::<i32, _>("uses_count"),
                                "is_active": r.get::<bool, _>("is_active"),
                                "expires_at": r.get::<Option<DateTime<Utc>>, _>("expires_at"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                                "redemption_count": r.get::<i64, _>("redemption_count"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 16 ── get_campaign_stats ─────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_campaign_stats",
                "Fetch aggregate stats (entries, referrals, wins, streaks) for one campaign in this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let id = ctx.uuid_arg(&args, "id")?;
                    let row = sqlx::query("SELECT id, account_id FROM campaigns WHERE id = $1")
                        .bind(id)
                        .fetch_optional(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                        .ok_or(ToolError::NotFound)?;
                    let owner = row.get::<Uuid, _>("account_id");
                    ctx.require_scope(owner)?;

                    let stats = sqlx::query(
                        "SELECT \
                            (SELECT count(*) FROM entries WHERE campaign_id = $1) AS entries, \
                            (SELECT count(*) FROM campaign_referrals WHERE campaign_id = $1) AS referrals_total, \
                            (SELECT count(*) FILTER (WHERE converted) FROM campaign_referrals WHERE campaign_id = $1) AS referrals_converted, \
                            (SELECT count(*) FROM campaign_wins WHERE campaign_id = $1) AS wins, \
                            (SELECT count(*) FROM campaign_streaks WHERE campaign_id = $1) AS streaks, \
                            (SELECT COALESCE(sum(total_entries), 0) FROM campaign_daily_stats WHERE campaign_id = $1) AS daily_total_entries, \
                            (SELECT COALESCE(sum(total_wins), 0) FROM campaign_daily_stats WHERE campaign_id = $1) AS daily_total_wins, \
                            (SELECT COALESCE(sum(total_redemptions), 0) FROM campaign_daily_stats WHERE campaign_id = $1) AS daily_total_redemptions",
                    )
                    .bind(id)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;

                    Ok(json!({
                        "campaign_id": id,
                        "entries": stats.get::<i64, _>("entries"),
                        "referrals_total": stats.get::<i64, _>("referrals_total"),
                        "referrals_converted": stats.get::<i64, _>("referrals_converted"),
                        "wins": stats.get::<i64, _>("wins"),
                        "streaks": stats.get::<i64, _>("streaks"),
                        "daily_total_entries": stats.get::<i64, _>("daily_total_entries"),
                        "daily_total_wins": stats.get::<i64, _>("daily_total_wins"),
                        "daily_total_redemptions": stats.get::<i64, _>("daily_total_redemptions"),
                    }))
                })
            },
        );
    }

    // 17 ── list_domains ───────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_domains",
                "List custom domains (verification and SSL state) configured for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    // ONE implementation: the shared read the Domains screen uses, including the
                    // owner resolution — the old copy bound the session id and could see nothing.
                    let rows = crate::db::domains::list_for_account(&pool, account)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .into_iter()
                        .take(limit as usize)
                        .map(|d| {
                            json!({
                                "id": d.id,
                                "domain": d.domain,
                                "target_type": d.target_type,
                                // verification_token deliberately omitted: a secret is never echoed.
                                "verified_at": d.verified_at,
                                "ssl_provisioned_at": d.ssl_provisioned_at,
                                "is_active": d.is_active,
                                "created_at": d.created_at,
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 17b ── the workspace's own address (kanban t_a3b25c31) ──────────────────
    // The same `crate::subdomains` functions the dashboard and the REST door call, so the three
    // doors can never answer a different sentence for the same label. A key belongs to ONE account,
    // so a write here can only ever move that account's own address.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_subdomain",
                "The workspace's own public address (<subdomain>.incentiveswift.com), a suggested label, whether the current plan allows a custom domain, and the live URLs.",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let info = crate::subdomains::info(&pool, account, workspace)
                        .await
                        .map_err(tool_err)?;
                    Ok(json!({
                        "workspace_id": info.workspace_id,
                        "subdomain": info.subdomain,
                        "suggestion": info.suggestion,
                        "url": info.url,
                        "custom_domain_allowed": info.custom_domains_allowed,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_subdomain",
                "Save or change the workspace's own public address label (3-30 characters, letters, digits and hyphens). Refuses a taken or reserved label in words.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "subdomain": { "type": "string" } },
                "required": ["subdomain"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let raw = ctx.str_arg(&args, "subdomain")?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let label = crate::subdomains::claim_address(&pool, account, workspace, raw)
                        .await
                        .map_err(tool_err)?;
                    Ok(json!({
                        "status": "saved",
                        "subdomain": label,
                        "url": crate::subdomains::url_for(&label),
                    }))
                })
            },
        );
    }

    // 17c ── the workspace's Redirect URL (kanban t_a3b25c31) ─────────────────
    // Where a DEAD campaign link sends a visitor. Since kanban t_eb21abda the bare workspace
    // address is a separate question answered by the Home page picker (17d), so this tool must not
    // claim the root any more. The same validator the dashboard and the REST door use, so all three
    // refuse in the same words.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_redirect",
                "The workspace's Redirect URL: where a dead or expired campaign link sends a visitor. Blank means https://incentiveswift.com/. It does not decide what the bare workspace address shows — that is the Home page (incentiveswift_get_home_page).",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| {
                            ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into())
                        })?;
                    let redirect: Option<String> = sqlx::query_scalar(
                        "SELECT redirect_url FROM workspaces WHERE id = $1 AND tenant_id = $2",
                    )
                    .bind(workspace)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .flatten();
                    Ok(json!({
                        "workspace_id": workspace,
                        "redirect_url": redirect,
                        "fallback_url": crate::workspace_redirect::MARKETING_URL,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_redirect",
                "Save the workspace's Redirect URL — where a DEAD or expired campaign link sends a visitor (not the bare address; use incentiveswift_set_home_page for that). A bare domain becomes https://; an empty value clears it (the marketing site is then used). Refuses javascript:/data:, credentials and this platform's own service hosts in words.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "redirect_url": { "type": "string" } },
                "required": ["redirect_url"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let raw = ctx.str_arg(&args, "redirect_url")?;
                    let value = crate::workspace_redirect::normalise(raw)
                        .map_err(ToolError::Invalid)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| {
                            ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into())
                        })?;
                    sqlx::query(
                        "UPDATE workspaces SET redirect_url = $1, updated_at = now() WHERE id = $2 AND tenant_id = $3",
                    )
                    .bind(&value)
                    .bind(workspace)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "status": "saved",
                        "redirect_url": value,
                        "effective_url": value.clone().unwrap_or_else(|| crate::workspace_redirect::MARKETING_URL.to_string()),
                    }))
                })
            },
        );
    }

    // 17d ── the workspace's Home page (kanban t_eb21abda, David 2026-12-12) ──────
    // What a visitor sees at the BARE workspace address. Separate from the Redirect URL, which
    // answers dead links only: one field, one meaning.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_home_page",
                "The workspace's Home page: which campaign (if any) a visitor lands on at the bare workspace address, the address itself, and the URL the root answers with right now.",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| {
                            ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into())
                        })?;
                    type Row = (
                        Option<Uuid>,
                        Option<String>,
                        Option<String>,
                        Option<String>,
                        Option<String>,
                        Option<String>,
                    );
                    let row: Option<Row> = sqlx::query_as(
                            "SELECT w.home_campaign_id, w.subdomain, c.name, c.path, c.type, c.status \
                               FROM workspaces w LEFT JOIN campaigns c ON c.id = w.home_campaign_id \
                              WHERE w.id = $1 AND w.tenant_id = $2",
                        )
                        .bind(workspace)
                        .bind(account)
                        .fetch_optional(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (campaign_id, label, name, path, mechanic, status) =
                        row.ok_or_else(|| ToolError::Invalid("Workspace not found.".into()))?;
                    // The root answers on the workspace's own address; with none it is the
                    // marketing page, which is what an empty host resolves to.
                    let host = label
                        .as_deref()
                        .map(|l| format!("{l}.{}", crate::subdomains::base_domain()))
                        .unwrap_or_default();
                    let effective = crate::workspace_redirect::root_destination_for(
                        &pool, workspace, &host,
                    )
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "workspace_id": workspace,
                        "address": label.as_deref().map(crate::subdomains::url_for),
                        "home_campaign_id": campaign_id,
                        "home_campaign_name": name,
                        "home_campaign_path": path,
                        "home_campaign_status": status,
                        "home_page_path": match (mechanic.as_deref(), path.as_deref()) {
                            (Some(m), Some(p)) => json!(crate::workspace_redirect::public_path(m, p)),
                            _ => json!(null),
                        },
                        "effective_url": effective,
                        "marketing_url": crate::workspace_redirect::MARKETING_URL,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_home_page",
                "Choose the workspace's Home page — the campaign a visitor lands on at the bare workspace address. Pass the campaign's path or slug (for example \"summer-quiz\"); an empty value returns the bare address to the marketing page. Only a campaign in this workspace can be chosen, and a draft is refused in words.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let raw = ctx.str_arg(&args, "campaign")?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| {
                            ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into())
                        })?;
                    let id = crate::workspace_redirect::resolve_home_campaign(
                        &pool, workspace, account, raw,
                    )
                    .await
                    .map_err(ToolError::Invalid)?;
                    sqlx::query(
                        "UPDATE workspaces SET home_campaign_id = $1, updated_at = now() WHERE id = $2 AND tenant_id = $3",
                    )
                    .bind(id)
                    .bind(workspace)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "status": "saved",
                        "workspace_id": workspace,
                        "home_campaign_id": id,
                        "home_page": id.map(|_| raw.trim_matches('/').to_string()),
                        "cleared": id.is_none(),
                        "marketing_url": crate::workspace_redirect::MARKETING_URL,
                    }))
                })
            },
        );
    }

    // 18 ── list_email_suppressions ────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_email_suppressions",
                "List suppressed email addresses and the reason for each, for this workspace. \
                 This is the app's own email suppression list (bounces and unsubscribes). \
                 Consent-service suppressions are recorded in the shared consent registry — read \
                 them per member with incentiveswift_get_member_consent.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, address, mail_class, reason, source, created_at \
                         FROM email_suppressions WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "address": r.get::<String, _>("address"),
                                "mail_class": r.get::<String, _>("mail_class"),
                                "reason": r.get::<String, _>("reason"),
                                "source": r.get::<Option<String>, _>("source"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 19 ── list_email_templates ───────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_email_templates",
                "List email templates available to this workspace (shared defaults plus this account's own).",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 50, 500);
                    let account = account_id(&ctx)?;
                    // `aid` holds the account id; `aid IS NULL` rows are the shared system defaults.
                    let rows = sqlx::query(
                        "SELECT id, template_type, name, subject, is_default, created_at \
                         FROM email_templates WHERE aid = $1 OR aid IS NULL \
                         ORDER BY template_type, name LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "template_type": r.get::<String, _>("template_type"),
                                "name": r.get::<String, _>("name"),
                                "subject": r.get::<String, _>("subject"),
                                "is_default": r.get::<Option<bool>, _>("is_default"),
                                "created_at": r.get::<Option<DateTime<Utc>>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 20 ── list_iqs_funnels (+submissions) ────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_iqs_funnels",
                "List IQS funnels with their recent submissions (score, outcome) for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let funnel_rows = sqlx::query(
                        "SELECT id, name, funnel_type, status, slug, response_count, created_at \
                         FROM iqs_funnels WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let mut items = Vec::with_capacity(funnel_rows.len());
                    for fu in &funnel_rows {
                        let fid = fu.get::<Uuid, _>("id");
                        let sub_rows = sqlx::query(
                            "SELECT id, contact_id, total_score, outcome, classification, \
                                    created_at, answers \
                             FROM iqs_submissions WHERE funnel_id = $1 \
                             ORDER BY created_at DESC LIMIT 20",
                        )
                        .bind(fid)
                        .fetch_all(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                        let submissions: Vec<Value> = sub_rows
                            .iter()
                            .map(|s| {
                                json!({
                                    "id": s.get::<Uuid, _>("id"),
                                    "contact_id": s.get::<Uuid, _>("contact_id"),
                                    "total_score": s.get::<i32, _>("total_score"),
                                    "outcome": s.get::<Option<String>, _>("outcome"),
                                    "classification": s.get::<Option<String>, _>("classification"),
                                    "created_at": s.get::<DateTime<Utc>, _>("created_at"),
                                    "answers": s.get::<Value, _>("answers"),
                                })
                            })
                            .collect();
                        items.push(json!({
                            "id": fu.get::<Uuid, _>("id"),
                            "name": fu.get::<String, _>("name"),
                            "funnel_type": fu.get::<String, _>("funnel_type"),
                            "status": fu.get::<String, _>("status"),
                            "slug": fu.get::<String, _>("slug"),
                            "response_count": fu.get::<i32, _>("response_count"),
                            "created_at": fu.get::<DateTime<Utc>, _>("created_at"),
                            "submissions": submissions,
                        }));
                    }
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 21 ── list_business_deals (+pledges) ─────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_business_deals",
                "List business loyalty deals and the pledges businesses made, for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let deal_rows = sqlx::query(
                        "SELECT id, business_id, business_name, program_id, deal_type, deal_value, \
                                deal_description, min_purchase, points_required, is_active, \
                                valid_from, valid_until, redemptions_limit, current_redemptions, \
                                created_at \
                         FROM business_loyalty_deals WHERE owner_account_id = $1 \
                         ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let deals: Vec<Value> = deal_rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "business_id": r.get::<Uuid, _>("business_id"),
                                "business_name": r.get::<String, _>("business_name"),
                                "program_id": r.get::<Uuid, _>("program_id"),
                                "deal_type": r.get::<String, _>("deal_type"),
                                "deal_value": r.get::<String, _>("deal_value"),
                                "deal_description": r.get::<Option<String>, _>("deal_description"),
                                "min_purchase": r.get::<Option<String>, _>("min_purchase"),
                                "points_required": r.get::<i32, _>("points_required"),
                                "is_active": r.get::<bool, _>("is_active"),
                                "valid_from": r.get::<Option<DateTime<Utc>>, _>("valid_from"),
                                "valid_until": r.get::<Option<DateTime<Utc>>, _>("valid_until"),
                                "redemptions_limit": r.get::<i32, _>("redemptions_limit"),
                                "current_redemptions": r.get::<i32, _>("current_redemptions"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    let pledge_rows = sqlx::query(
                        "SELECT id, business_id, business_name, business_phone, offer_type, \
                                offer_value, offer_description, status, min_purchase, valid_until, \
                                created_at \
                         FROM business_pledges \
                         WHERE campaign_id IN (SELECT id FROM campaigns WHERE account_id = $1) \
                         ORDER BY created_at DESC LIMIT 20",
                    )
                    .bind(account)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let pledges: Vec<Value> = pledge_rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "business_id": r.get::<Uuid, _>("business_id"),
                                "business_name": r.get::<String, _>("business_name"),
                                "business_phone": r.get::<Option<String>, _>("business_phone"),
                                "offer_type": r.get::<String, _>("offer_type"),
                                "offer_value": r.get::<Option<String>, _>("offer_value"),
                                "offer_description": r.get::<Option<String>, _>("offer_description"),
                                "status": r.get::<Option<String>, _>("status"),
                                "min_purchase": r.get::<Option<String>, _>("min_purchase"),
                                "valid_until": r.get::<Option<DateTime<Utc>>, _>("valid_until"),
                                "created_at": r.get::<Option<DateTime<Utc>>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "deals": { "count": deals.len(), "items": deals },
                        "pledges": { "count": pledges.len(), "items": pledges },
                    }))
                })
            },
        );
    }

    // 22 ── list_calendar_events ───────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_calendar_events",
                "List calendar events (title, time, status) for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, title, description, location, event_type, starts_at, ends_at, \
                                all_day, status, created_at \
                         FROM calendar_events WHERE tenant_id = $1 ORDER BY starts_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "title": r.get::<String, _>("title"),
                                "description": r.get::<Option<String>, _>("description"),
                                "location": r.get::<Option<String>, _>("location"),
                                "event_type": r.get::<Option<String>, _>("event_type"),
                                "starts_at": r.get::<DateTime<Utc>, _>("starts_at"),
                                "ends_at": r.get::<Option<DateTime<Utc>>, _>("ends_at"),
                                "all_day": r.get::<bool, _>("all_day"),
                                "status": r.get::<String, _>("status"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 23 ── list_reviews ───────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_reviews",
                "List customer reviews (rating, status) for this workspace, with body excerpted.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, campaign_id, contact_id, rating, title, body, reviewer_name, \
                                status, created_at \
                         FROM reviews WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "campaign_id": r.get::<Option<Uuid>, _>("campaign_id"),
                                "contact_id": r.get::<Option<Uuid>, _>("contact_id"),
                                "rating": r.get::<i32, _>("rating"),
                                "title": r.get::<Option<String>, _>("title"),
                                "body_excerpt": excerpt(r.get::<Option<String>, _>("body").as_deref()),
                                "reviewer_name": r.get::<Option<String>, _>("reviewer_name"),
                                "status": r.get::<String, _>("status"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 24 ── list_leads ─────────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_leads",
                "List leads (name, email, phone, status) captured for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, name, email, phone, status, created_at \
                         FROM leads WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "name": r.get::<Option<String>, _>("name"),
                                "email": r.get::<Option<String>, _>("email"),
                                "phone": r.get::<Option<String>, _>("phone"),
                                "status": r.get::<Option<String>, _>("status"),
                                "created_at": r.get::<Option<DateTime<Utc>>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 25 ── list_earn_channels (+clicks) ───────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_earn_channels",
                "List earn channels (points per click, redirect) with click totals, for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    // expected_answer / approval_notes are deliberately NOT selected (secrets / internal).
                    let rows = sqlx::query(
                        "SELECT id, campaign_id, channel_code, label, description, \
                                points_per_click, max_clicks_per_contact, redirect_url, \
                                verification_type, is_active, created_at, \
                                (SELECT count(*) FROM earn_click_log cl \
                                 WHERE cl.channel_id = ec.id) AS click_count \
                         FROM earn_channels ec WHERE account_id = $1 \
                         ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                                "channel_code": r.get::<String, _>("channel_code"),
                                "label": r.get::<String, _>("label"),
                                "description": r.get::<String, _>("description"),
                                "points_per_click": r.get::<i32, _>("points_per_click"),
                                "max_clicks_per_contact": r.get::<i32, _>("max_clicks_per_contact"),
                                "redirect_url": r.get::<String, _>("redirect_url"),
                                "verification_type": r.get::<String, _>("verification_type"),
                                "is_active": r.get::<bool, _>("is_active"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                                "click_count": r.get::<i64, _>("click_count"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 26 ── list_streaks_wins ──────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_streaks_wins",
                "List campaign streaks and wins (prize label, redeemed) for this workspace.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let streak_rows = sqlx::query(
                        "SELECT s.contact_id, s.campaign_id, s.loss_streak, s.total_spins, \
                                s.last_spin_at \
                         FROM campaign_streaks s \
                         JOIN campaigns c ON c.id = s.campaign_id \
                         WHERE c.account_id = $1 ORDER BY s.last_spin_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let streaks: Vec<Value> = streak_rows
                        .iter()
                        .map(|r| {
                            json!({
                                "contact_id": r.get::<Uuid, _>("contact_id"),
                                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                                "loss_streak": r.get::<i32, _>("loss_streak"),
                                "total_spins": r.get::<i32, _>("total_spins"),
                                "last_spin_at": r.get::<DateTime<Utc>, _>("last_spin_at"),
                            })
                        })
                        .collect();
                    let win_rows = sqlx::query(
                        "SELECT w.id, w.campaign_id, w.contact_id, w.prize_id, w.prize_label, \
                                w.prize_type, w.streak_when_won, w.was_pity, w.redeemed, \
                                w.redeemed_at, w.created_at \
                         FROM campaign_wins w \
                         JOIN campaigns c ON c.id = w.campaign_id \
                         WHERE c.account_id = $1 ORDER BY w.created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let wins: Vec<Value> = win_rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "campaign_id": r.get::<Uuid, _>("campaign_id"),
                                "contact_id": r.get::<Uuid, _>("contact_id"),
                                "prize_id": r.get::<String, _>("prize_id"),
                                "prize_label": r.get::<String, _>("prize_label"),
                                "prize_type": r.get::<String, _>("prize_type"),
                                "streak_when_won": r.get::<i32, _>("streak_when_won"),
                                "was_pity": r.get::<bool, _>("was_pity"),
                                "redeemed": r.get::<bool, _>("redeemed"),
                                "redeemed_at": r.get::<Option<DateTime<Utc>>, _>("redeemed_at"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "streaks": { "count": streaks.len(), "items": streaks },
                        "wins": { "count": wins.len(), "items": wins },
                    }))
                })
            },
        );
    }

    // 27 ── get_point_treasury ─────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_point_treasury",
                "Report the point treasury totals (issued, redeemed, liability, float) for the network.",
            ),
            move |_ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    // point_treasury is a single network-wide ledger (no per-account axis), so there
                    // is exactly one row and no cross-tenant data to leak.
                    let row = sqlx::query(
                        "SELECT id, total_points_issued, total_points_redeemed, \
                                total_revenue_collected::text AS total_revenue_collected, \
                                total_reimbursements_paid::text AS total_reimbursements_paid, \
                                outstanding_liability::text AS outstanding_liability, \
                                minimum_float::text AS minimum_float, updated_at, on_float_breach, \
                                float_breaches, last_breach_at, \
                                float_coverage_pct::text AS float_coverage_pct, \
                                float_burn_months::text AS float_burn_months \
                         FROM point_treasury LIMIT 1",
                    )
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    Ok(json!({
                        "id": row.get::<Uuid, _>("id"),
                        "total_points_issued": row.get::<Option<i64>, _>("total_points_issued"),
                        "total_points_redeemed": row.get::<Option<i64>, _>("total_points_redeemed"),
                        "total_revenue_collected": row.get::<Option<String>, _>("total_revenue_collected"),
                        "total_reimbursements_paid": row.get::<Option<String>, _>("total_reimbursements_paid"),
                        "outstanding_liability": row.get::<Option<String>, _>("outstanding_liability"),
                        "minimum_float": row.get::<Option<String>, _>("minimum_float"),
                        "updated_at": row.get::<Option<DateTime<Utc>>, _>("updated_at"),
                        "on_float_breach": row.get::<String, _>("on_float_breach"),
                        "float_breaches": row.get::<i32, _>("float_breaches"),
                        "last_breach_at": row.get::<Option<DateTime<Utc>>, _>("last_breach_at"),
                        "float_coverage_pct": row.get::<String, _>("float_coverage_pct"),
                        "float_burn_months": row.get::<String, _>("float_burn_months"),
                    }))
                })
            },
        );
    }

    // ── W1 campaigns: create / update / archive ────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_campaign",
                "Create a new campaign in this workspace. Requires name, type and tag_namespace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "type": {"type": "string"},
                    "tag_namespace": {"type": "string"},
                    "config": {"type": "object"},
                    "delivery_method": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["name", "type", "tag_namespace"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let ctype = ctx.str_arg(&args, "type")?.trim().to_string();
                    let namespace = ctx.str_arg(&args, "tag_namespace")?.trim().to_string();
                    if name.is_empty() {
                        return Err(ToolError::Invalid("name is required".into()));
                    }
                    if namespace.is_empty() {
                        return Err(ToolError::Invalid("tag_namespace is required".into()));
                    }
                    if !crate::db::campaigns::VALID_MECHANIC_TYPES.contains(&ctype.as_str()) {
                        return Err(ToolError::Invalid(format!(
                            "unknown campaign type '{ctype}'"
                        )));
                    }
                    let config = args.get("config").cloned().unwrap_or_else(|| json!({}));
                    let delivery_method = opt_str(&args, "delivery_method")
                        .unwrap_or("webhook")
                        .to_string();
                    let id = Uuid::new_v4();
                    let slug = slugify(&name);
                    // The same workspace + address gate the request door applies: a campaign with no
                    // workspace address has no public link, so it must not be created.
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    crate::subdomains::require_address(&pool, workspace)
                        .await
                        .map_err(|e| ToolError::Invalid(e.to_string()))?;
                    // The same rule module the request door uses (David, 2026-12-11): reserved words
                    // and format first, then per-WORKSPACE uniqueness. Absent = the generated slug.
                    let path = match opt_str(&args, "path").map(str::trim).filter(|p| !p.is_empty())
                    {
                        Some(raw) => crate::campaign_path::require_free(&pool, workspace, raw, None)
                            .await
                            .map_err(|e| ToolError::Invalid(e.to_string()))?,
                        None => crate::campaign_path::default_for_new(&pool, workspace, &slug)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?,
                    };
                    sqlx::query(
                        "INSERT INTO campaigns (id, account_id, workspace_id, name, slug, path, type, status, config, \
                         tag_namespace, outcome_tags, delivery_method, delivery_config) \
                         VALUES ($1, $2, $12, $3, $4, $11, $5, 'draft', $6, $7, $8, $9, $10)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(&slug)
                    .bind(&ctype)
                    .bind(&config)
                    .bind(&namespace)
                    .bind(json!({}))
                    .bind(&delivery_method)
                    .bind(json!({}))
                    .bind(&path)
                    .bind(workspace)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "workspace_id": workspace, "name": name, "slug": slug, "path": path, "type": ctype, "status": "draft" }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_campaign",
                "Update a campaign's name, status, config or delivery method by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "status": {"type": "string"},
                    "config": {"type": "object"},
                    "delivery_method": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    // The three states the product speaks in (David, 2026-12-11): Active accepts
                    // entries everywhere, Paused accepts nothing anywhere and keeps every row,
                    // Draft was never public. Nothing else is writable here — and "pause" is
                    // offered instead of any word that sounds like deletion.
                    let status = opt_str(&args, "status").map(|s| s.trim().to_ascii_lowercase());
                    if let Some(ref s) = status {
                        if !matches!(s.as_str(), "active" | "paused" | "draft") {
                            return Err(ToolError::Invalid(format!(
                                "Unknown campaign status '{s}'. Send 'active' to accept entries again, \
                                 'paused' to stop accepting them while keeping every entry and lead, \
                                 or 'draft' for a campaign that was never published."
                            )));
                        }
                    }
                    let config = args.get("config").cloned();
                    let delivery_method = opt_str(&args, "delivery_method").map(|s| s.to_string());
                    let res = sqlx::query(
                        "UPDATE campaigns SET name = COALESCE($2, name), status = COALESCE($3, status), \
                         config = COALESCE($4, config), delivery_method = COALESCE($5, delivery_method) \
                         WHERE id = $1 AND account_id = $6",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(status)
                    .bind(config)
                    .bind(delivery_method)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        // ── export_campaign_data ─────────────────────────────────────────────
        // David, 2026-12-11: "tell them to download that data or download their leads... that is a
        // retention feature, not a feature of deleting." The MCP door gets the same export the
        // console button downloads, as CSV TEXT, so an agent can hand a customer their data without
        // a browser. Same columns, same escaping (one implementation: the handler's `csv_cell`).
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_export_campaign_data",
                "Export one campaign's entries as CSV text: one row per entry with the lead's name, email, phone and business, plus score, outcome, tags and date. Scoped to this account.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "limit": {"type": "integer"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let limit = ctx.limit(args.get("limit"), 2000, 20000);
                    let campaign_name: Option<String> = sqlx::query_scalar(
                        "SELECT name FROM campaigns WHERE id = $1 AND account_id = $2",
                    )
                    .bind(id)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let Some(campaign_name) = campaign_name else {
                        return Err(ToolError::NotFound);
                    };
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
                           JOIN campaigns k ON k.id = e.campaign_id
                          WHERE e.campaign_id = $1 AND k.account_id = $2
                          ORDER BY e.created_at
                          LIMIT $3",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let mut csv = String::from("campaign,entered_at,name,email,phone,business,score,outcome,tags\n");
                    for (at, score, outcome, tags, first, last, email, phone, business) in &rows {
                        let name = format!(
                            "{} {}",
                            first.clone().unwrap_or_default().trim(),
                            last.clone().unwrap_or_default().trim()
                        )
                        .trim()
                        .to_string();
                        let cells = [
                            campaign_name.clone(),
                            at.to_rfc3339(),
                            name,
                            email.clone().unwrap_or_default(),
                            phone.clone().unwrap_or_default(),
                            business.clone().unwrap_or_default(),
                            score.map(|s| s.to_string()).unwrap_or_default(),
                            outcome.clone().unwrap_or_default(),
                            tags.clone().unwrap_or_default().join("; "),
                        ];
                        csv.push_str(
                            &cells
                                .iter()
                                .map(|c| crate::handlers::campaigns::csv_cell(c))
                                .collect::<Vec<_>>()
                                .join(","),
                        );
                        csv.push('\n');
                    }
                    Ok(json!({ "campaign_id": id, "rows": rows.len(), "csv": csv }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_campaign",
                "Archive a campaign by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "hard_delete": {"type": "boolean"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM campaigns WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE campaigns SET status = 'archived' WHERE id = $1 AND account_id = $2",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W1b completion redirects (kanban t_0e525c6f) ──────────────────────────
    // The third door to the SAME engine the play pages and the console use: rules validated by
    // `campaign_redirects::validate_set` (one refusal sentence, http/https only, no self-loop) and
    // stored by `campaign_redirects::replace`, so an MCP caller cannot save a rule the console would
    // refuse or a play page could not evaluate. Read first, then preview a completion, then write.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_campaign_redirects",
                "List a campaign's completion redirect rules in the order they are evaluated. Requires campaign_id.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign_id": {"type": "string"} },
                "required": ["campaign_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "campaign_id")?;
                    let (slug, _tenant) = campaign_scope(&pool, &account, &id).await?;
                    let play_path = campaign_public_path(&pool, &id).await?;
                    let rules = crate::campaign_redirects::load(&pool, &id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let active = rules.iter().filter(|r| r.is_active).count();
                    Ok(json!({
                        "campaign_id": id,
                        "slug": slug,
                        "play_path": play_path,
                        "rules": rules,
                        "active": active,
                        "note": if rules.is_empty() {
                            "No rules yet: a finished player sees the campaign's normal result screen."
                        } else {
                            "A specific answer or segment wins over a score band, which wins over an outcome, which wins over a play count."
                        }
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_preview_campaign_redirect",
                "Ask where a described completion would send a visitor, using the campaign's saved rules. Nothing is written. Requires campaign_id; supply answer/question, score, outcome, segment or spins.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "question_id": {"type": "string"},
                    "answer_value": {"type": "string"},
                    "score": {"type": "number"},
                    "outcome": {"type": "string"},
                    "segment_id": {"type": "string"},
                    "total_spins": {"type": "integer"}
                },
                "required": ["campaign_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "campaign_id")?;
                    let (slug, _tenant) = campaign_scope(&pool, &account, &id).await?;
                    let rules = crate::campaign_redirects::load(&pool, &id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let mut completion = crate::campaign_redirects::Completion::default();
                    if let Some(q) = opt_str(&args, "question_id")
                        .and_then(|s| Uuid::parse_str(s.trim()).ok())
                    {
                        completion.answers.push((
                            q,
                            opt_str(&args, "answer_value").unwrap_or("").to_string(),
                        ));
                    }
                    completion.score_percent =
                        args.get("score").and_then(Value::as_f64).unwrap_or(0.0);
                    completion.outcome = opt_str(&args, "outcome").unwrap_or("").to_string();
                    completion.segment_id =
                        opt_str(&args, "segment_id").map(|s| s.trim().to_string());
                    completion.total_spins = args
                        .get("total_spins")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .clamp(0, 100_000) as i32;
                    match crate::campaign_redirects::resolve(&rules, &completion) {
                        Some(rule) => Ok(json!({
                            "campaign_id": id,
                            "slug": slug,
                            "destination": rule.url,
                            "matched_rule": {
                                "id": rule.id,
                                "kind": rule.rule_kind,
                                "because": crate::campaign_redirects::describe(&rule.rule_kind, &rule.match_rule),
                            },
                            "fallback": "Nothing else applies: this rule decided the destination."
                        })),
                        None => Ok(json!({
                            "campaign_id": id,
                            "slug": slug,
                            "destination": Value::Null,
                            "matched_rule": Value::Null,
                            "fallback": "No rule matches this completion: the visitor sees the campaign's normal result screen (after its own Redirect URL and the workspace redirect, if set)."
                        })),
                    }
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_campaign_redirects",
                "Replace a campaign's completion redirect rules. Each rule sends a finished player to a URL based on a quiz answer, the wheel segment they landed on, a score band, an outcome, or how many times they have played. Sending an empty list removes every rule. Requires campaign_id and rules.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "rules": {
                        "type": "array",
                        "maxItems": 200,
                        "items": {
                            "type": "object",
                            "properties": {
                                "rule_kind": {"type": "string", "enum": ["answer", "segment", "score", "outcome", "spins"]},
                                "match": {"type": "object"},
                                "url": {"type": "string"},
                                "priority": {"type": "integer"},
                                "is_active": {"type": "boolean"}
                            },
                            "required": ["rule_kind", "match", "url"]
                        }
                    }
                },
                "required": ["campaign_id", "rules"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "campaign_id")?;
                    let (slug, tenant) = campaign_scope(&pool, &account, &id).await?;
                    let inputs: Vec<crate::campaign_redirects::RuleInput> =
                        serde_json::from_value(args.get("rules").cloned().unwrap_or(json!([])))
                            .map_err(|e| {
                                ToolError::Invalid(format!(
                                    "rules must be a list of {{rule_kind, match, url}}: {e}"
                                ))
                            })?;
                    // The same validation the console PUT runs: one sentence per refusal, and nothing
                    // is written unless every rule passes.
                    let play_path = campaign_public_path(&pool, &id).await?;
                    let validated =
                        crate::campaign_redirects::validate_set(&inputs, &play_path)
                            .map_err(ToolError::Invalid)?;
                    let saved = crate::campaign_redirects::replace(&pool, &id, &tenant, &validated)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "campaign_id": id,
                        "slug": slug,
                        "saved": saved.len(),
                        "active": saved.iter().filter(|r| r.is_active).count(),
                        "rules": saved,
                        "message": format!(
                            "Saved {} redirect rule{}.",
                            saved.len(),
                            if saved.len() == 1 { "" } else { "s" }
                        )
                    }))
                })
            },
        );
    }

    // ── W2 offers: create / update / archive ───────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_offer",
                "Create a promotional offer (name, discount percent, dollar cap) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "discount_percent": {"type": "integer"},
                    "cap_dollars": {"type": "integer"}
                },
                "required": ["name", "discount_percent", "cap_dollars"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    if name.is_empty() {
                        return Err(ToolError::Invalid("name is required".into()));
                    }
                    let discount = args
                        .get("discount_percent")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .ok_or_else(|| ToolError::Invalid("discount_percent must be an integer".into()))?;
                    let cap = args
                        .get("cap_dollars")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .ok_or_else(|| ToolError::Invalid("cap_dollars must be an integer".into()))?;
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO offers (id, tenant_id, name, discount_percent, cap_dollars) \
                         VALUES ($1, $2, $3, $4, $5)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(discount)
                    .bind(cap)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "name": name, "discount_percent": discount, "cap_dollars": cap }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_offer",
                "Update an offer's name, discount, cap or active flag by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "discount_percent": {"type": "integer"},
                    "cap_dollars": {"type": "integer"},
                    "active": {"type": "boolean"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let discount = args.get("discount_percent").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let cap = args.get("cap_dollars").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let active = args.get("active").and_then(|v| v.as_bool());
                    let res = sqlx::query(
                        "UPDATE offers SET name = COALESCE($2, name), \
                         discount_percent = COALESCE($3, discount_percent), \
                         cap_dollars = COALESCE($4, cap_dollars), active = COALESCE($5, active) \
                         WHERE id = $1 AND tenant_id = $6",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(discount)
                    .bind(cap)
                    .bind(active)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_offer",
                "Archive an offer by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM offers WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE offers SET active = false WHERE id = $1 AND tenant_id = $2",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W3 loyalty_programs: create / update / archive ────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_loyalty_program",
                "Create a loyalty program (name, optional currency name and points-per-checkin).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "currency_name": {"type": "string"},
                    "points_per_checkin": {"type": "integer"}
                },
                "required": ["name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    if name.is_empty() {
                        return Err(ToolError::Invalid("name is required".into()));
                    }
                    let currency = opt_str(&args, "currency_name")
                        .unwrap_or("Points")
                        .to_string();
                    let points = args
                        .get("points_per_checkin")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .unwrap_or(10);
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO loyalty_programs (id, account_id, name, currency_name, points_per_checkin) \
                         VALUES ($1, $2, $3, $4, $5)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(&currency)
                    .bind(points)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "name": name, "currency_name": currency, "is_active": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_loyalty_program",
                "Update a loyalty program's name, currency or points-per-checkin by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "currency_name": {"type": "string"},
                    "points_per_checkin": {"type": "integer"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let currency = opt_str(&args, "currency_name").map(|s| s.to_string());
                    let points = args.get("points_per_checkin").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let res = sqlx::query(
                        "UPDATE loyalty_programs lp SET name = COALESCE($2, lp.name), \
                         currency_name = COALESCE($3, lp.currency_name), \
                         points_per_checkin = COALESCE($4, lp.points_per_checkin) \
                         WHERE lp.id = $1 AND (lp.account_id = $5 \
                            OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $5) \
                            OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $5))",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(currency)
                    .bind(points)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_loyalty_program",
                "Archive a loyalty program by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query(
                            "DELETE FROM loyalty_programs lp WHERE lp.id = $1 AND \
                             (lp.account_id = $2 \
                              OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $2) \
                              OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $2))",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE loyalty_programs lp SET is_active = false WHERE lp.id = $1 AND \
                             (lp.account_id = $2 \
                              OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $2) \
                              OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $2))",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W4 loyalty_reward_tiers: create / update / archive ────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_reward_tier",
                "Create a reward tier on a loyalty program this workspace owns (name, points, reward tag).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "program_id": {"type": "string"},
                    "name": {"type": "string"},
                    "points_required": {"type": "integer"},
                    "reward_tag": {"type": "string"}
                },
                "required": ["program_id", "name", "points_required", "reward_tag"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let program_id = ctx.uuid_arg(&args, "program_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT lp.id FROM loyalty_programs lp WHERE lp.id = $1 AND \
                         (lp.account_id = $2 OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $2) \
                          OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $2))",
                        program_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let points = args
                        .get("points_required")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .ok_or_else(|| ToolError::Invalid("points_required must be an integer".into()))?;
                    let tag = ctx.str_arg(&args, "reward_tag")?.trim().to_string();
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO loyalty_reward_tiers (id, program_id, name, points_required, reward_tag) \
                         VALUES ($1, $2, $3, $4, $5)",
                    )
                    .bind(id)
                    .bind(program_id)
                    .bind(&name)
                    .bind(points)
                    .bind(&tag)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "program_id": program_id, "name": name, "points_required": points }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_reward_tier",
                "Update a reward tier's name, points, tag or approval flag by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "points_required": {"type": "integer"},
                    "reward_tag": {"type": "string"},
                    "requires_approval": {"type": "boolean"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let points = args.get("points_required").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let tag = opt_str(&args, "reward_tag").map(|s| s.trim().to_string());
                    let approval = args.get("requires_approval").and_then(|v| v.as_bool());
                    let res = sqlx::query(
                        "UPDATE loyalty_reward_tiers rt SET name = COALESCE($2, rt.name), \
                         points_required = COALESCE($3, rt.points_required), \
                         reward_tag = COALESCE($4, rt.reward_tag), \
                         requires_approval = COALESCE($5, rt.requires_approval) \
                         WHERE rt.id = $1 AND rt.program_id IN (SELECT lp.id FROM loyalty_programs lp \
                            WHERE lp.account_id = $6 OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $6) \
                            OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $6))",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(points)
                    .bind(tag)
                    .bind(approval)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_reward_tier",
                "Hard-delete a reward tier by id (tiers have no archive state, so the flag is required).",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id", "hard_delete"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    if !opt_bool(&args, "hard_delete") {
                        return Err(ToolError::Invalid(
                            "a reward tier has no archive state; pass hard_delete = true to delete it".into(),
                        ));
                    }
                    let res = sqlx::query(
                        "DELETE FROM loyalty_reward_tiers rt WHERE rt.id = $1 AND rt.program_id IN \
                         (SELECT lp.id FROM loyalty_programs lp WHERE lp.account_id = $2 \
                            OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $2) \
                            OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $2))",
                    )
                    .bind(id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "deleted": true }))
                })
            },
        );
    }

    // ── W5 campaign_milestones: create / update / archive ─────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_milestone",
                "Create a milestone on a campaign this workspace owns (name and points required).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "name": {"type": "string"},
                    "points_required": {"type": "integer"},
                    "action_type": {"type": "string"}
                },
                "required": ["campaign_id", "name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT id FROM campaigns WHERE id = $1 AND account_id = $2",
                        campaign_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    if name.is_empty() {
                        return Err(ToolError::Invalid("name is required".into()));
                    }
                    let points = args
                        .get("points_required")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .unwrap_or(0);
                    let action = opt_str(&args, "action_type").unwrap_or("fire_webhook").to_string();
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO campaign_milestones (id, campaign_id, name, points_required, action_type) \
                         VALUES ($1, $2, $3, $4, $5)",
                    )
                    .bind(id)
                    .bind(campaign_id)
                    .bind(&name)
                    .bind(points)
                    .bind(&action)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "campaign_id": campaign_id, "name": name }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_milestone",
                "Update a milestone's name, points or action by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "points_required": {"type": "integer"},
                    "action_type": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let points = args.get("points_required").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let action = opt_str(&args, "action_type").map(|s| s.to_string());
                    let res = sqlx::query(
                        "UPDATE campaign_milestones m SET name = COALESCE($2, m.name), \
                         points_required = COALESCE($3, m.points_required), \
                         action_type = COALESCE($4, m.action_type) \
                         WHERE m.id = $1 AND m.campaign_id IN (SELECT id FROM campaigns WHERE account_id = $5)",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(points)
                    .bind(action)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_milestone",
                "Archive a milestone by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query(
                            "DELETE FROM campaign_milestones m WHERE m.id = $1 AND m.campaign_id IN \
                             (SELECT id FROM campaigns WHERE account_id = $2)",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE campaign_milestones m SET is_active = false WHERE m.id = $1 AND m.campaign_id IN \
                             (SELECT id FROM campaigns WHERE account_id = $2)",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W6 campaign_secret_codes: create / update / archive ───────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_secret_code",
                "Create a secret code on a campaign this workspace owns (code and points).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "code": {"type": "string"},
                    "points": {"type": "integer"},
                    "max_uses": {"type": "integer"}
                },
                "required": ["campaign_id", "code"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT id FROM campaigns WHERE id = $1 AND account_id = $2",
                        campaign_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let code = ctx.str_arg(&args, "code")?.trim().to_string();
                    if code.is_empty() {
                        return Err(ToolError::Invalid("code is required".into()));
                    }
                    let points = args
                        .get("points")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .unwrap_or(100);
                    let max_uses = args.get("max_uses").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO campaign_secret_codes (id, campaign_id, code, points, max_uses) \
                         VALUES ($1, $2, $3, $4, $5)",
                    )
                    .bind(id)
                    .bind(campaign_id)
                    .bind(&code)
                    .bind(points)
                    .bind(max_uses)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "campaign_id": campaign_id, "code": code, "points": points }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_secret_code",
                "Update a secret code's code, points or max uses by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "code": {"type": "string"},
                    "points": {"type": "integer"},
                    "max_uses": {"type": "integer"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let code = opt_str(&args, "code").map(|s| s.trim().to_string());
                    let points = args.get("points").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let max_uses = args.get("max_uses").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let res = sqlx::query(
                        "UPDATE campaign_secret_codes sc SET code = COALESCE($2, sc.code), \
                         points = COALESCE($3, sc.points), max_uses = COALESCE($4, sc.max_uses) \
                         WHERE sc.id = $1 AND sc.campaign_id IN (SELECT id FROM campaigns WHERE account_id = $5)",
                    )
                    .bind(id)
                    .bind(code)
                    .bind(points)
                    .bind(max_uses)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_secret_code",
                "Archive a secret code by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query(
                            "DELETE FROM campaign_secret_codes sc WHERE sc.id = $1 AND sc.campaign_id IN \
                             (SELECT id FROM campaigns WHERE account_id = $2)",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE campaign_secret_codes sc SET is_active = false WHERE sc.id = $1 AND sc.campaign_id IN \
                             (SELECT id FROM campaigns WHERE account_id = $2)",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W7 earn_channels: create / update / archive ───────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_earn_channel",
                "Create an earn channel on a campaign this workspace owns (channel_code and label).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "channel_code": {"type": "string"},
                    "label": {"type": "string"},
                    "points_per_click": {"type": "integer"}
                },
                "required": ["campaign_id", "channel_code"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT id FROM campaigns WHERE id = $1 AND account_id = $2",
                        campaign_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let code = ctx.str_arg(&args, "channel_code")?.trim().to_string();
                    if code.is_empty() {
                        return Err(ToolError::Invalid("channel_code is required".into()));
                    }
                    let label = opt_str(&args, "label").unwrap_or("").to_string();
                    let points = args
                        .get("points_per_click")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .unwrap_or(0);
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO earn_channels (id, account_id, campaign_id, channel_code, label, points_per_click) \
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(campaign_id)
                    .bind(&code)
                    .bind(&label)
                    .bind(points)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "campaign_id": campaign_id, "channel_code": code }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_earn_channel",
                "Update an earn channel's code, label or points-per-click by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "channel_code": {"type": "string"},
                    "label": {"type": "string"},
                    "points_per_click": {"type": "integer"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let code = opt_str(&args, "channel_code").map(|s| s.trim().to_string());
                    let label = opt_str(&args, "label").map(|s| s.to_string());
                    let points = args.get("points_per_click").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let res = sqlx::query(
                        "UPDATE earn_channels ec SET channel_code = COALESCE($2, ec.channel_code), \
                         label = COALESCE($3, ec.label), points_per_click = COALESCE($4, ec.points_per_click) \
                         WHERE ec.id = $1 AND ec.account_id = $5",
                    )
                    .bind(id)
                    .bind(code)
                    .bind(label)
                    .bind(points)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_earn_channel",
                "Archive an earn channel by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM earn_channels WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE earn_channels SET is_active = false WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W8 email_templates: create / update / archive ─────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_email_template",
                "Create an email template (type, name, subject and optional bodies) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "template_type": {"type": "string"},
                    "name": {"type": "string"},
                    "subject": {"type": "string"},
                    "body": {"type": "string"},
                    "html_body": {"type": "string"}
                },
                "required": ["template_type", "name", "subject"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ttype = ctx.str_arg(&args, "template_type")?.trim().to_string();
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let subject = ctx.str_arg(&args, "subject")?.trim().to_string();
                    if name.is_empty() || subject.is_empty() {
                        return Err(ToolError::Invalid("name and subject are required".into()));
                    }
                    let body = opt_str(&args, "body");
                    let html = opt_str(&args, "html_body");
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO email_templates (id, template_type, name, subject, body, html_body, aid) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7)",
                    )
                    .bind(id)
                    .bind(&ttype)
                    .bind(&name)
                    .bind(&subject)
                    .bind(body)
                    .bind(html)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "template_type": ttype, "name": name, "subject": subject }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_email_template",
                "Update an email template's name, subject or bodies by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "subject": {"type": "string"},
                    "body": {"type": "string"},
                    "html_body": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let subject = opt_str(&args, "subject").map(|s| s.trim().to_string());
                    let body = opt_str(&args, "body").map(|s| s.to_string());
                    let html = opt_str(&args, "html_body").map(|s| s.to_string());
                    let res = sqlx::query(
                        "UPDATE email_templates SET name = COALESCE($2, name), \
                         subject = COALESCE($3, subject), body = COALESCE($4, body), \
                         html_body = COALESCE($5, html_body) \
                         WHERE id = $1 AND aid = $6",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(subject)
                    .bind(body)
                    .bind(html)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_email_template",
                "Hard-delete an email template by id (templates have no archive state, so the flag is required).",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id", "hard_delete"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    if !opt_bool(&args, "hard_delete") {
                        return Err(ToolError::Invalid(
                            "an email template has no archive state; pass hard_delete = true to delete it".into(),
                        ));
                    }
                    let res = sqlx::query("DELETE FROM email_templates WHERE id = $1 AND aid = $2")
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "deleted": true }))
                })
            },
        );
    }

    // ── W9 iqs_funnels: create / update / archive ─────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_iqs_funnel",
                "Create an IQS lead-qualification funnel (name, optional funnel type and slug).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "funnel_type": {"type": "string"},
                    "slug": {"type": "string"},
                    "description": {"type": "string"}
                },
                "required": ["name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    if name.is_empty() {
                        return Err(ToolError::Invalid("name is required".into()));
                    }
                    let slug = opt_str(&args, "slug")
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| slugify(&name));
                    let ftype = opt_str(&args, "funnel_type").unwrap_or("survey").to_string();
                    let description = opt_str(&args, "description");
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO iqs_funnels (id, account_id, name, funnel_type, status, slug, description) \
                         VALUES ($1, $2, $3, $4, 'draft', $5, $6)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(&ftype)
                    .bind(&slug)
                    .bind(description)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "name": name, "slug": slug, "status": "draft" }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_iqs_funnel",
                "Update an IQS funnel's name, status or description by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "status": {"type": "string"},
                    "description": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let status = opt_str(&args, "status").map(|s| s.trim().to_string());
                    let description = opt_str(&args, "description").map(|s| s.to_string());
                    let res = sqlx::query(
                        "UPDATE iqs_funnels SET name = COALESCE($2, name), \
                         status = COALESCE($3, status), description = COALESCE($4, description) \
                         WHERE id = $1 AND account_id = $5",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(status)
                    .bind(description)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_iqs_funnel",
                "Archive an IQS funnel by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM iqs_funnels WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE iqs_funnels SET status = 'archived' WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W10 business_loyalty_deals: create / update / archive ─────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_business_deal",
                "Create a business loyalty deal (business, program, deal type and value) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "business_id": {"type": "string"},
                    "business_name": {"type": "string"},
                    "program_id": {"type": "string"},
                    "deal_type": {"type": "string"},
                    "deal_value": {"type": "string"},
                    "points_required": {"type": "integer"}
                },
                "required": ["business_id", "business_name", "program_id", "deal_type", "deal_value"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let business_id = ctx.uuid_arg(&args, "business_id")?;
                    let program_id = ctx.uuid_arg(&args, "program_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT lp.id FROM loyalty_programs lp WHERE lp.id = $1 AND \
                         (lp.account_id = $2 OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $2) \
                          OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $2))",
                        program_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let business_name = ctx.str_arg(&args, "business_name")?.trim().to_string();
                    let deal_type = ctx.str_arg(&args, "deal_type")?.trim().to_string();
                    let deal_value = ctx.str_arg(&args, "deal_value")?.trim().to_string();
                    let points = args
                        .get("points_required")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .unwrap_or(0);
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO business_loyalty_deals (id, business_id, business_name, program_id, \
                         deal_type, deal_value, points_required, owner_account_id) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    )
                    .bind(id)
                    .bind(business_id)
                    .bind(&business_name)
                    .bind(program_id)
                    .bind(&deal_type)
                    .bind(&deal_value)
                    .bind(points)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "business_name": business_name, "deal_type": deal_type }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_business_deal",
                "Update a business deal's type, value, points or active flag by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "deal_type": {"type": "string"},
                    "deal_value": {"type": "string"},
                    "points_required": {"type": "integer"},
                    "is_active": {"type": "boolean"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let deal_type = opt_str(&args, "deal_type").map(|s| s.trim().to_string());
                    let deal_value = opt_str(&args, "deal_value").map(|s| s.trim().to_string());
                    let points = args.get("points_required").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let active = args.get("is_active").and_then(|v| v.as_bool());
                    let res = sqlx::query(
                        "UPDATE business_loyalty_deals SET deal_type = COALESCE($2, deal_type), \
                         deal_value = COALESCE($3, deal_value), \
                         points_required = COALESCE($4, points_required), is_active = COALESCE($5, is_active) \
                         WHERE id = $1 AND owner_account_id = $6",
                    )
                    .bind(id)
                    .bind(deal_type)
                    .bind(deal_value)
                    .bind(points)
                    .bind(active)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_business_deal",
                "Archive a business deal by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM business_loyalty_deals WHERE id = $1 AND owner_account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE business_loyalty_deals SET is_active = false WHERE id = $1 AND owner_account_id = $2",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W11 calendar_events: create / update / archive ────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_calendar_event",
                "Create a calendar event (title and RFC3339 starts_at) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "starts_at": {"type": "string"},
                    "ends_at": {"type": "string"},
                    "description": {"type": "string"},
                    "location": {"type": "string"},
                    "all_day": {"type": "boolean"}
                },
                "required": ["title", "starts_at"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let title = ctx.str_arg(&args, "title")?.trim().to_string();
                    if title.is_empty() {
                        return Err(ToolError::Invalid("title is required".into()));
                    }
                    let starts_at = opt_ts(&args, "starts_at")?
                        .ok_or_else(|| ToolError::Invalid("starts_at is required".into()))?;
                    let ends_at = opt_ts(&args, "ends_at")?;
                    let description = opt_str(&args, "description");
                    let location = opt_str(&args, "location");
                    let all_day = opt_bool(&args, "all_day");
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO calendar_events (id, tenant_id, title, description, location, starts_at, ends_at, all_day) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&title)
                    .bind(description)
                    .bind(location)
                    .bind(starts_at)
                    .bind(ends_at)
                    .bind(all_day)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "title": title, "starts_at": starts_at.to_rfc3339() }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_calendar_event",
                "Update a calendar event's title, times, description or status by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "title": {"type": "string"},
                    "starts_at": {"type": "string"},
                    "ends_at": {"type": "string"},
                    "description": {"type": "string"},
                    "status": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let title = opt_str(&args, "title").map(|s| s.trim().to_string());
                    let starts_at = opt_ts(&args, "starts_at")?;
                    let ends_at = opt_ts(&args, "ends_at")?;
                    let description = opt_str(&args, "description").map(|s| s.to_string());
                    let status = opt_str(&args, "status").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE calendar_events SET title = COALESCE($2, title), \
                         starts_at = COALESCE($3, starts_at), ends_at = COALESCE($4, ends_at), \
                         description = COALESCE($5, description), status = COALESCE($6, status) \
                         WHERE id = $1 AND tenant_id = $7",
                    )
                    .bind(id)
                    .bind(title)
                    .bind(starts_at)
                    .bind(ends_at)
                    .bind(description)
                    .bind(status)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_calendar_event",
                "Archive a calendar event by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM calendar_events WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE calendar_events SET status = 'cancelled' WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W12 reviews: create / update / archive ────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_review",
                "Create a review (rating plus optional title, body and reviewer name) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "rating": {"type": "integer"},
                    "title": {"type": "string"},
                    "body": {"type": "string"},
                    "reviewer_name": {"type": "string"}
                },
                "required": ["rating"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let rating = args
                        .get("rating")
                        .and_then(|v| v.as_i64())
                        .map(|v| v as i32)
                        .ok_or_else(|| ToolError::Invalid("rating must be an integer".into()))?;
                    let title = opt_str(&args, "title");
                    let body = opt_str(&args, "body");
                    let reviewer = opt_str(&args, "reviewer_name");
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO reviews (id, tenant_id, rating, title, body, reviewer_name) \
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(rating)
                    .bind(title)
                    .bind(body)
                    .bind(reviewer)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "rating": rating, "status": "pending" }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_review",
                "Update a review's rating, title, body or status by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "rating": {"type": "integer"},
                    "title": {"type": "string"},
                    "body": {"type": "string"},
                    "status": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let rating = args.get("rating").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let title = opt_str(&args, "title").map(|s| s.to_string());
                    let body = opt_str(&args, "body").map(|s| s.to_string());
                    let status = opt_str(&args, "status").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE reviews SET rating = COALESCE($2, rating), title = COALESCE($3, title), \
                         body = COALESCE($4, body), status = COALESCE($5, status) \
                         WHERE id = $1 AND tenant_id = $6",
                    )
                    .bind(id)
                    .bind(rating)
                    .bind(title)
                    .bind(body)
                    .bind(status)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_review",
                "Archive a review by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM reviews WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE reviews SET status = 'archived' WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W13 support_tickets: create / update / archive ────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_support_ticket",
                "Create a support ticket (subject plus optional description, priority and category).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "subject": {"type": "string"},
                    "description": {"type": "string"},
                    "priority": {"type": "string"},
                    "category": {"type": "string"}
                },
                "required": ["subject"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let subject = ctx.str_arg(&args, "subject")?.trim().to_string();
                    if subject.is_empty() {
                        return Err(ToolError::Invalid("subject is required".into()));
                    }
                    let description = opt_str(&args, "description");
                    let priority = opt_str(&args, "priority").unwrap_or("normal").to_string();
                    let category = opt_str(&args, "category");
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO support_tickets (id, tenant_id, subject, description, priority, category) \
                         VALUES ($1, $2, $3, $4, $5, $6)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&subject)
                    .bind(description)
                    .bind(&priority)
                    .bind(category)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "subject": subject, "status": "open" }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_support_ticket",
                "Update a support ticket's subject, description, status or priority by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "subject": {"type": "string"},
                    "description": {"type": "string"},
                    "status": {"type": "string"},
                    "priority": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let subject = opt_str(&args, "subject").map(|s| s.trim().to_string());
                    let description = opt_str(&args, "description").map(|s| s.to_string());
                    let status = opt_str(&args, "status").map(|s| s.trim().to_string());
                    let priority = opt_str(&args, "priority").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE support_tickets SET subject = COALESCE($2, subject), \
                         description = COALESCE($3, description), status = COALESCE($4, status), \
                         priority = COALESCE($5, priority) \
                         WHERE id = $1 AND tenant_id = $6",
                    )
                    .bind(id)
                    .bind(subject)
                    .bind(description)
                    .bind(status)
                    .bind(priority)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_support_ticket",
                "Archive a support ticket by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM support_tickets WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE support_tickets SET status = 'closed' WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W14 custom_domains: create / update / archive / verify ─────────────────
    // Every arm calls `crate::db::domains`, the SAME functions the REST console calls (fleet rule
    // 2026-12-08, door 3). Before this, create/update/archive carried their own SQL here: create
    // bound the raw argument (so `asdf not a site` was stored over MCP and refused on REST), update
    // rewrote a hostname with no normalisation, and none of them resolved the owner account the way
    // the console does — so the two doors disagreed about the same workspace's rows.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            spec_with_schema(
                "incentiveswift_create_domain",
                "Register a custom hostname for this workspace. It serves the workspace's public \
                     home once its DNS TXT record is verified.",
                json!({
                    "type": "object",
                    "properties": {
                        "domain": {"type": "string"},
                        "target_type": {"type": "string"}
                    },
                    "required": ["domain"],
                    "additionalProperties": false
                }),
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let raw = ctx.str_arg(&args, "domain")?;
                    let target = opt_str(&args, "target_type");
                    let (row, instructions) =
                        crate::db::domains::create_for_account(&pool, account, raw, target)
                            .await
                            .map_err(tool_err)?;
                    Ok(json!({
                        "id": row.id,
                        "domain": row.domain,
                        "target_type": row.target_type,
                        "is_active": row.is_active,
                        "verification_instructions": instructions,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            spec_with_schema(
                "incentiveswift_update_domain",
                "Update a domain's hostname or target type by id, scoped to this workspace. The \
                     hostname is normalised exactly as the console normalises it.",
                json!({
                    "type": "object",
                    "properties": {
                        "id": {"type": "string"},
                        "domain": {"type": "string"},
                        "target_type": {"type": "string"}
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }),
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let domain = opt_str(&args, "domain");
                    let target = opt_str(&args, "target_type");
                    let row =
                        crate::db::domains::update_for_account(&pool, account, id, domain, target)
                            .await
                            .map_err(tool_err)?;
                    Ok(json!({ "id": row.id, "domain": row.domain, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            spec_with_schema(
                "incentiveswift_archive_domain",
                "Stop a domain serving: archive it (soft) or hard-delete it with the hard_delete \
                     flag. Either way the host stops resolving and is freed for any account.",
                json!({
                    "type": "object",
                    "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                    "required": ["id"],
                    "additionalProperties": false
                }),
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let hard = opt_bool(&args, "hard_delete");
                    crate::db::domains::archive_for_account(&pool, account, id, hard)
                        .await
                        .map_err(tool_err)?;
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            spec_with_schema(
                "incentiveswift_verify_domain",
                "Re-run the DNS TXT check for a domain. On success it is marked verified and \
                     starts serving this workspace's public home at its root.",
                json!({
                    "type": "object",
                    "properties": {"id": {"type": "string"}},
                    "required": ["id"],
                    "additionalProperties": false
                }),
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let outcome = crate::db::domains::verify_for_account(&pool, account, id)
                        .await
                        .map_err(tool_err)?;
                    serde_json::to_value(outcome).map_err(|e| ToolError::Unavailable(e.to_string()))
                })
            },
        );
    }

    // ── W15 leads: create / update / archive ──────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_lead",
                "Create a lead (optional name, email and phone) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "email": {"type": "string"},
                    "phone": {"type": "string"}
                },
                "required": [],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                let rt = rt.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = opt_str(&args, "name");
                    let email = opt_str(&args, "email");
                    let phone = opt_str(&args, "phone");
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO leads (id, tenant_id, name, email, phone, status) \
                         VALUES ($1, $2, $3, $4, $5, 'new')",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(name)
                    .bind(email)
                    .bind(phone)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    // CoreSwift lead sync (kanban t_4b20c221): an MCP-created lead is a captured
                    // person. Switch-gated, fire-and-forget, never fails the tool.
                    crate::delivery::coreswift_external::spawn_lead_sync(
                        rt,
                        account,
                        id,
                        name.map(|s| s.to_string()),
                        email.map(|s| s.to_string()),
                        phone.map(|s| s.to_string()),
                        "mcp",
                    );
                    Ok(json!({ "id": id, "status": "new" }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_lead",
                "Update a lead's name, email, phone or status by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "email": {"type": "string"},
                    "phone": {"type": "string"},
                    "status": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.to_string());
                    let email = opt_str(&args, "email").map(|s| s.to_string());
                    let phone = opt_str(&args, "phone").map(|s| s.to_string());
                    let status = opt_str(&args, "status").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE leads SET name = COALESCE($2, name), email = COALESCE($3, email), \
                         phone = COALESCE($4, phone), status = COALESCE($5, status) \
                         WHERE id = $1 AND tenant_id = $6",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(email)
                    .bind(phone)
                    .bind(status)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_lead",
                "Archive a lead by id (soft) or hard-delete it with the hard_delete flag.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM leads WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query(
                            "UPDATE leads SET status = 'archived' WHERE id = $1 AND tenant_id = $2",
                        )
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W17 contacts: list / create / update / archive ─────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_contacts",
                "List contacts visible to this workspace (the contact_tenants link), newest first.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT c.id, c.first_name, c.last_name, c.email, c.phone, c.business_name, \
                                c.website, c.created_at \
                         FROM contacts c \
                         JOIN contact_tenants ct ON ct.contact_id = c.id \
                         WHERE ct.account_id = $1 ORDER BY c.created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "first_name": r.get::<Option<String>, _>("first_name"),
                                "last_name": r.get::<Option<String>, _>("last_name"),
                                "email": r.get::<Option<String>, _>("email"),
                                "phone": r.get::<Option<String>, _>("phone"),
                                "business_name": r.get::<Option<String>, _>("business_name"),
                                "website": r.get::<Option<String>, _>("website"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_contact",
                "Create a contact for this workspace (email is find-or-create within the account).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "first_name": {"type": "string"},
                    "last_name": {"type": "string"},
                    "email": {"type": "string"},
                    "phone": {"type": "string"},
                    "business_name": {"type": "string"},
                    "website": {"type": "string"}
                },
                "required": [],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                let rt = rt_contact.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let first_name = opt_str(&args, "first_name").map(|s| s.trim().to_string());
                    let last_name = opt_str(&args, "last_name").map(|s| s.trim().to_string());
                    let email = opt_str(&args, "email").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                    let phone = opt_str(&args, "phone").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                    let business_name = opt_str(&args, "business_name").map(|s| s.trim().to_string());
                    let website = opt_str(&args, "website").map(|s| s.trim().to_string());
                    if email.is_none() && phone.is_none() {
                        return Err(ToolError::Invalid("email or phone is required".into()));
                    }
                    // Find-or-create by email within this account's link set.
                    if let Some(ref em) = email {
                        let existing: Option<Uuid> = sqlx::query_scalar(
                            "SELECT c.id FROM contacts c \
                             JOIN contact_tenants ct ON ct.contact_id = c.id \
                             WHERE lower(c.email) = lower($1) AND ct.account_id = $2",
                        )
                        .bind(em)
                        .bind(account)
                        .fetch_optional(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                        if let Some(id) = existing {
                            return Ok(json!({ "id": id, "existing": true }));
                        }
                    }
                    let id = Uuid::new_v4();
                    let ins = sqlx::query(
                        "INSERT INTO contacts (id, first_name, last_name, email, phone, business_name, website) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7)",
                    )
                    .bind(id)
                    .bind(&first_name)
                    .bind(&last_name)
                    .bind(&email)
                    .bind(&phone)
                    .bind(&business_name)
                    .bind(&website)
                    .execute(&pool)
                    .await;
                    let id = match ins {
                        Ok(_) => id,
                        Err(e) => {
                            let is_dup = matches!(&e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"));
                            if !is_dup {
                                return Err(ToolError::Unavailable(e.to_string()));
                            }
                            match email {
                                Some(ref em) => sqlx::query_scalar(
                                    "SELECT id FROM contacts WHERE lower(email) = lower($1)",
                                )
                                .bind(em)
                                .fetch_optional(&pool)
                                .await
                                .map_err(|e| ToolError::Unavailable(e.to_string()))?
                                .ok_or_else(|| ToolError::Unavailable("duplicate contact, re-read failed".into()))?,
                                None => return Err(ToolError::Unavailable("duplicate contact".into())),
                            }
                        }
                    };
                    sqlx::query(
                        "INSERT INTO contact_tenants (contact_id, account_id, source) VALUES ($1, $2, 'mcp') \
                         ON CONFLICT DO NOTHING",
                    )
                    .bind(id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    // CoreSwift lead sync (kanban t_4b20c221): an MCP-created contact is a captured
                    // person. Switch-gated, fire-and-forget, never fails the tool.
                    crate::delivery::coreswift_external::spawn_contact_sync_rt(
                        rt,
                        account,
                        id,
                        vec![],
                        None,
                        json!({}),
                        "mcp",
                    );
                    Ok(json!({ "id": id, "first_name": first_name, "last_name": last_name, "email": email, "phone": phone }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_contact",
                "Update a contact's fields by id, scoped to this workspace's contact_tenants link.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "first_name": {"type": "string"},
                    "last_name": {"type": "string"},
                    "email": {"type": "string"},
                    "phone": {"type": "string"},
                    "business_name": {"type": "string"},
                    "website": {"type": "string"},
                    "notes": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let first_name = opt_str(&args, "first_name").map(|s| s.trim().to_string());
                    let last_name = opt_str(&args, "last_name").map(|s| s.trim().to_string());
                    let email = opt_str(&args, "email").map(|s| s.trim().to_string());
                    let phone = opt_str(&args, "phone").map(|s| s.trim().to_string());
                    let business_name = opt_str(&args, "business_name").map(|s| s.trim().to_string());
                    let website = opt_str(&args, "website").map(|s| s.trim().to_string());
                    let notes = opt_str(&args, "notes").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE contacts c SET first_name = COALESCE($2, c.first_name), \
                         last_name = COALESCE($3, c.last_name), email = COALESCE($4, c.email), \
                         phone = COALESCE($5, c.phone), business_name = COALESCE($6, c.business_name), \
                         website = COALESCE($7, c.website), notes = COALESCE($8, c.notes) \
                         WHERE c.id = $1 AND EXISTS (SELECT 1 FROM contact_tenants ct \
                             WHERE ct.contact_id = c.id AND ct.account_id = $9)",
                    )
                    .bind(id)
                    .bind(first_name)
                    .bind(last_name)
                    .bind(email)
                    .bind(phone)
                    .bind(business_name)
                    .bind(website)
                    .bind(notes)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_contact",
                "Unlink a contact from this workspace. Use hard_delete to also delete the row when no other tenant links it.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = sqlx::query(
                        "DELETE FROM contact_tenants WHERE contact_id = $1 AND account_id = $2",
                    )
                    .bind(id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    if opt_bool(&args, "hard_delete") {
                        sqlx::query(
                            "DELETE FROM contacts WHERE id = $1 AND NOT EXISTS \
                             (SELECT 1 FROM contact_tenants WHERE contact_id = $1)",
                        )
                        .bind(id)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W18 tags: list / create / update / archive ────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_tags",
                "List this workspace's contact tags with their color, newest first.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, name, color, group_id, created_at FROM tags \
                         WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "name": r.get::<String, _>("name"),
                                "color": r.get::<Option<String>, _>("color"),
                                "group_id": r.get::<Option<Uuid>, _>("group_id"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_tag",
                "Create a contact tag (name, optional color) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "color": {"type": "string"}
                },
                "required": ["name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let color = opt_str(&args, "color").map(|s| s.trim().to_string());
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO tags (id, account_id, name, color) VALUES ($1, $2, $3, $4)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(&color)
                    .execute(&pool)
                    .await
                    .map_err(|e| {
                        ToolError::Invalid(format!("tag could not be created (name taken?): {e}"))
                    })?;
                    Ok(json!({ "id": id, "name": name, "color": color }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_tag",
                "Rename a tag or change its color by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "color": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let color = opt_str(&args, "color").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE tags SET name = COALESCE($2, name), color = COALESCE($3, color), \
                         updated_at = now() WHERE id = $1 AND account_id = $4",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(color)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_tag",
                "Delete a tag by id, scoped to this workspace (contact_tags links cascade).",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = sqlx::query("DELETE FROM tags WHERE id = $1 AND account_id = $2")
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W19 knowledge_base: list / create / update / archive ───────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_kb_articles",
                "List this workspace's knowledge-base articles (title, slug, audience, publish state).",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, title, slug, audience, category, is_published, sort_order, created_at \
                         FROM knowledge_base WHERE tenant_id = $1 \
                         ORDER BY sort_order, created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "title": r.get::<String, _>("title"),
                                "slug": r.get::<String, _>("slug"),
                                "audience": r.get::<String, _>("audience"),
                                "category": r.get::<Option<String>, _>("category"),
                                "is_published": r.get::<bool, _>("is_published"),
                                "sort_order": r.get::<i32, _>("sort_order"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_kb_article",
                "Create a knowledge-base article (title, content, audience, category) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "content": {"type": "string"},
                    "audience": {"type": "string"},
                    "category": {"type": "string"},
                    "sort_order": {"type": "integer"},
                    "is_published": {"type": "boolean"}
                },
                "required": ["title"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let title = ctx.str_arg(&args, "title")?.trim().to_string();
                    let content = opt_str(&args, "content").map(|s| s.to_string());
                    let audience = opt_str(&args, "audience")
                        .unwrap_or("user")
                        .trim()
                        .to_string();
                    if audience != "admin" && audience != "user" {
                        return Err(ToolError::Invalid("audience must be 'admin' or 'user'".into()));
                    }
                    let category = opt_str(&args, "category").map(|s| s.trim().to_string());
                    let sort_order = args.get("sort_order").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(100);
                    let published = args.get("is_published").and_then(|v| v.as_bool()).unwrap_or(true);
                    let id = Uuid::new_v4();
                    let slug = slugify(&title);
                    sqlx::query(
                        "INSERT INTO knowledge_base (id, tenant_id, title, content, audience, slug, category, sort_order, is_published) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&title)
                    .bind(content)
                    .bind(&audience)
                    .bind(&slug)
                    .bind(category)
                    .bind(sort_order)
                    .bind(published)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "title": title, "slug": slug, "audience": audience, "is_published": published }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_kb_article",
                "Update a knowledge-base article's title, content, audience, category, order or publish state.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "title": {"type": "string"},
                    "content": {"type": "string"},
                    "audience": {"type": "string"},
                    "category": {"type": "string"},
                    "sort_order": {"type": "integer"},
                    "is_published": {"type": "boolean"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let title = opt_str(&args, "title").map(|s| s.trim().to_string());
                    let content = opt_str(&args, "content").map(|s| s.to_string());
                    let audience = opt_str(&args, "audience").map(|s| s.trim().to_string());
                    if let Some(a) = &audience {
                        if a != "admin" && a != "user" {
                            return Err(ToolError::Invalid("audience must be 'admin' or 'user'".into()));
                        }
                    }
                    let category = opt_str(&args, "category").map(|s| s.trim().to_string());
                    let sort_order = args.get("sort_order").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let published = args.get("is_published").and_then(|v| v.as_bool());
                    let res = sqlx::query(
                        "UPDATE knowledge_base SET title = COALESCE($2, title), \
                         content = COALESCE($3, content), audience = COALESCE($4, audience), \
                         category = COALESCE($5, category), sort_order = COALESCE($6, sort_order), \
                         is_published = COALESCE($7, is_published), updated_at = now() \
                         WHERE id = $1 AND tenant_id = $8",
                    )
                    .bind(id)
                    .bind(title)
                    .bind(content)
                    .bind(audience)
                    .bind(category)
                    .bind(sort_order)
                    .bind(published)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_kb_article",
                "Unpublish (soft) or hard-delete a knowledge-base article by id.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM knowledge_base WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE knowledge_base SET is_published = false, updated_at = now() WHERE id = $1 AND tenant_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W20 campaign_custom_fields: list / create / update / archive ───────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_custom_fields",
                "List a campaign's entry-form custom fields, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"campaign_id": {"type": "string"}},
                "required": ["campaign_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let rows = sqlx::query(
                        "SELECT ccf.id, ccf.field_key, ccf.field_label, ccf.field_type, \
                                ccf.sort_order, ccf.required, ccf.options \
                         FROM campaign_custom_fields ccf \
                         JOIN campaigns c ON c.id = ccf.campaign_id \
                         WHERE c.account_id = $1 AND ccf.campaign_id = $2 ORDER BY ccf.sort_order",
                    )
                    .bind(account)
                    .bind(campaign_id)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "field_key": r.get::<String, _>("field_key"),
                                "field_label": r.get::<String, _>("field_label"),
                                "field_type": r.get::<String, _>("field_type"),
                                "sort_order": r.get::<i32, _>("sort_order"),
                                "required": r.get::<bool, _>("required"),
                                "options": r.get::<Vec<String>, _>("options"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_custom_field",
                "Add a custom field to a campaign's entry form, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "field_key": {"type": "string"},
                    "field_label": {"type": "string"},
                    "field_type": {"type": "string"},
                    "sort_order": {"type": "integer"},
                    "required": {"type": "boolean"},
                    "options": {"type": "array", "items": {"type": "string"}}
                },
                "required": ["campaign_id", "field_key", "field_label"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT id FROM campaigns WHERE id = $1 AND account_id = $2",
                        campaign_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let field_key = ctx.str_arg(&args, "field_key")?.trim().to_string();
                    let field_label = ctx.str_arg(&args, "field_label")?.trim().to_string();
                    let field_type = opt_str(&args, "field_type").unwrap_or("text").trim().to_string();
                    let sort_order = args.get("sort_order").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(0);
                    let required = args.get("required").and_then(|v| v.as_bool()).unwrap_or(false);
                    let options = str_array(&args, "options").unwrap_or_default();
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO campaign_custom_fields (id, campaign_id, field_key, field_label, field_type, sort_order, required, options) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    )
                    .bind(id)
                    .bind(campaign_id)
                    .bind(&field_key)
                    .bind(&field_label)
                    .bind(&field_type)
                    .bind(sort_order)
                    .bind(required)
                    .bind(&options)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "field_key": field_key, "field_label": field_label, "field_type": field_type }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_custom_field",
                "Update a campaign custom field's label, type, order, required flag or options.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "field_label": {"type": "string"},
                    "field_type": {"type": "string"},
                    "sort_order": {"type": "integer"},
                    "required": {"type": "boolean"},
                    "options": {"type": "array", "items": {"type": "string"}}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let field_label = opt_str(&args, "field_label").map(|s| s.trim().to_string());
                    let field_type = opt_str(&args, "field_type").map(|s| s.trim().to_string());
                    let sort_order = args.get("sort_order").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let required = args.get("required").and_then(|v| v.as_bool());
                    let options = str_array(&args, "options");
                    let res = sqlx::query(
                        "UPDATE campaign_custom_fields ccf SET field_label = COALESCE($2, field_label), \
                         field_type = COALESCE($3, field_type), sort_order = COALESCE($4, sort_order), \
                         required = COALESCE($5, required), options = COALESCE($6, options) \
                         WHERE ccf.id = $1 AND ccf.campaign_id IN (SELECT id FROM campaigns WHERE account_id = $7)",
                    )
                    .bind(id)
                    .bind(field_label)
                    .bind(field_type)
                    .bind(sort_order)
                    .bind(required)
                    .bind(options)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_custom_field",
                "Delete a campaign custom field by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = sqlx::query(
                        "DELETE FROM campaign_custom_fields ccf WHERE ccf.id = $1 AND \
                         ccf.campaign_id IN (SELECT id FROM campaigns WHERE account_id = $2)",
                    )
                    .bind(id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W21 questions (quiz): list / create / update / archive ─────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_questions",
                "List a campaign's quiz questions, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"campaign_id": {"type": "string"}},
                "required": ["campaign_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let rows = sqlx::query(
                        "SELECT q.id, q.question_key, q.question_text, q.question_type, \
                                q.sort_order, q.correct_answer, q.score_weight, q.options, \
                                q.crm_field, q.crm_field_type \
                         FROM questions q JOIN campaigns c ON c.id = q.campaign_id \
                         WHERE c.account_id = $1 AND q.campaign_id = $2 ORDER BY q.sort_order",
                    )
                    .bind(account)
                    .bind(campaign_id)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "question_key": r.get::<String, _>("question_key"),
                                "question_text": r.get::<String, _>("question_text"),
                                "question_type": r.get::<Option<String>, _>("question_type"),
                                "sort_order": r.get::<i32, _>("sort_order"),
                                "correct_answer": r.get::<Option<String>, _>("correct_answer"),
                                "score_weight": r.get::<i32, _>("score_weight"),
                                "options": r.get::<Option<Value>, _>("options"),
                                "crm_field": r.get::<Option<String>, _>("crm_field"),
                                "crm_field_type": r.get::<Option<String>, _>("crm_field_type"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_question",
                "Add a quiz question to a campaign, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "question_key": {"type": "string"},
                    "question_text": {"type": "string"},
                    "question_type": {"type": "string"},
                    "sort_order": {"type": "integer"},
                    "correct_answer": {"type": "string"},
                    "score_weight": {"type": "integer"},
                    "options": {"type": "object"},
                    "crm_field": {"type": "string"},
                    "crm_field_type": {"type": "string"}
                },
                "required": ["campaign_id", "question_key", "question_text"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT id FROM campaigns WHERE id = $1 AND account_id = $2",
                        campaign_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let question_key = ctx.str_arg(&args, "question_key")?.trim().to_string();
                    let question_text = ctx.str_arg(&args, "question_text")?.trim().to_string();
                    let question_type = opt_str(&args, "question_type").map(|s| s.trim().to_string());
                    let sort_order = args.get("sort_order").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(0);
                    let correct_answer = opt_str(&args, "correct_answer").map(|s| s.to_string());
                    let score_weight = args.get("score_weight").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(1);
                    let options = args.get("options").cloned().unwrap_or_else(|| json!({}));
                    let crm_field = opt_str(&args, "crm_field").map(|s| s.to_string());
                    let crm_field_type = opt_str(&args, "crm_field_type").map(|s| s.to_string());
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO questions (id, campaign_id, question_key, question_text, question_type, \
                         sort_order, correct_answer, score_weight, options, crm_field, crm_field_type) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
                    )
                    .bind(id)
                    .bind(campaign_id)
                    .bind(&question_key)
                    .bind(&question_text)
                    .bind(question_type)
                    .bind(sort_order)
                    .bind(correct_answer)
                    .bind(score_weight)
                    .bind(&options)
                    .bind(crm_field)
                    .bind(crm_field_type)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "question_key": question_key, "question_text": question_text }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_question",
                "Update a quiz question's text, type, answer, order, weight or options.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "question_text": {"type": "string"},
                    "question_type": {"type": "string"},
                    "sort_order": {"type": "integer"},
                    "correct_answer": {"type": "string"},
                    "score_weight": {"type": "integer"},
                    "options": {"type": "object"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let question_text = opt_str(&args, "question_text").map(|s| s.trim().to_string());
                    let question_type = opt_str(&args, "question_type").map(|s| s.trim().to_string());
                    let sort_order = args.get("sort_order").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let correct_answer = opt_str(&args, "correct_answer").map(|s| s.to_string());
                    let score_weight = args.get("score_weight").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let options = args.get("options").cloned();
                    let res = sqlx::query(
                        "UPDATE questions q SET question_text = COALESCE($2, question_text), \
                         question_type = COALESCE($3, question_type), sort_order = COALESCE($4, sort_order), \
                         correct_answer = COALESCE($5, correct_answer), score_weight = COALESCE($6, score_weight), \
                         options = COALESCE($7, options) \
                         WHERE q.id = $1 AND q.campaign_id IN (SELECT id FROM campaigns WHERE account_id = $8)",
                    )
                    .bind(id)
                    .bind(question_text)
                    .bind(question_type)
                    .bind(sort_order)
                    .bind(correct_answer)
                    .bind(score_weight)
                    .bind(options)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_question",
                "Delete a quiz question by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = sqlx::query(
                        "DELETE FROM questions q WHERE q.id = $1 AND \
                         q.campaign_id IN (SELECT id FROM campaigns WHERE account_id = $2)",
                    )
                    .bind(id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W22 integration_targets: list / create / update / archive ──────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_integration_targets",
                "List this workspace's integration targets (webhooks). The api_key is never returned.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, portfolio_company_id, name, provider, webhook_url, events, \
                                is_active, allowed_domains, daily_limit, created_at \
                         FROM integration_targets WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "portfolio_company_id": r.get::<Option<Uuid>, _>("portfolio_company_id"),
                                "name": r.get::<String, _>("name"),
                                "provider": r.get::<String, _>("provider"),
                                "webhook_url": r.get::<String, _>("webhook_url"),
                                "events": r.get::<Vec<String>, _>("events"),
                                "is_active": r.get::<bool, _>("is_active"),
                                "allowed_domains": r.get::<Vec<String>, _>("allowed_domains"),
                                "daily_limit": r.get::<i32, _>("daily_limit"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_integration_target",
                "Create an integration target (webhook) for this workspace. The api_key is accepted but never echoed.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "webhook_url": {"type": "string"},
                    "provider": {"type": "string"},
                    "api_key": {"type": "string"},
                    "events": {"type": "array", "items": {"type": "string"}},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "daily_limit": {"type": "integer"},
                    "portfolio_company_id": {"type": "string"}
                },
                "required": ["name", "webhook_url"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let webhook_url = ctx.str_arg(&args, "webhook_url")?.trim().to_string();
                    let provider = opt_str(&args, "provider").unwrap_or("webhook").trim().to_string();
                    let api_key = opt_str(&args, "api_key").map(|s| s.to_string());
                    let events = str_array(&args, "events").unwrap_or_default();
                    let allowed_domains = str_array(&args, "allowed_domains").unwrap_or_default();
                    let daily_limit = args.get("daily_limit").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(1000);
                    let portfolio_company_id = args.get("portfolio_company_id")
                        .and_then(|v| v.as_str())
                        .and_then(|s| Uuid::parse_str(s).ok());
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO integration_targets (id, account_id, portfolio_company_id, name, provider, \
                         webhook_url, api_key, events, allowed_domains, daily_limit) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(portfolio_company_id)
                    .bind(&name)
                    .bind(&provider)
                    .bind(&webhook_url)
                    .bind(api_key)
                    .bind(&events)
                    .bind(&allowed_domains)
                    .bind(daily_limit)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "name": name, "provider": provider, "webhook_url": webhook_url }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_integration_target",
                "Update an integration target's fields by id, scoped to this workspace. The api_key is accepted but never echoed.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "webhook_url": {"type": "string"},
                    "provider": {"type": "string"},
                    "api_key": {"type": "string"},
                    "events": {"type": "array", "items": {"type": "string"}},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "daily_limit": {"type": "integer"},
                    "is_active": {"type": "boolean"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let webhook_url = opt_str(&args, "webhook_url").map(|s| s.trim().to_string());
                    let provider = opt_str(&args, "provider").map(|s| s.trim().to_string());
                    let api_key = opt_str(&args, "api_key").map(|s| s.to_string());
                    let events = str_array(&args, "events");
                    let allowed_domains = str_array(&args, "allowed_domains");
                    let daily_limit = args.get("daily_limit").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let is_active = args.get("is_active").and_then(|v| v.as_bool());
                    let res = sqlx::query(
                        "UPDATE integration_targets SET name = COALESCE($2, name), \
                         webhook_url = COALESCE($3, webhook_url), provider = COALESCE($4, provider), \
                         api_key = COALESCE($5, api_key), events = COALESCE($6, events), \
                         allowed_domains = COALESCE($7, allowed_domains), daily_limit = COALESCE($8, daily_limit), \
                         is_active = COALESCE($9, is_active), updated_at = now() \
                         WHERE id = $1 AND account_id = $10",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(webhook_url)
                    .bind(provider)
                    .bind(api_key)
                    .bind(events)
                    .bind(allowed_domains)
                    .bind(daily_limit)
                    .bind(is_active)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_integration_target",
                "Deactivate (soft) or hard-delete an integration target by id.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}, "hard_delete": {"type": "boolean"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = if opt_bool(&args, "hard_delete") {
                        sqlx::query("DELETE FROM integration_targets WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    } else {
                        sqlx::query("UPDATE integration_targets SET is_active = false, updated_at = now() WHERE id = $1 AND account_id = $2")
                            .bind(id)
                            .bind(account)
                            .execute(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    };
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W23 portfolio_companies: list / create / update / archive ──────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_portfolio_companies",
                "List this workspace's portfolio companies, newest first.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, name, slug, domain, domain_verified, email, description, created_at \
                         FROM portfolio_companies WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "name": r.get::<String, _>("name"),
                                "slug": r.get::<String, _>("slug"),
                                "domain": r.get::<Option<String>, _>("domain"),
                                "domain_verified": r.get::<bool, _>("domain_verified"),
                                "email": r.get::<String, _>("email"),
                                "description": r.get::<String, _>("description"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_portfolio_company",
                "Create a portfolio company (name, optional domain and description) for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "domain": {"type": "string"},
                    "email": {"type": "string"},
                    "description": {"type": "string"},
                    "subdomain": {"type": "string"}
                },
                "required": ["name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let domain = opt_str(&args, "domain").map(|s| s.trim().to_string());
                    let email = opt_str(&args, "email").map(|s| s.trim().to_string()).unwrap_or_default();
                    let description = opt_str(&args, "description").map(|s| s.trim().to_string()).unwrap_or_default();
                    let subdomain = opt_str(&args, "subdomain").map(|s| s.trim().to_string());
                    let id = Uuid::new_v4();
                    let slug = slugify(&name);
                    sqlx::query(
                        "INSERT INTO portfolio_companies (id, account_id, name, slug, email, description, subdomain, domain) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(&slug)
                    .bind(&email)
                    .bind(&description)
                    .bind(subdomain)
                    .bind(domain)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "name": name, "slug": slug }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_portfolio_company",
                "Update a portfolio company's name, domain, email or description by id.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "domain": {"type": "string"},
                    "email": {"type": "string"},
                    "description": {"type": "string"},
                    "subdomain": {"type": "string"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let domain = opt_str(&args, "domain").map(|s| s.trim().to_string());
                    let email = opt_str(&args, "email").map(|s| s.trim().to_string());
                    let description = opt_str(&args, "description").map(|s| s.trim().to_string());
                    let subdomain = opt_str(&args, "subdomain").map(|s| s.trim().to_string());
                    let res = sqlx::query(
                        "UPDATE portfolio_companies SET name = COALESCE($2, name), \
                         domain = COALESCE($3, domain), email = COALESCE($4, email), \
                         description = COALESCE($5, description), subdomain = COALESCE($6, subdomain), \
                         updated_at = now() WHERE id = $1 AND account_id = $7",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(domain)
                    .bind(email)
                    .bind(description)
                    .bind(subdomain)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_portfolio_company",
                "Delete a portfolio company by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = sqlx::query(
                        "DELETE FROM portfolio_companies WHERE id = $1 AND account_id = $2",
                    )
                    .bind(id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W24 surfaces: list / create / update / archive ─────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_surfaces",
                "List this workspace's surfaces (named embedding surfaces).",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = sqlx::query(
                        "SELECT id, name, config, created_at, updated_at FROM surfaces \
                         WHERE account_id = $1 ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "name": r.get::<Option<String>, _>("name"),
                                "config": r.get::<Value, _>("config"),
                                "created_at": r.get::<DateTime<Utc>, _>("created_at"),
                                "updated_at": r.get::<DateTime<Utc>, _>("updated_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_surface",
                "Create a named surface for this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "config": {"type": "object"}
                },
                "required": ["name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let config = args.get("config").cloned().unwrap_or_else(|| json!({}));
                    let id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO surfaces (id, account_id, name, config) VALUES ($1, $2, $3, $4)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(&config)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "name": name }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_surface",
                "Rename a surface or replace its config by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "name": {"type": "string"},
                    "config": {"type": "object"}
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = opt_str(&args, "name").map(|s| s.trim().to_string());
                    let config = args.get("config").cloned();
                    let res = sqlx::query(
                        "UPDATE surfaces SET name = COALESCE($2, name), config = COALESCE($3, config), \
                         updated_at = now() WHERE id = $1 AND account_id = $4",
                    )
                    .bind(id)
                    .bind(name)
                    .bind(config)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "updated": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_archive_surface",
                "Delete a surface by id, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let res = sqlx::query("DELETE FROM surfaces WHERE id = $1 AND account_id = $2")
                        .bind(id)
                        .bind(account)
                        .execute(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "archived": true }))
                })
            },
        );
    }

    // ── W25 campaign_integrations: link / unlink ───────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_link_integration",
                "Link an integration target to a campaign (both must be owned by this workspace). Idempotent.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "integration_id": {"type": "string"},
                    "trigger_events": {"type": "array", "items": {"type": "string"}}
                },
                "required": ["campaign_id", "integration_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let integration_id = ctx.uuid_arg(&args, "integration_id")?;
                    let trigger_events = str_array(&args, "trigger_events").unwrap_or_default();
                    let id = Uuid::new_v4();
                    let res = sqlx::query(
                        "INSERT INTO campaign_integrations (id, campaign_id, integration_id, trigger_events, enabled) \
                         SELECT $1, $2, $3, $4, true \
                         WHERE EXISTS (SELECT 1 FROM campaigns c WHERE c.id = $2 AND c.account_id = $5) \
                           AND EXISTS (SELECT 1 FROM integration_targets it WHERE it.id = $3 AND it.account_id = $5) \
                         ON CONFLICT (campaign_id, integration_id) \
                         DO UPDATE SET enabled = true, trigger_events = EXCLUDED.trigger_events, updated_at = now()",
                    )
                    .bind(id)
                    .bind(campaign_id)
                    .bind(integration_id)
                    .bind(&trigger_events)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "campaign_id": campaign_id, "integration_id": integration_id, "linked": true }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_unlink_integration",
                "Unlink an integration target from a campaign, scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "integration_id": {"type": "string"}
                },
                "required": ["campaign_id", "integration_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let integration_id = ctx.uuid_arg(&args, "integration_id")?;
                    let res = sqlx::query(
                        "DELETE FROM campaign_integrations ci \
                         WHERE ci.campaign_id = $1 AND ci.integration_id = $2 \
                           AND EXISTS (SELECT 1 FROM campaigns c WHERE c.id = $1 AND c.account_id = $3) \
                           AND EXISTS (SELECT 1 FROM integration_targets it WHERE it.id = $2 AND it.account_id = $3)",
                    )
                    .bind(campaign_id)
                    .bind(integration_id)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "campaign_id": campaign_id, "integration_id": integration_id, "unlinked": true }))
                })
            },
        );
    }

    // ── S1 loyalty reward status (approve / deny) ──────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_reward_status",
                "Approve or deny a pending loyalty reward redemption, scoped to this workspace's program.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "status": {"type": "string"}
                },
                "required": ["id", "status"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let status = ctx.str_arg(&args, "status")?.trim().to_string();
                    if status != "approved" && status != "denied" {
                        return Err(ToolError::Invalid("status must be 'approved' or 'denied'".into()));
                    }
                    let owned = scoped_owned(
                        &pool,
                        "SELECT lre.id FROM loyalty_rewards_earned lre \
                         JOIN loyalty_reward_tiers lrt ON lrt.id = lre.tier_id \
                         JOIN loyalty_programs lp ON lp.id = lrt.program_id \
                         LEFT JOIN campaigns c ON c.id = lp.campaign_id \
                         WHERE lre.id = $1 AND (lp.account_id = $2 OR c.account_id = $2)",
                        id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let current: Option<String> =
                        sqlx::query_scalar("SELECT status FROM loyalty_rewards_earned WHERE id = $1")
                            .bind(id)
                            .fetch_optional(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if current.as_deref() != Some("pending") {
                        return Err(ToolError::Invalid(format!(
                            "reward is already {}",
                            current.unwrap_or_else(|| "settled".into())
                        )));
                    }
                    sqlx::query(
                        "UPDATE loyalty_rewards_earned SET status = $2, approved_by = $3, fulfilled_at = now() WHERE id = $1",
                    )
                    .bind(id)
                    .bind(&status)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "id": id, "status": status }))
                })
            },
        );
    }

    // ── S2 support-ticket message ──────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_add_ticket_message",
                "Add a message to a support ticket (author is this workspace's account).",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "ticket_id": {"type": "string"},
                    "body": {"type": "string"},
                    "is_internal": {"type": "boolean"}
                },
                "required": ["ticket_id", "body"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ticket_id = ctx.uuid_arg(&args, "ticket_id")?;
                    let body = ctx.str_arg(&args, "body")?.trim().to_string();
                    let is_internal = args.get("is_internal").and_then(|v| v.as_bool()).unwrap_or(false);
                    let id = Uuid::new_v4();
                    let res = sqlx::query(
                        "INSERT INTO support_ticket_messages (id, ticket_id, author_id, body, is_internal) \
                         SELECT $1, $2, $3, $4, $5 \
                         WHERE EXISTS (SELECT 1 FROM support_tickets WHERE id = $2 AND tenant_id = $3)",
                    )
                    .bind(id)
                    .bind(ticket_id)
                    .bind(account)
                    .bind(&body)
                    .bind(is_internal)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if res.rows_affected() == 0 {
                        return Err(ToolError::NotFound);
                    }
                    Ok(json!({ "id": id, "ticket_id": ticket_id }))
                })
            },
        );
    }

    // ── S3 member QR regenerate ────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_regenerate_member_qr",
                "Regenerate a loyalty member's QR code (e.g. if compromised), scoped to this workspace's program.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"member_id": {"type": "string"}},
                "required": ["member_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let member_id = ctx.uuid_arg(&args, "member_id")?;
                    let owned = scoped_owned(
                        &pool,
                        "SELECT lm.id FROM loyalty_members lm \
                         JOIN loyalty_programs lp ON lp.id = lm.program_id \
                         WHERE lm.id = $1 AND (lp.account_id = $2 \
                             OR EXISTS (SELECT 1 FROM campaigns c WHERE c.id = lp.campaign_id AND c.account_id = $2) \
                             OR EXISTS (SELECT 1 FROM campaigns fwd WHERE fwd.loyalty_program_id = lp.id AND fwd.account_id = $2))",
                        member_id,
                        account,
                    )
                    .await?;
                    if !owned {
                        return Err(ToolError::NotFound);
                    }
                    let suffix = &Uuid::new_v4().simple().to_string()[..8];
                    let qr_code = format!("{}-{}", member_id.simple().to_string().split_at(8).0, suffix);
                    sqlx::query(
                        "UPDATE loyalty_members SET qr_code = $1, qr_code_generated_at = now() WHERE id = $2",
                    )
                    .bind(&qr_code)
                    .bind(member_id)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "member_id": member_id, "qr_code": qr_code, "regenerated": true }))
                })
            },
        );
    }

    // ── S4 raffle draw / redraw ────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_draw_raffle_winner",
                "Draw (or, with redraw=true, redraw) a raffle campaign's winner, scoped to this workspace. Requires entries.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign_id": {"type": "string"},
                    "redraw": {"type": "boolean"}
                },
                "required": ["campaign_id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    use rand::Rng;
                    let account = account_id(&ctx)?;
                    let campaign_id = ctx.uuid_arg(&args, "campaign_id")?;
                    let ctype: Option<String> = sqlx::query_scalar(
                        "SELECT type FROM campaigns WHERE id = $1 AND account_id = $2",
                    )
                    .bind(campaign_id)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let ctype = ctype.ok_or(ToolError::NotFound)?;
                    if ctype != "raffle" {
                        return Err(ToolError::Invalid("campaign is not a raffle".into()));
                    }
                    let redraw = opt_bool(&args, "redraw");
                    if !redraw
                        && crate::db::raffles::has_existing_draw(&pool, &campaign_id)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    {
                        return Err(ToolError::Invalid("raffle already drawn — use redraw".into()));
                    }
                    let mut entry_ids = crate::db::raffles::get_entries_for_draw(&pool, &campaign_id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    if redraw {
                        let current_winner: Option<Uuid> = sqlx::query_scalar(
                            "SELECT id FROM entries WHERE campaign_id = $1 AND outcome = 'winner' LIMIT 1",
                        )
                        .bind(campaign_id)
                        .fetch_optional(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                        if let Some(w) = current_winner {
                            entry_ids.retain(|id| *id != w);
                        }
                    }
                    if entry_ids.is_empty() {
                        return Err(ToolError::Invalid("no entries to draw from".into()));
                    }
                    let seed: u64 = rand::thread_rng().gen();
                    let entry_strings: Vec<String> = entry_ids.iter().map(|id| id.to_string()).collect();
                    let winner_id = crate::mechanics::raffle_draw::seeded_fisher_yates(&entry_strings, seed)
                        .ok_or_else(|| ToolError::Unavailable("no winner found".into()))?;
                    let winner_uuid = Uuid::parse_str(&winner_id)
                        .map_err(|_| ToolError::Unavailable("invalid winner id".into()))?;
                    crate::db::raffles::record_draw(&pool, &campaign_id, &winner_uuid, seed)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "winner_entry_id": winner_id, "seed": seed, "total_entries": entry_ids.len() }))
                })
            },
        );
    }

    // ── S5 campaign clone ──────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_clone_campaign",
                "Clone an existing campaign (name '… (Copy)', fresh slug and tag namespace, custom fields deep-copied), scoped to this workspace.",
            )
            .schema(json!({
                "type": "object",
                "properties": {"slug": {"type": "string"}},
                "required": ["slug"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let slug = ctx.str_arg(&args, "slug")?.trim().to_string();
                    let row = sqlx::query(
                        "SELECT id, name, type, config, tag_namespace, outcome_tags, delivery_method, \
                                delivery_config, loyalty_program_id, loyalty_points_per_play, auto_enroll_loyalty \
                         FROM campaigns WHERE slug = $1 AND account_id = $2",
                    )
                    .bind(&slug)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let original_id: Uuid = row.get("id");
                    let name: String = row.get("name");
                    let ctype: String = row.get("type");
                    let config: Value = row.get("config");
                    let tag_namespace: String = row.get("tag_namespace");
                    let outcome_tags: Value = row.get("outcome_tags");
                    let delivery_method: String = row.get("delivery_method");
                    let delivery_config: Value = row.get("delivery_config");
                    let loyalty_program_id: Option<Uuid> = row.get("loyalty_program_id");
                    let loyalty_points_per_play: i32 = row.get("loyalty_points_per_play");
                    let auto_enroll_loyalty: bool = row.get("auto_enroll_loyalty");

                    crate::features::enforce_feature_limit(
                        &pool,
                        &account.to_string(),
                        "max_campaigns",
                        "Campaigns",
                    )
                    .await
                    .map_err(|e| ToolError::Invalid(e.to_string()))?;

                    let new_name = format!("{} (Copy)", name);
                    let new_slug = crate::db::campaigns::generate_clone_slug(&name);
                    let new_namespace =
                        crate::db::campaigns::clone_tag_namespace(&pool, &account, &tag_namespace)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let new_id = Uuid::new_v4();
                    sqlx::query(
                        "INSERT INTO campaigns (id, account_id, name, slug, path, type, status, config, \
                         tag_namespace, outcome_tags, delivery_method, delivery_config, loyalty_program_id, loyalty_points_per_play, \
                         auto_enroll_loyalty) \
                         VALUES ($1, $2, $3, $4, $5, $6, 'draft', $7, $8, $9, $10, $11, $12, $13, $14)",
                    )
                    .bind(new_id)
                    .bind(account)
                    .bind(&new_name)
                    .bind(&new_slug)
                    .bind(&new_slug)
                    .bind(&ctype)
                    .bind(&config)
                    .bind(&new_namespace)
                    .bind(&outcome_tags)
                    .bind(&delivery_method)
                    .bind(&delivery_config)
                    .bind(loyalty_program_id)
                    .bind(loyalty_points_per_play)
                    .bind(auto_enroll_loyalty)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;

                    // Deep-copy the source's entry-form fields; a failure here is non-fatal.
                    let _ = sqlx::query(
                        "INSERT INTO campaign_custom_fields \
                         (id, campaign_id, field_key, field_label, field_type, sort_order, required, options) \
                         SELECT gen_random_uuid(), $1, field_key, field_label, field_type, sort_order, required, options \
                         FROM campaign_custom_fields WHERE campaign_id = $2",
                    )
                    .bind(new_id)
                    .bind(original_id)
                    .execute(&pool)
                    .await;

                    Ok(json!({ "id": new_id, "name": new_name, "slug": new_slug }))
                })
            },
        );
    }

    // ── The growth tools (kanban t_9fb638ee, David's 2026-12-02 items 1 and 3) ────────────────
    // The abuse flags, the standings and the badge rules were reachable only from the console
    // before these tools. Every one resolves the campaign through `account_id(&ctx)` first, so a
    // foreign id answers `not_found` exactly like a missing one.
    //
    // The LADDER tools are gone (ARCHITECTURE 4.14, kanban t_0399df92): the referral ladder is the
    // commission schedule and the credit ledger is money, so `incentiveswift_get_referral_ladder`
    // and `incentiveswift_set_referral_ladder` were removed rather than left as a key door onto a
    // route the HTTP API now refuses (403). Clearing an abuse FLAG unlocks a payout, so
    // `incentiveswift_clear_referral_fraud` went with them; an operator clears it signed in.

    // incentiveswift_list_referral_fraud ─────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_referral_fraud",
                "List referral rewards that were REFUSED in one campaign, with the reason (same person, same address, or too many in an hour), the address, the friend and whether an operator has cleared the row. Clearing never pays the points.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string" },
                    "limit": { "type": "number" }
                },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let limit = ctx.limit(args.get("limit"), 50, 100);
                    let cid: Uuid = sqlx::query_scalar(
                        "SELECT id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let rows = sqlx::query(
                        "SELECT reason, detail, ip, referee_email, status, created_at, \
                                cleared_at, cleared_by, cleared_via, clear_note \
                         FROM referral_fraud_flags WHERE campaign_id = $1 \
                         ORDER BY created_at DESC LIMIT $2",
                    )
                    .bind(cid)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            let reason = r.get::<String, _>("reason");
                            json!({
                                "reason": reason,
                                "reason_label": crate::referral_engine::reason_label(&reason),
                                "detail": r.get::<String, _>("detail"),
                                "ip": r.get::<Option<String>, _>("ip"),
                                "referee_email": r.get::<Option<String>, _>("referee_email"),
                                "status": r.get::<String, _>("status"),
                                "cleared_by": r.get::<Option<String>, _>("cleared_by"),
                                "cleared_via": r.get::<Option<String>, _>("cleared_via"),
                                "clear_note": r.get::<Option<String>, _>("clear_note"),
                                "at": r.get::<DateTime<Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // incentiveswift_get_leaderboard ─────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_leaderboard",
                "Real standings for one campaign: the members with points, ranked by balance, with their lifetime points and badge count. A member appears only after points have actually landed.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string" },
                    "limit": { "type": "number" }
                },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let limit = ctx.limit(args.get("limit"), 10, 100);
                    let cid: Uuid = sqlx::query_scalar(
                        "SELECT id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let standings = crate::referral_engine::leaderboard(&pool, cid, limit)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({ "count": standings.len(), "standings": standings }))
                })
            },
        );
    }

    // incentiveswift_list_badges ─────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_badges",
                "List the badge RULES in one campaign (points, referrals, checkins or streak, with a threshold) and how many members each has been awarded to. Badges are awarded by the rule, never tagged on by hand.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let cid: Uuid = sqlx::query_scalar(
                        "SELECT id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let _ = crate::referral_engine::ensure_default_badges(&pool, account, cid).await;
                    let rows = sqlx::query(
                        "SELECT b.name, b.key, b.description, b.rule_kind, b.threshold, b.color, \
                                (SELECT COUNT(*) FROM member_badges mb WHERE mb.badge_id = b.id) AS awarded \
                         FROM loyalty_badges b \
                         WHERE b.account_id = $1 AND b.is_active = true \
                           AND (b.campaign_id = $2 OR b.campaign_id IS NULL) \
                         ORDER BY b.threshold, b.name",
                    )
                    .bind(account)
                    .bind(cid)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "name": r.get::<String, _>("name"),
                                "key": r.get::<String, _>("key"),
                                "description": r.get::<String, _>("description"),
                                "rule_kind": r.get::<String, _>("rule_kind"),
                                "threshold": r.get::<i32, _>("threshold"),
                                "color": r.get::<String, _>("color"),
                                "awarded": r.get::<i64, _>("awarded"),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "count": items.len(),
                        "items": items,
                        "rule_kinds": crate::referral_engine::RULE_KINDS,
                    }))
                })
            },
        );
    }

    // ── VIP levels, member standing, badge rules, abuse clearing, white-label embeds ──────────
    // (kanban t_9fb638ee, David's 2026-12-02 items 1–4.) The console has these controls; a
    // customer's own key could not reach any of them. Every tool scopes the campaign by
    // `account_id(&ctx)` first.

    // incentiveswift_get_vip_tiers ───────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_vip_tiers",
                "List the VIP levels a member can stand on in one campaign, with the multiplier each level applies to every point earned and how many members are on it. This is the ladder the check-in engine actually uses, not a description of one. `campaign` takes the id or the slug.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let row: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
                        "SELECT id, loyalty_program_id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (cid, _forward_program) = row.ok_or(ToolError::NotFound)?;
                    // Same three-pointer resolution the console route uses — a programme created by
                    // the console's "+ Add Program" carries no forward column, so reading only
                    // `campaigns.loyalty_program_id` answered "no programme linked" for a workspace
                    // that plainly had one (unit parity with GET /campaigns/:slug/vip-tiers).
                    let program = crate::referral_engine::load_campaign(&pool, cid)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                        .loyalty_program_id;
                    let Some(program_id) = program else {
                        return Ok(json!({
                            "campaign_id": cid,
                            "enabled": false,
                            "tiers": [],
                            "guide": "A VIP level multiplies every point a member earns. This campaign has no loyalty programme linked, so no member stands on a level yet."
                        }));
                    };
                    let enabled: bool = sqlx::query_scalar(
                        "SELECT COALESCE(tiers_enabled, false) FROM loyalty_programs WHERE id = $1 AND account_id = $2",
                    )
                    .bind(program_id)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .unwrap_or(false);
                    let rows = sqlx::query(
                        "SELECT t.name, t.min_points, t.multiplier::float8 AS multiplier, \
                                COALESCE(t.perks, '[]'::jsonb) AS perks, \
                                (SELECT COUNT(*) FROM loyalty_members lm WHERE lm.program_id = t.loyalty_program_id AND lm.tier_id = t.id) AS members \
                           FROM loyalty_tiers t WHERE t.loyalty_program_id = $1 ORDER BY t.min_points",
                    )
                    .bind(program_id)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let tiers: Vec<Value> = rows.iter().map(|r| json!({
                        "name": r.get::<String, _>("name"),
                        "min_points": r.get::<i64, _>("min_points"),
                        "multiplier": r.get::<f64, _>("multiplier"),
                        "perks": r.get::<Value, _>("perks"),
                        "members": r.get::<i64, _>("members"),
                    })).collect();
                    // Each member's own rung, both sides — the same pair the console shows.
                    let member_rows = sqlx::query(
                        "SELECT lm.id::text AS id, \
                                COALESCE(NULLIF(BTRIM(CONCAT_WS(' ', c.first_name, c.last_name)), ''), c.email, 'Member') AS member, \
                                lm.points_balance, st.name AS stored_tier, eng.name AS engine_tier \
                           FROM loyalty_members lm \
                           JOIN contacts c ON c.id = lm.contact_id \
                           LEFT JOIN loyalty_tiers st ON st.id = lm.tier_id \
                           LEFT JOIN LATERAL ( \
                                SELECT t2.name FROM loyalty_tiers t2 \
                                 WHERE t2.loyalty_program_id = lm.program_id AND t2.min_points <= lm.points_balance \
                                 ORDER BY t2.min_points DESC LIMIT 1) eng ON true \
                          WHERE lm.program_id = $1 ORDER BY lm.points_balance DESC, member LIMIT 200",
                    )
                    .bind(program_id)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let members: Vec<Value> = member_rows.iter().map(|r| {
                        let stored: Option<String> = r.get("stored_tier");
                        let engine: Option<String> = if enabled { r.get("engine_tier") } else { None };
                        json!({
                            "id": r.get::<String, _>("id"),
                            "member": r.get::<String, _>("member"),
                            "points": r.get::<i32, _>("points_balance"),
                            "stored_tier": stored,
                            "engine_tier": engine,
                            "matches_engine": enabled && stored == engine,
                        })
                    }).collect();
                    Ok(json!({
                        "campaign_id": cid,
                        "enabled": enabled,
                        "tiers": tiers,
                        "members": members,
                        "guide": "A VIP level multiplies every point a member earns: the multiplier is applied to each check-in award, and the streak bonus is paid on top. Each member's stored level and the level their balance resolves to must agree — same rule."
                    }))
                })
            },
        );
    }

    // incentiveswift_get_member_standing ─────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_member_standing",
                "One member's real standing in a campaign: points, lifetime points, VIP level and the multiplier applied to what they earn, consecutive-day streak, check-ins, badges earned, and the next level with the points it needs. `member` takes the contact id or the member's email address.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string" },
                    "member": { "type": "string" }
                },
                "required": ["campaign", "member"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let member = ctx.str_arg(&args, "member")?.trim().to_string();
                    let row: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
                        "SELECT id, loyalty_program_id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (cid, program) = row.ok_or(ToolError::NotFound)?;
                    let standing = sqlx::query(
                        "SELECT cpb.contact_id, cpb.points_balance, cpb.lifetime_points, \
                                COALESCE(lm.current_streak, 0) AS streak, \
                                (SELECT COUNT(*) FROM loyalty_checkins lc WHERE lc.member_id = lm.id) AS checkins, \
                                t.name AS tier_name, t.multiplier::float8 AS multiplier, \
                                lm.tier_id \
                           FROM campaign_points_balance cpb \
                           LEFT JOIN contacts c ON c.id = cpb.contact_id \
                           LEFT JOIN loyalty_members lm ON lm.contact_id = cpb.contact_id AND lm.program_id = $3 \
                           LEFT JOIN loyalty_tiers t ON t.id = lm.tier_id \
                          WHERE cpb.campaign_id = $1 AND (cpb.contact_id::text = $2 OR lower(COALESCE(c.email, '')) = lower($2)) \
                          LIMIT 1",
                    )
                    .bind(cid)
                    .bind(&member)
                    .bind(program)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let contact_id: Uuid = standing.get("contact_id");
                    let points: i32 = standing.get("points_balance");
                    let badges: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM member_badges mb WHERE mb.contact_id = $1 AND (mb.campaign_id = $2 OR mb.campaign_id IS NULL)",
                    )
                    .bind(contact_id)
                    .bind(cid)
                    .fetch_one(&pool)
                    .await
                    .unwrap_or(0);
                    let next = if let Some(program_id) = program {
                        sqlx::query(
                            "SELECT name, min_points, multiplier::float8 AS multiplier FROM loyalty_tiers \
                              WHERE loyalty_program_id = $1 AND min_points > $2 ORDER BY min_points LIMIT 1",
                        )
                        .bind(program_id)
                        .bind(points)
                        .fetch_optional(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                        .map(|r| json!({
                            "name": r.get::<String, _>("name"),
                            "needs_points": r.get::<i64, _>("min_points"),
                            "points_away": r.get::<i64, _>("min_points") - points as i64,
                            "multiplier": r.get::<f64, _>("multiplier"),
                        }))
                    } else {
                        None
                    };
                    let tier_name: Option<String> = standing.get("tier_name");
                    let multiplier: Option<f64> = standing.get("multiplier");
                    Ok(json!({
                        "campaign_id": cid,
                        "contact_id": contact_id,
                        "points": points,
                        "lifetime_points": standing.get::<i32, _>("lifetime_points"),
                        "vip_level": tier_name,
                        "multiplier": multiplier.unwrap_or(1.0),
                        "streak_days": standing.get::<i32, _>("streak"),
                        "checkins": standing.get::<i64, _>("checkins"),
                        "badges": badges,
                        "next_level": next,
                        "guide": "A member on a VIP level earns that level's multiplier on every check-in; a streak bonus is paid on top for consecutive days."
                    }))
                })
            },
        );
    }

    // incentiveswift_create_badge ────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_badge",
                "Create a badge RULE on a campaign: when a member's points, lifetime points, joined-friend count, check-in count or streak reaches the threshold, the badge is awarded by the engine. Never a manual tag. rule_kind is one of points, lifetime_points, referrals, checkins, streak.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string" },
                    "key": { "type": "string" },
                    "name": { "type": "string" },
                    "rule_kind": { "type": "string" },
                    "threshold": { "type": "number" },
                    "description": { "type": "string" },
                    "color": { "type": "string" }
                },
                "required": ["campaign", "key", "name", "rule_kind", "threshold"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let key = ctx.str_arg(&args, "key")?.trim().to_string();
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    let rule_kind = ctx.str_arg(&args, "rule_kind")?.trim().to_string();
                    let threshold = args
                        .get("threshold")
                        .and_then(Value::as_i64)
                        .ok_or_else(|| ToolError::Invalid("threshold is required".into()))?;
                    let description = args
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let color = args
                        .get("color")
                        .and_then(Value::as_str)
                        .unwrap_or("#4f46e5")
                        .trim()
                        .to_string();
                    if key.is_empty() || key.len() > 64
                        || !key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                    {
                        return Err(ToolError::Invalid(
                            "key must be 1-64 characters of a-z, 0-9 or _".into(),
                        ));
                    }
                    if name.is_empty() || name.chars().count() > 60 {
                        return Err(ToolError::Invalid("name must be 1-60 characters".into()));
                    }
                    if !crate::referral_engine::RULE_KINDS.contains(&rule_kind.as_str()) {
                        return Err(ToolError::Invalid(format!(
                            "rule_kind must be one of {}",
                            crate::referral_engine::RULE_KINDS.join(", ")
                        )));
                    }
                    if !(1..=1_000_000).contains(&threshold) {
                        return Err(ToolError::Invalid(
                            "threshold must be between 1 and 1000000".into(),
                        ));
                    }
                    let cid: Uuid = sqlx::query_scalar(
                        "SELECT id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let id = Uuid::new_v4();
                    let res = sqlx::query(
                        "INSERT INTO loyalty_badges \
                         (id, account_id, campaign_id, key, name, description, rule_kind, threshold, color) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(cid)
                    .bind(&key)
                    .bind(&name)
                    .bind(&description)
                    .bind(&rule_kind)
                    .bind(threshold as i32)
                    .bind(&color)
                    .execute(&pool)
                    .await;
                    if let Err(e) = res {
                        if e.to_string().contains("loyalty_badges_scope_key") {
                            return Err(ToolError::Invalid(
                                "a badge with that key already exists on this campaign".into(),
                            ));
                        }
                        return Err(ToolError::Unavailable(e.to_string()));
                    }
                    Ok(json!({
                        "id": id,
                        "campaign_id": cid,
                        "key": key,
                        "rule": format!("{rule_kind} >= {threshold}"),
                        "message": "Badge created. It is awarded by its rule from now on."
                    }))
                })
            },
        );
    }

    // incentiveswift_delete_badge ────────────────────────────────────────────
    // The console's Delete asks for the same thing this tool does: RETIRE the definition. Awards
    // already held stay on the member's record — a badge is history, not a permission — so this is
    // deliberately not a DELETE that would rewrite what members earned.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_delete_badge",
                "Retire a badge RULE on a campaign (by id or key). No member is untagged: awards already earned stay on the member's record, and no new award is given from this rule afterwards.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string" },
                    "badge": { "type": "string", "description": "The badge id (uuid) or its key." }
                },
                "required": ["campaign", "badge"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let badge = ctx.str_arg(&args, "badge")?.trim().to_string();
                    if badge.is_empty() {
                        return Err(ToolError::Invalid("badge is required".into()));
                    }
                    let cid: Uuid = sqlx::query_scalar(
                        "SELECT id FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let retired = sqlx::query_scalar::<_, String>(
                        "UPDATE loyalty_badges SET is_active = false, updated_at = now() \
                         WHERE account_id = $1 AND is_active = true \
                           AND (campaign_id = $2 OR campaign_id IS NULL) \
                           AND (id::text = $3 OR key = $3) \
                         RETURNING key",
                    )
                    .bind(account)
                    .bind(cid)
                    .bind(&badge)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    Ok(json!({
                        "campaign_id": cid,
                        "key": retired,
                        "message": "Badge retired. Members who already earned it keep it."
                    }))
                })
            },
        );
    }

    // incentiveswift_get_widget_snippet ──────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_widget_snippet",
                "The paste-able white-label embeds for one campaign, built from the workspace's OWN brand: the standings leaderboard (one script tag) and the play page. The snippet names the customer, never this software — no vendor string appears in it or in the markup it produces.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let row: Option<(Uuid, String, String, String, String)> = sqlx::query_as(
                        "SELECT id, name, slug, type, path FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (cid, name, slug, ctype, cpath) = row.ok_or(ToolError::NotFound)?;
                    let page_path = crate::campaign_paths::public_path(&ctype, &cpath);
                    let brand = crate::branding::load(&pool, account).await;
                    let brand_name = brand
                        .as_ref()
                        .map(|b| b.brand_name.trim().to_string())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| name.clone());
                    let color = brand
                        .as_ref()
                        .map(|b| b.effective_color().to_string())
                        .unwrap_or_else(|| crate::branding::DEFAULT_BRAND_COLOR.to_string());
                    let logo = brand.as_ref().map(|b| b.logo_url.clone()).unwrap_or_default();
                    let origin = "https://app.incentiveswift.com";
                    Ok(json!({
                        "campaign_id": cid,
                        "brand": {
                            "name": brand_name,
                            "color": color,
                            "logo_url": logo,
                            "configured": brand.is_some(),
                        },
                        "snippets": {
                            "standings": format!("<!-- {brand_name} leaderboard -->\n<script src=\"{origin}/api/v1/widget/leaderboard/{slug}\" async></script>"),
                            "play": format!("<!-- {brand_name} -->\n<iframe src=\"{origin}{page_path}\" width=\"100%\" height=\"600\" frameborder=\"0\" style=\"border:none;border-radius:12px\" allow=\"geolocation\"></iframe>"),
                        },
                        "guide": "The widget carries YOUR name, logo and colour, and no software brand of ours. Set the name, logo and colour on the Settings screen."
                    }))
                })
            },
        );
    }
    // incentiveswift_get_quiz_versions ─────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_quiz_versions",
                "Versioned quiz definitions for one campaign: the working draft's step count, the latest published version number, and the version history with each version's checksum. A published version can never be edited — editing means publishing the next one.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let row: Option<(Uuid, String)> = sqlx::query_as(
                        "SELECT id, name FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (cid, name) = row.ok_or(ToolError::NotFound)?;
                    let steps: Option<i32> = sqlx::query_scalar(
                        "SELECT COALESCE(jsonb_object_length(v.schema->'steps'),0)
                           FROM quizzes q JOIN quiz_versions v ON v.quiz_id = q.id
                          WHERE q.campaign_id = $1 AND v.published_at IS NULL
                          ORDER BY v.version_number DESC LIMIT 1",
                    )
                    .bind(cid)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let rows = sqlx::query(
                        "SELECT v.id, v.version_number AS version_no, v.body_hash AS checksum,
                                v.published_at
                           FROM quiz_versions v JOIN quizzes q ON q.id = v.quiz_id
                          WHERE q.campaign_id = $1 AND q.tenant_id = $2
                            AND v.published_at IS NOT NULL
                          ORDER BY v.version_number DESC",
                    )
                    .bind(cid)
                    .bind(account)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let versions: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            json!({
                                "version_id": r.get::<Uuid, _>("id"),
                                "version_no": r.get::<i32, _>("version_no"),
                                "checksum": r.get::<String, _>("checksum"),
                                "published_at": r.get::<DateTime<Utc>, _>("published_at"),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "campaign": name,
                        "draft_steps": steps.unwrap_or(0),
                        "latest_version_no": versions.first().and_then(|v| v.get("version_no")).cloned(),
                        "versions": versions,
                        "guide": "Publish from the Quiz versions screen (or publish_quiz_version). The player reads the published version, never the draft."
                    }))
                })
            },
        );
    }

    // incentiveswift_get_quiz_version ──────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_quiz_version",
                "The exact frozen JSON of one published quiz version, with its checksum recomputed so 'what was published is what a reader gets' is checkable. Omit version_id for the latest published version.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string" },
                    "version_id": { "type": "string" }
                },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let wanted = args
                        .get("version_id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let row: Option<(Uuid, String)> = sqlx::query_as(
                        "SELECT id, name FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (cid, name) = row.ok_or(ToolError::NotFound)?;
                    let version = sqlx::query(
                        "SELECT v.id, v.version_number AS version_no, v.schema AS document,
                                v.body_hash AS checksum, v.published_at
                           FROM quiz_versions v JOIN quizzes q ON q.id = v.quiz_id
                          WHERE q.campaign_id = $1 AND q.tenant_id = $3
                            AND v.published_at IS NOT NULL
                            AND ($2::text IS NULL OR v.id::text = $2)
                          ORDER BY v.version_number DESC LIMIT 1",
                    )
                    .bind(cid)
                    .bind(&wanted)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    .ok_or(ToolError::NotFound)?;
                    let document: Value = version.get("document");
                    let stored: String = version.get("checksum");
                    let now = crate::quiz_defs::checksum_public(&document);
                    Ok(json!({
                        "campaign": name,
                        "version_id": version.get::<Uuid, _>("id"),
                        "version_no": version.get::<i32, _>("version_no"),
                        "published_at": version.get::<DateTime<Utc>, _>("published_at"),
                        "checksum": stored,
                        "checksum_now": now,
                        "unchanged": stored == now,
                        "document": document,
                    }))
                })
            },
        );
    }

    // incentiveswift_publish_quiz_version ─────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_publish_quiz_version",
                "Freeze a campaign's working quiz draft as the next immutable version. Refuses when the draft is empty, invalid, or identical to the latest published version. A published version can never be edited afterwards.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let row: Option<(Uuid, String, String)> = sqlx::query_as(
                        "SELECT id, name, slug FROM campaigns WHERE account_id = $1 AND (id::text = $2 OR slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (cid, name, slug) = row.ok_or(ToolError::NotFound)?;
                    // ONE publish path: the same function the HTTP door calls, so an MCP publish can
                    // never produce a row the console could not have produced.
                    let p = crate::quiz_defs::publish_for_campaign(&pool, cid, None)
                        .await
                        .map_err(|e| ToolError::Invalid(e.to_string()))?;
                    Ok(json!({
                        "published": true,
                        "campaign": name,
                        "campaign_slug": slug,
                        "version_id": p.version_id,
                        "version_no": p.version_number,
                        "checksum": p.checksum,
                    }))
                })
            },
        );
    }
    // incentiveswift_get_quiz_delivery ─────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_quiz_delivery",
                "Where a campaign's finished quizzes are sent, which fields are mapped, and the state of the most recent sends (including the last error). Read-only: sending is configured on the Quiz builder's Send-to-CRM tab, and a visitor's submit always returns before delivery is attempted.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.trim().to_string();
                    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
                        "SELECT c.id, q.id, c.name FROM campaigns c JOIN quizzes q ON q.campaign_id = c.id
                          WHERE c.account_id = $1 AND (c.id::text = $2 OR c.slug = $2)",
                    )
                    .bind(account)
                    .bind(&ident)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (_cid, quiz_id, name) = row.ok_or(ToolError::NotFound)?;
                    let cfg: Option<(String, Option<String>, serde_json::Value)> = sqlx::query_as(
                        "SELECT destination, destination_url, crm_mapping FROM quiz_integrations WHERE quiz_id = $1",
                    )
                    .bind(quiz_id)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let (destination, url, legacy_mapping) = cfg
                        .unwrap_or(("off".into(), None, json!({})));
                    // The mapping is versioned WITH the questions (draft schema); the legacy
                    // per-quiz column answers only when the draft carries no mapping key.
                    let mapping = crate::quiz_defs::draft_crm_mapping(&pool, quiz_id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?
                        .unwrap_or(legacy_mapping);
                    let jobs: Vec<(String, String, i32, Option<String>, chrono::DateTime<chrono::Utc>)> =
                        sqlx::query_as(
                            "SELECT j.status, j.kind, j.attempts, j.last_error, j.created_at
                               FROM quiz_delivery_jobs j
                               JOIN quiz_sessions s ON s.id = j.session_id
                               JOIN quiz_versions v ON v.id = s.quiz_version_id
                              WHERE v.quiz_id = $1 ORDER BY j.created_at DESC LIMIT 10",
                        )
                        .bind(quiz_id)
                        .fetch_all(&pool)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "campaign": name,
                        "destination": destination,
                        "destination_url": url,
                        "mapped_fields": mapping.as_object().map(|m| m.len()).unwrap_or(0),
                        "deliveries": jobs.into_iter().map(|(status, kind, attempts, last_error, created_at)| json!({
                            "status": status,
                            "kind": kind,
                            "attempts": attempts,
                            "last_error": last_error,
                            "created_at": created_at,
                        })).collect::<Vec<_>>(),
                        "guide": "Sending is off unless a destination is chosen. A failed send is retried five times (1m, 5m, 30m, 2h, 6h) and then left visible rather than dropped.",
                    }))
                })
            },
        );
    }

    // ── Reward bank (kanban t_bdb1eb18): define a reward ONCE, deliver it everywhere ──────────
    // David's model: a reward is defined once per workspace in a bank — name, value, stock and HOW
    // it is delivered — and every campaign refers to it by `reward_id`. Delivery is implemented and
    // tested ONCE per reward, never per campaign, so editing a campaign cannot break delivery.
    // These tools read and edit that bank; the ONE outbox worker (src/rewards/delivery.rs) sends.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_rewards",
                "The account REWARD BANK: every reward defined once for this account (every workspace inside the account shares it), with its value, how it is delivered (email / claim_link / webhook / none / marketing_boost), stock and whether it needs approval. Campaigns and points tiers refer to these by id, so a reward is wired once and reused everywhere.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let limit = ctx.limit(args.get("limit"), 50, 200);
                    let rows = sqlx::query(
                        "SELECT r.id, r.name, r.kind, r.value_cents, r.delivery_kind,
                                r.delivery_integration_id, it.name AS integration_name,
                                r.inventory_cap, r.inventory_used, r.auto_deliver, r.is_active,
                                r.created_at
                           FROM rewards r
                           LEFT JOIN integration_targets it ON it.id = r.delivery_integration_id
                          WHERE r.account_id = $1
                          ORDER BY r.is_active DESC, lower(r.name)
                          LIMIT $2",
                    )
                    .bind(account)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            let cents: i32 = r.get("value_cents");
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "name": r.get::<String, _>("name"),
                                "kind": r.get::<String, _>("kind"),
                                "value_cents": cents,
                                "value_label": crate::rewards::money(cents),
                                "delivery_kind": r.get::<String, _>("delivery_kind"),
                                "delivery_integration_id": r.get::<Option<Uuid>, _>("delivery_integration_id"),
                                "integration_name": r.get::<Option<String>, _>("integration_name"),
                                "inventory_cap": r.get::<Option<i32>, _>("inventory_cap"),
                                "inventory_used": r.get::<i32, _>("inventory_used"),
                                "auto_deliver": r.get::<bool, _>("auto_deliver"),
                                "is_active": r.get::<bool, _>("is_active"),
                                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    let threshold: i32 = sqlx::query_scalar(
                        "SELECT reward_approval_threshold_cents FROM workspaces WHERE id = $1",
                    )
                    .bind(workspace)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "account_id": account,
                        "workspace_id": workspace,
                        "count": items.len(),
                        "approval_threshold_cents": threshold,
                        "approval_sentence": crate::rewards::threshold_sentence(threshold),
                        "items": items,
                        "guide": "A reward is wired once here; campaigns and points tiers point at it by id. Changing a campaign never changes how a reward is delivered.",
                    }))
                })
            },
        );
    }
    {
        // Loyalty points redemption: which bank rewards are redeemable for points, at what price.
        // Read-only, and it calls the SAME server function as the member-facing REST list
        // (`crate::rewards::points_redeemable`) — no second SQL layer (gate 3, kanban t_0c713ce1).
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_points_rewards",
                "The workspace's rewards that a loyalty member can redeem with points: each reward's name, value, points price and remaining stock. A reward with no points price never appears here — it is not redeemable for points.",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let (workspace, rewards) = crate::rewards::points_redeemable(&pool, account)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rewards
                        .iter()
                        .map(|r| {
                            json!({
                                "id": r.id,
                                "name": r.name,
                                "kind": r.kind,
                                "value_cents": r.value_cents,
                                "value_label": crate::rewards::money(r.value_cents),
                                "points_price": r.points_price,
                                "inventory_cap": r.inventory_cap,
                                "inventory_used": r.inventory_used,
                                "sold_out": r.inventory_cap.map(|cap| r.inventory_used >= cap).unwrap_or(false),
                                "image_url": r.has_image.then(|| crate::rewards::terms::image_url(r.id)),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "workspace_id": workspace,
                        "count": items.len(),
                        "items": items,
                        "guide": "A member spends points_price points to redeem each reward; the price is set on the reward in the console, and a reward without a price is not redeemable for points. Stock is respected — inventory_used can never exceed inventory_cap.",
                    }))
                })
            },
        );
    }
    {
        // Marketing Boost reward delivery connection (read-only): whether the account is wired,
        // the sender and the business number — never the key.
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_marketing_boost_status",
                "The account's reward delivery connection (Dining Advantage dining vouchers, RedeemVacations hotel savings cards): whether it is configured (a key is stored), the constant sender id, the account's business number, and whether the account is a portfolio account (reward delivery is portfolio-only). Never returns the API key.",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let is_portfolio: bool =
                        sqlx::query_scalar("SELECT is_portfolio FROM accounts WHERE id = $1")
                            .bind(account)
                            .fetch_optional(&pool)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?
                            .unwrap_or(false);
                    let (sender, business_number) = match sqlx::query(
                        "SELECT sender, business_number FROM marketing_boost_config WHERE account_id = $1",
                    )
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?
                    {
                        Some(r) => (
                            r.get::<String, _>("sender"),
                            r.get::<String, _>("business_number"),
                        ),
                        None => (
                            crate::rewards::marketing_boost::SENDER.to_string(),
                            crate::rewards::marketing_boost::DEFAULT_BUSINESS_NUMBER.to_string(),
                        ),
                    };
                    // A key is "configured" when a non-empty ciphertext row exists — the plaintext
                    // is never read, let alone returned.
                    let key_set: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM provider_keys WHERE account_id = $1 \
                         AND provider = 'marketing_boost' AND is_active = true AND btrim(api_key) <> '')",
                    )
                    .bind(account)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "configured": key_set,
                        "is_portfolio": is_portfolio,
                        "sender": sender,
                        "business_number": business_number,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_create_reward",
                "Define a reward ONCE in this account's reward bank (every workspace in the account can use it). kind is certificate, coupon, points or custom. delivery_kind is email, claim_link, webhook, none or marketing_boost; claim_link and webhook need delivery_integration_id (see incentiveswift_list_rewards destinations via the console Integrations page), and marketing_boost is portfolio-accounts only (hotel cards and dining vouchers sent by email). inventory_cap limits stock across every campaign that uses it (omit for unlimited). auto_deliver=false always asks the owner before sending.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "kind": { "type": "string" },
                    "value_cents": { "type": "integer" },
                    "delivery_kind": { "type": "string" },
                    "delivery_integration_id": { "type": "string" },
                    "inventory_cap": { "type": "integer" },
                    "auto_deliver": { "type": "boolean" }
                },
                "required": ["name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "name")?.trim().to_string();
                    if name.is_empty() {
                        return Err(ToolError::Invalid("Give the reward a name.".into()));
                    }
                    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("certificate");
                    if !["certificate", "coupon", "points", "custom"].contains(&kind) {
                        return Err(ToolError::Invalid(
                            "kind must be certificate, coupon, points or custom".into(),
                        ));
                    }
                    let delivery_kind = args.get("delivery_kind").and_then(|v| v.as_str()).unwrap_or("none");
                    if !["email", "claim_link", "webhook", "none", "marketing_boost"].contains(&delivery_kind) {
                        return Err(ToolError::Invalid(
                            "delivery_kind must be email, claim_link, webhook, none or marketing_boost".into(),
                        ));
                    }
                    let integration: Option<Uuid> = match args.get("delivery_integration_id").and_then(|v| v.as_str()) {
                        Some(s) if !s.trim().is_empty() => Some(
                            Uuid::parse_str(s.trim())
                                .map_err(|_| ToolError::Invalid("delivery_integration_id must be a uuid".into()))?,
                        ),
                        _ => None,
                    };
                    if matches!(delivery_kind, "claim_link" | "webhook") && integration.is_none() {
                        return Err(ToolError::Invalid(
                            "Pick the integration this reward is delivered through — the bank calls it once per win.".into(),
                        ));
                    }
                    let cents = args.get("value_cents").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as i32;
                    let cap = args.get("inventory_cap").and_then(|v| v.as_i64()).map(|v| v.max(0) as i32);
                    let auto = args.get("auto_deliver").and_then(|v| v.as_bool()).unwrap_or(true);
                    let id: Uuid = sqlx::query_scalar(
                        "INSERT INTO rewards (tenant_id, account_id, name, kind, value_cents,
                             delivery_kind, delivery_integration_id, inventory_cap, auto_deliver)
                         VALUES ($1,$1,$2,$3,$4,$5,$6,$7,$8) RETURNING id",
                    )
                    .bind(account)
                    .bind(&name)
                    .bind(kind)
                    .bind(cents)
                    .bind(delivery_kind)
                    .bind(integration)
                    .bind(cap)
                    .bind(auto)
                    .fetch_one(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "status": "created",
                        "id": id,
                        "name": name,
                        "delivery_kind": delivery_kind,
                        "value_label": crate::rewards::money(cents),
                        "next": "Point a campaign segment or points tier at this id, then press Test delivery on the Rewards screen.",
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_update_reward",
                "Edit a reward in the bank. Only the fields you send change; every campaign that refers to this reward follows automatically, because the campaign does not own the delivery.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "value_cents": { "type": "integer" },
                    "delivery_kind": { "type": "string" },
                    "delivery_integration_id": { "type": "string" },
                    "inventory_cap": { "type": "integer" },
                    "auto_deliver": { "type": "boolean" },
                    "is_active": { "type": "boolean" }
                },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let name = args.get("name").and_then(|v| v.as_str()).map(|s| s.trim().to_string());
                    let cents = args.get("value_cents").and_then(|v| v.as_i64()).map(|v| v.max(0) as i32);
                    let kind = args.get("delivery_kind").and_then(|v| v.as_str());
                    if let Some(k) = kind {
                        if !["email", "claim_link", "webhook", "none", "marketing_boost"].contains(&k) {
                            return Err(ToolError::Invalid(
                                "delivery_kind must be email, claim_link, webhook, none or marketing_boost".into(),
                            ));
                        }
                    }
                    let integration: Option<Option<Uuid>> = match args.get("delivery_integration_id") {
                        Some(v) => match v.as_str() {
                            Some(s) if !s.trim().is_empty() => Some(Some(
                                Uuid::parse_str(s.trim())
                                    .map_err(|_| ToolError::Invalid("delivery_integration_id must be a uuid".into()))?,
                            )),
                            _ => Some(None),
                        },
                        None => None,
                    };
                    let cap: Option<Option<i32>> = match args.get("inventory_cap") {
                        Some(v) => match v.as_i64() {
                            Some(n) => Some(Some(n.max(0) as i32)),
                            None => Some(None),
                        },
                        None => None,
                    };
                    let auto = args.get("auto_deliver").and_then(|v| v.as_bool());
                    let active = args.get("is_active").and_then(|v| v.as_bool());
                    let updated: Option<Uuid> = sqlx::query_scalar(
                        "UPDATE rewards SET
                             name = COALESCE($3, name),
                             value_cents = COALESCE($4, value_cents),
                             delivery_kind = COALESCE($5, delivery_kind),
                             delivery_integration_id = CASE WHEN $6 THEN $7 ELSE delivery_integration_id END,
                             inventory_cap = CASE WHEN $8 THEN $9 ELSE inventory_cap END,
                             auto_deliver = COALESCE($10, auto_deliver),
                             is_active = COALESCE($11, is_active),
                             updated_at = now()
                         WHERE id = $1 AND account_id = $2
                         RETURNING id",
                    )
                    .bind(id)
                    .bind(account)
                    .bind(&name)
                    .bind(cents)
                    .bind(kind)
                    .bind(integration.is_some())
                    .bind(integration.flatten())
                    .bind(cap.is_some())
                    .bind(cap.flatten())
                    .bind(auto)
                    .bind(active)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let Some(updated) = updated else {
                        return Err(ToolError::NotFound);
                    };
                    Ok(json!({ "status": "saved", "id": updated }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_reward_deliveries",
                "The reward outbox: every reward win with its status — awaiting_approval, queued, sent, failed, suppressed, denied or out_of_stock — the code, the claim link the provider returned and the last error. This is also the Pending approvals list.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let status = args.get("status").and_then(|v| v.as_str()).map(|s| s.to_string());
                    let rows = sqlx::query(
                        "SELECT d.id, r.name AS reward_name, d.status, d.value_cents, d.code,
                                d.recipient_email, d.claim_url, d.attempts, d.last_error, d.sent_at,
                                d.created_at, d.requires_approval, c.name AS campaign_name
                           FROM reward_deliveries d
                           JOIN rewards r ON r.id = d.reward_id
                           LEFT JOIN campaigns c ON c.id = d.campaign_id
                          WHERE d.workspace_id = $1 AND d.tenant_id = $2
                            AND ($3::text IS NULL OR d.status = $3)
                          ORDER BY d.created_at DESC
                          LIMIT $4",
                    )
                    .bind(workspace)
                    .bind(account)
                    .bind(&status)
                    .bind(limit)
                    .fetch_all(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows
                        .iter()
                        .map(|r| {
                            let cents: i32 = r.get("value_cents");
                            json!({
                                "id": r.get::<Uuid, _>("id"),
                                "reward_name": r.get::<String, _>("reward_name"),
                                "campaign_name": r.get::<Option<String>, _>("campaign_name"),
                                "status": r.get::<String, _>("status"),
                                "value_label": crate::rewards::money(cents),
                                "code": r.get::<String, _>("code"),
                                "recipient_email": r.get::<Option<String>, _>("recipient_email"),
                                "claim_url": r.get::<Option<String>, _>("claim_url"),
                                "requires_approval": r.get::<bool, _>("requires_approval"),
                                "attempts": r.get::<i32, _>("attempts"),
                                "last_error": r.get::<Option<String>, _>("last_error"),
                                "sent_at": r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("sent_at"),
                                "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                            })
                        })
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_approve_reward_delivery",
                "Approve a reward that is waiting for the owner (status awaiting_approval). This flips the SAME outbox job to queued; the one worker then sends it exactly once — approval never creates a second send.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let id = ctx.uuid_arg(&args, "id")?;
                    let flipped: Option<Uuid> = sqlx::query_scalar(
                        "UPDATE reward_deliveries SET status = 'queued', approved_at = now(),
                             approved_by = $3, updated_at = now()
                         WHERE id = $1 AND workspace_id = $2 AND tenant_id = $4
                           AND status = 'awaiting_approval' RETURNING id",
                    )
                    .bind(id)
                    .bind(workspace)
                    .bind(&ctx.caller.subject)
                    .bind(account)
                    .fetch_optional(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let Some(id) = flipped else {
                        return Err(ToolError::Invalid(
                            "That reward is not waiting for approval anymore.".into(),
                        ));
                    };
                    Ok(json!({ "status": "queued", "id": id }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_reward_threshold",
                "Set this workspace's reward approval threshold in cents. 0 sends every reward instantly; above 0, a reward worth MORE than the threshold waits for the owner's approval. A single reward can still force approval with auto_deliver=false.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "threshold_cents": { "type": "integer" } },
                "required": ["threshold_cents"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let workspace = crate::subdomains::default_workspace(&pool, account)
                        .await
                        .map_err(tool_err)?
                        .ok_or_else(|| ToolError::Invalid(crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into()))?;
                    let threshold = args
                        .get("threshold_cents")
                        .and_then(|v| v.as_i64())
                        .ok_or_else(|| ToolError::Invalid("threshold_cents is required".into()))?;
                    if threshold < 0 {
                        return Err(ToolError::Invalid(
                            "A threshold cannot be negative — use 0 to send every reward instantly.".into(),
                        ));
                    }
                    sqlx::query(
                        "UPDATE workspaces SET reward_approval_threshold_cents = $2, updated_at = now()
                         WHERE id = $1 AND tenant_id = $3",
                    )
                    .bind(workspace)
                    .bind(threshold as i32)
                    .bind(account)
                    .execute(&pool)
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "threshold_cents": threshold,
                        "sentence": crate::rewards::threshold_sentence(threshold as i32),
                    }))
                })
            },
        );
    }

    {
        // Award a bank reward by hand over MCP (kanban t_c526161a). It calls the SAME shared
        // server function the console's `POST /api/v1/rewards/:id/award` calls
        // (`rewards::award::award_to_contact`) — one atomic outbox, one stock count, one approval
        // threshold, one duplicate refusal. There is no second insert path here.
        let state = state.clone();
        reg = reg.with_fn(
            spec_with_schema(
                "incentiveswift_award_reward",
                "Give a reward from the account's reward bank to one person by hand. Name the recipient with `email`, `contact_id` or `entry_id` (a contest entry pays its own contact and is paid ONCE per reward). Goes through the SAME delivery outbox every campaign win uses — same stock count, same approval threshold, same Recent deliveries row — and returns the delivery status, code and a sentence. A second award to the same entry is refused with the code already sent.",
                json!({
                    "type": "object",
                    "properties": {
                        "reward_id": { "type": "string", "description": "the reward's id in the reward bank (uuid)" },
                        "email": { "type": "string", "description": "recipient email address (a new address creates the contact)" },
                        "contact_id": { "type": "string", "description": "recipient contact id (uuid)" },
                        "entry_id": { "type": "string", "description": "a contest entry id (uuid) — pays that entry's own contact, once per reward" },
                        "campaign_id": { "type": "string", "description": "optional campaign the reward is for (uuid)" },
                        "workspace_id": { "type": "string", "description": "optional workspace to record the delivery in (uuid; default: the account's default workspace)" }
                    },
                    "required": ["reward_id"],
                    "additionalProperties": false
                }),
            ),
            move |ctx, args| {
                let state = state.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let reward_id = ctx.uuid_arg(&args, "reward_id")?;
                    let workspace_id = match opt_uuid_arg(&args, "workspace_id")? {
                        Some(id) => {
                            let owned: Option<Uuid> = sqlx::query_scalar(
                                "SELECT id FROM workspaces WHERE id = $1 AND tenant_id = $2",
                            )
                            .bind(id)
                            .bind(account)
                            .fetch_optional(&state.db)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                            owned.ok_or(ToolError::NotFound)?
                        }
                        None => crate::subdomains::default_workspace(&state.db, account)
                            .await
                            .map_err(tool_err)?
                            .ok_or_else(|| {
                                ToolError::Invalid(
                                    crate::subdomains::ADDRESS_REQUIRED_SENTENCE.into(),
                                )
                            })?,
                    };
                    let req = crate::rewards::award::AwardRequest {
                        contact_id: opt_uuid_arg(&args, "contact_id")?,
                        email: opt_str(&args, "email").map(str::to_string),
                        campaign_id: opt_uuid_arg(&args, "campaign_id")?,
                        entry_id: opt_uuid_arg(&args, "entry_id")?,
                    };
                    if req.email.is_none() && req.contact_id.is_none() && req.entry_id.is_none() {
                        return Err(ToolError::Invalid(
                            "name a recipient: `email`, `contact_id` or `entry_id`".into(),
                        ));
                    }
                    // Provenance names the credential that awarded it — the same `awarded_by`
                    // stamp the console door writes with the operator's email.
                    let awarded_by = ctx.caller.subject.clone();
                    crate::rewards::award::award_to_contact(
                        &state,
                        account,
                        workspace_id,
                        reward_id,
                        &req,
                        Some(awarded_by.as_str()),
                    )
                    .await
                    .map_err(tool_err)
                })
            },
        );
    }

    // ── the action -> reward engine, to the MCP door (kanban t_4b1f7cf2) ──────────────────────
    // Each tool calls the SAME read the console serves (crate::db::engine::*), so the console and
    // the door can never disagree about what a campaign holds.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_campaign_actions",
                "The ways a participant can earn points on one campaign: each action's type (verified_purchase, quiz_completion, page_visit, webhook_event, daily_streak), label, points, how many times one person may do it, the wait between attempts, and how many completions were paid or are held for review. This is the generic action->reward model, not the play mechanic.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string", "description": "campaign id or slug" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let rows = crate::db::engine::actions(&pool, campaign.id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows.iter().map(|r| r.to_json()).collect();
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "count": items.len(),
                        "items": items,
                        "action_types": crate::actions::ACTION_TYPES,
                        "guide": "A completion is written once per person and action (a database unique key refuses the second write), so a retry or a repeated webhook cannot pay twice."
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_reward_tiers",
                "The reward tiers on one campaign: the points each threshold needs, the reward the winner sees, how it is delivered (coupon_pool, static_code or manual), how many codes the pool holds, how many are still free and how many claims each tier has taken. pool_free = 0 on a coupon_pool tier means new winners are held for the owner instead of being handed nothing.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string", "description": "campaign id or slug" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let rows = crate::db::engine::tiers(&pool, campaign.id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows.iter().map(|r| r.to_json()).collect();
                    let dry: Vec<&str> = items
                        .iter()
                        .filter(|t| {
                            t["delivery"] == json!("coupon_pool") && t["pool_free"] == json!(0)
                        })
                        .filter_map(|t| t["name"].as_str())
                        .collect();
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "count": items.len(),
                        "items": items,
                        "pools_exhausted": dry,
                        "guide": "A code leaves the pool exactly once — two winners at the same moment get two different codes. Refill a tier by pasting more codes in the console."
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_reward_claims",
                "Who reached a reward threshold on one campaign, newest first: the tier, the claim status, the code that left the pool and the contact it went to. Capped at 100 by default.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string", "description": "campaign id or slug" },
                    "limit": { "type": "integer", "description": "1-200, default 50" }
                },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let limit = ctx.limit(args.get("limit"), 50, 200);
                    let rows = crate::db::engine::claims(&pool, campaign.id, limit)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows.iter().map(|r| r.to_json()).collect();
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "count": items.len(),
                        "items": items,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_abuse_events",
                "The abuse checks' own record on one campaign: each event's rule (velocity per IP or email domain, duplicate contact, self-referral), the evidence it fired on (a short hash prefix, never a raw address), and the contact it concerns. A self-referral is held as pending_review instead of being paid.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string", "description": "campaign id or slug" },
                    "limit": { "type": "integer", "description": "1-200, default 50" }
                },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let limit = ctx.limit(args.get("limit"), 50, 200);
                    let rows = crate::db::engine::abuse_events(&pool, campaign.id, limit)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows.iter().map(|r| r.to_json()).collect();
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "count": items.len(),
                        "items": items,
                        "guide": "Deciding a held completion (approve or reject) is a signed-in console action, deliberately not exposed to a key."
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_embed_snippet",
                "The SIGNED embed snippet for one campaign: the iframe to paste on the customer's own site, the signed URL inside it and when it expires. An unsigned /play page is not this — this link carries a signature, and the page refuses to render without a valid one (30 days).",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string", "description": "campaign id or slug" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    // ONE builder, the same one the console's Embed button calls.
                    let snippet = crate::embed::campaign_snippet(&pool, campaign.id)
                        .await
                        .map_err(tool_err)?;
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": snippet.campaign_slug, "name": snippet.campaign_name },
                        "url": snippet.url,
                        "iframe": snippet.iframe,
                        "token": snippet.token,
                        "expires_in_seconds": snippet.expires_in_seconds,
                        "note": "Signed and good for 30 days; regenerate before it lapses. The page runs on the workspace's own address, never the platform domain.",
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_campaign_gate",
                "Whether one campaign asks visitors to confirm they are human (Cloudflare Turnstile) before a completion is accepted, and whether the platform has the key configured to honour that gate. A campaign that asks for the human check while the platform has no key refuses completions with an operator sentence instead of quietly opening the door.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string", "description": "campaign id or slug" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let required = crate::captcha::required_for(&campaign.config);
                    let configured = crate::captcha::site_key().is_some();
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "captcha_required": required,
                        "platform_configured": configured,
                        "refusal_sentence": if required && !configured {
                            Some("This campaign asks visitors to confirm they are human, but the site has no verification key configured yet. Ask the workspace owner to finish the setup.")
                        } else {
                            None
                        },
                        "guide": "Turn the human check on per campaign in the console; the key belongs to the platform, not the workspace, so a tenant cannot invent one."
                    }))
                })
            },
        );
    }

    // ── gallery_results + set_gallery: the judged-contest MCP door ────────────
    // A judged contest is `campaign_gallery_settings` + `campaign_gallery_votes`. The REST console
    // arm is PUT /campaigns/{slug}/gallery and GET /campaigns/{slug}/gallery/results; these two
    // tools call the SAME `campaign_gallery::settings` / `standings` / `set_settings` functions,
    // so the door and the console can never disagree.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_gallery_results",
                "A campaign's judged-contest gallery: whether voting is open, the per-person vote cap, and the ranked tally (entry, entrant first name, votes). The ONE server function the REST gallery/results handler calls too, so the two surfaces can never disagree.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "campaign": { "type": "string", "description": "campaign id or slug" } },
                "required": ["campaign"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let (enabled, per_voter) =
                        crate::campaign_gallery::settings(&pool, campaign.id)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let rows = crate::campaign_gallery::standings(&pool, campaign.id)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let participation =
                        crate::campaign_participation::settings(&pool, campaign.id, account)
                            .await
                            .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "enabled": enabled,
                        "votes_per_voter": per_voter,
                        "participation_reward": participation.to_json(),
                        "results": rows,
                    }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_gallery",
                "Open or close a campaign's judged-contest gallery and set how many votes each person gets (0 = unlimited). Also sets the automatic participation reward: the switch, the reward each entrant gets (omit to use the reward bank's lowest-value active reward) and the per-contest cap on how many entrants are paid (omit for no cap, 0 to pause). The ONE server function the REST gallery PUT handler calls too.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "campaign": { "type": "string", "description": "campaign id or slug" },
                    "enabled": { "type": "boolean" },
                    "votes_per_voter": { "type": "integer", "description": "0 = unlimited" },
                    "participation_reward_enabled": { "type": "boolean", "description": "ON = every entrant who gives a name + email is sent the assigned reward once per contest" },
                    "participation_reward_id": { "type": ["string", "null"], "description": "reward id from this account's Reward Bank, or null for the bank default" },
                    "participation_reward_cap": { "type": ["integer", "null"], "description": "how many entrants this contest pays, or null for no cap (0 pauses)" }
                },
                "required": ["campaign", "enabled"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let ident = ctx.str_arg(&args, "campaign")?.to_string();
                    let campaign = campaign_ref(&pool, account, &ident).await?;
                    let enabled = args
                        .get("enabled")
                        .and_then(|v| v.as_bool())
                        .ok_or_else(|| ToolError::Invalid("enabled must be a boolean".into()))?;
                    let per_voter = args
                        .get("votes_per_voter")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1);
                    crate::campaign_gallery::set_settings(
                        &pool,
                        campaign.id,
                        enabled,
                        per_voter as i32,
                    )
                    .await
                    .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    // Participation reward args are optional: a caller that sends none keeps the
                    // contest's current participation settings untouched.
                    if args.get("participation_reward_enabled").is_some()
                        || args.get("participation_reward_id").is_some()
                        || args.get("participation_reward_cap").is_some()
                    {
                        let current =
                            crate::campaign_participation::settings(&pool, campaign.id, account)
                                .await
                                .map_err(tool_err)?;
                        let part_enabled = args
                            .get("participation_reward_enabled")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(current.enabled);
                        let part_reward_id = match args.get("participation_reward_id") {
                            None => current.reward_id,
                            Some(Value::Null) => None,
                            Some(v) => Some(
                                v.as_str()
                                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                                    .ok_or_else(|| {
                                        ToolError::Invalid(
                                            "participation_reward_id must be a reward id or null"
                                                .into(),
                                        )
                                    })?,
                            ),
                        };
                        let part_cap = match args.get("participation_reward_cap") {
                            None => current.cap,
                            Some(Value::Null) => None,
                            Some(v) => Some(v.as_i64().map(|n| n as i32).ok_or_else(|| {
                                ToolError::Invalid(
                                    "participation_reward_cap must be an integer or null".into(),
                                )
                            })?),
                        };
                        crate::campaign_participation::set_participation(
                            &pool,
                            campaign.id,
                            account,
                            part_enabled,
                            part_reward_id,
                            part_cap,
                        )
                        .await
                        .map_err(tool_err)?;
                    }
                    let participation =
                        crate::campaign_participation::settings(&pool, campaign.id, account)
                            .await
                            .map_err(tool_err)?;
                    Ok(json!({
                        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
                        "enabled": enabled,
                        "votes_per_voter": per_voter,
                        "participation_reward": participation.to_json(),
                        "saved": true,
                    }))
                })
            },
        );
    }

    // ── list_tablets: the kiosk door (kanban t_3afd8d6a) ────────────────────────────────────────
    // Read-only: every tablet this account enrolled, with the campaign it shows and when it was
    // last seen. Calls the SAME function the Tablets screen uses, so the door and the console can
    // never disagree. A revoked tablet is gone from both.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_tablets",
                "Every tablet this account has enrolled for in-store kiosk mode: its name, the campaign it is showing, its pairing status, how many plays it took today and in total, and when it was last seen and last played. A revoked (disconnected) tablet is omitted.",
            ),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let limit = ctx.limit(args.get("limit"), 25, 200);
                    let account = account_id(&ctx)?;
                    let rows = crate::kiosk::list_devices_for_account(&pool, account)
                        .await
                        .map_err(|e| ToolError::Unavailable(e.to_string()))?;
                    let items: Vec<Value> = rows.into_iter().take(limit as usize).collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }
    // ── The account-level LIBRARY BANKS (kanban t_86868d36, David 2026-12-15) ───────────────────
    // Five doors over the SAME functions the library screen and the REST routes call
    // (`crate::library::list_bank` / `save_item` / `delete_item`, and the sender identity pair), so
    // the console and an integration can never see a different library.
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_list_library",
                "List one account-level library bank: questions (reusable quiz questions with their scoring), media (reward art, logos, banners), messages (reward messages, email subjects, SMS wording), destinations (named URLs) or legal (the account's legal defaults, one per reward type). Stored once for the whole account and picked wherever needed.",
            )
            .schema(json!({
                "type": "object",
                "properties": { "bank": { "type": "string", "enum": crate::library::BANKS } },
                "required": ["bank"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let bank = ctx.str_arg(&args, "bank")?;
                    crate::library::list_bank(
                        &pool,
                        account,
                        bank,
                        crate::r2_storage::shared(),
                    )
                    .await
                    .map_err(tool_err)
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_save_library_item",
                "Add or edit ONE item in an account-level library bank. 'bank' names the bank (questions | media | messages | destinations | legal). Without an 'id' the item is created; with an 'id' only the fields sent are changed. questions: label, question_text, question_type (single|multi|text), options [{label, points, tags}]. media: name, kind (reward_art|logo|banner|general), alt_text — the image bytes are uploaded on the console. messages: name, kind (reward_message|email_subject|email_body|sms|general), subject, body. destinations: name, kind (url|redirect|claim|review|booking), url, notes. legal: doc_key (vacation_incentive|dining_voucher|hotel_savings_card), plus any of title, short_block, fee_line, fee_amount, full_terms, acknowledgement, requires_acknowledgement.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "bank": { "type": "string", "enum": crate::library::BANKS },
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "label": { "type": "string" },
                    "question_text": { "type": "string" },
                    "question_type": { "type": "string", "enum": crate::library::QUESTION_TYPES },
                    "options": { "type": "array", "items": { "type": "object" } },
                    "kind": { "type": "string" },
                    "alt_text": { "type": "string" },
                    "subject": { "type": "string" },
                    "body": { "type": "string" },
                    "url": { "type": "string" },
                    "notes": { "type": "string" },
                    "doc_key": { "type": "string", "enum": crate::library::LEGAL_KEYS },
                    "title": { "type": "string" },
                    "ack_line": { "type": "string" }
                },
                "required": ["bank"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let bank = ctx.str_arg(&args, "bank")?;
                    let item = crate::library::save_item(&pool, account, bank, &args)
                        .await
                        .map_err(tool_err)?;
                    Ok(json!({ "status": "ok", "bank": bank, "item": item }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_delete_library_item",
                "Remove ONE item from an account-level library bank (questions | media | messages | destinations), by its id. Legal documents are edited in place one per doc kind and are not deleted. A quiz or reward that already picked an item keeps its own copy.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "bank": { "type": "string", "enum": crate::library::BANKS },
                    "id": { "type": "string" }
                },
                "required": ["bank", "id"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let bank = ctx.str_arg(&args, "bank")?;
                    let raw_id = ctx.str_arg(&args, "id")?;
                    let id = Uuid::parse_str(raw_id)
                        .map_err(|_| ToolError::Invalid("id must be a uuid".into()))?;
                    let removed = crate::library::delete_item(
                        &pool,
                        account,
                        bank,
                        id,
                        crate::r2_storage::shared(),
                    )
                    .await
                    .map_err(tool_err)?;
                    Ok(json!({ "status": "ok", "removed": removed }))
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_sender_identity",
                "The account's sender identity: the company name, colour and logo every email and certificate carries (the same email-branding document the Settings screen edits).",
            ),
            move |ctx, _args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    crate::library::sender_identity_value(&pool, account)
                        .await
                        .map_err(tool_err)
                })
            },
        );
    }
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_sender_identity",
                "Set the account's sender identity — the company name (and optional hex colour) every email and certificate carries. The logo is uploaded on the console's Sender identity screen and is preserved by this call.",
            )
            .schema(json!({
                "type": "object",
                "properties": {
                    "brand_name": { "type": "string" },
                    "brand_color": { "type": "string" }
                },
                "required": ["brand_name"],
                "additionalProperties": false
            })),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_id(&ctx)?;
                    let name = ctx.str_arg(&args, "brand_name")?;
                    let color = opt_str(&args, "brand_color").unwrap_or("");
                    crate::library::set_sender_identity(&pool, account, name, color)
                        .await
                        .map_err(tool_err)
                })
            },
        );
    }
    reg = crate::consent_mcp::register(reg, &state);
    reg
}

// ─────────────────────────────────────────────────────────────────────────────
// Door construction + the axum handler
// ─────────────────────────────────────────────────────────────────────────────

/// Build the door against a live state. Fails closed: a bad registry or config refuses startup.
///
/// The door takes the whole [`AppState`] (kanban t_c526161a): a tool that awards a reward must
/// call the SAME shared server function the console's REST door calls, and that function needs the
/// pool AND the shared HTTP client (`delivery::issue` → `claim_and_send`). The state therefore
/// cannot hold the door — `main.rs` builds the state first, then the door, then the router.
pub fn build_door(state: AppState) -> Result<Door, mcp_door::transport::DoorError> {
    let rt = crate::delivery::coreswift_external::SyncRuntime::new(
        state.db.clone(),
        std::sync::Arc::clone(&state.config),
        state.http_client.clone(),
    );
    let resolver_pool = state.db.clone();
    Door::builder(
        DOOR_NAME,
        env!("CARGO_PKG_VERSION"),
        registry(state, rt),
        Arc::new(ApiKeyResolver {
            pool: resolver_pool,
        }),
    )
    .audit(AUDIT_PATH)
    .page_size(TOOLS_PAGE_SIZE)
    .instructions(
        "Read and write access to your IncentiveSwift data: campaigns, participants, loyalty, points, \
         offers, messages and tickets. Scoped to the account that owns the API key. Consent: check \
         whether contact is allowed before emailing or texting someone \
         (incentiveswift_check_contact_permission), record opt-outs \
         (incentiveswift_record_opt_out) and consent proof (incentiveswift_record_consent_proof), \
         and read a member's permission summary and timeline. Administrator tools lift a \
         suppression, export a member, hold, request and approve an erasure.",
    )
    .build()
}

/// The `/mcp` route handler. The door itself is the credential boundary for this path (it answers
/// 401 with the JSON-RPC unauthorized code), so it is mounted as a PUBLIC route. The router hands
/// it the door built at boot from the state — never a field inside `AppState`, which the door's
/// own tools hold (see `AppState`'s doc).
pub async fn handle(door: std::sync::Arc<Door>, headers: HeaderMap, body: Bytes) -> Response {
    door.dispatch(&headers, &body).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;

    /// The whole inventory must arrive in ONE `tools/list` page at the size the door is built with.
    /// A door that paginates its own tools hides the tail from every client that does not follow
    /// `nextCursor` — the transport default of 50 spilled the tail onto pages 2 and 3, so a
    /// one-page reading called those tools "declared but never served" (t_1e521dc1). This fails
    /// the build the moment the inventory outgrows `TOOLS_PAGE_SIZE`.
    #[tokio::test]
    async fn one_page_lists_every_tool() {
        // The registry only clones the pool into each tool's closure — nothing connects during
        // construction or pagination. A lazy pool with a well-formed URL is enough, but
        // `connect_lazy` still needs a Tokio runtime to exist.
        let pool = PgPoolOptions::new()
            .connect_lazy("postgresql://incentiveswift@localhost/incentiveswift")
            .expect("lazy pool");
        let config = std::sync::Arc::new(crate::config::AppConfig {
            database_url: String::new(),
            migration_database_url: String::new(),
            redis_url: String::new(),
            host: String::new(),
            port: 0,
            aes_encryption_key: String::new(),
            db_min_connections: 1,
            jwt_secret: String::new(),
            db_max_connections: 1,
            internal_sync_key: String::new(),
            coreswift_url: String::new(),
            funnelswift_url: String::new(),
            allowed_origins: vec![],
            body_read_deadline_secs: 30,
            stripe_webhook_tolerance_secs: 300,
            telnyx_public_key: None,
            telnyx_signature_tolerance_secs: 300,
        });
        let rt = crate::delivery::coreswift_external::SyncRuntime::new(
            pool.clone(),
            std::sync::Arc::clone(&config),
            reqwest::Client::new(),
        );
        let state = AppState {
            db: pool.clone(),
            pool: pool.clone(),
            config,
            http_client: reqwest::Client::new(),
            login_throttle: crate::login_throttle::LoginThrottle::new(pool),
            r2: None,
        };
        let reg = registry(state, rt);

        let (tools, next) = reg.page(None, TOOLS_PAGE_SIZE).expect("page");
        assert!(
            next.is_none(),
            "one page at {TOOLS_PAGE_SIZE} must hold the whole inventory, got {} tools and a cursor",
            tools.len()
        );
        assert_eq!(
            tools.len(),
            reg.len(),
            "the first page must carry every tool"
        );

        // The first tool that used to spill onto page 2 (0-based index 50) must be on the first
        // page — it is the one a default-page-size reading would have reported missing.
        assert!(
            tools
                .iter()
                .any(|t| t["name"] == "incentiveswift_archive_email_template"),
            "incentiveswift_archive_email_template must be served on the first page"
        );
    }
}
