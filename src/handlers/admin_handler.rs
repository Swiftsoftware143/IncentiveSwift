//! Admin handlers — portfolio sync, impersonation, and admin utility endpoints.

use crate::error::AppError;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

/// Input for impersonation.
#[derive(Deserialize)]
pub struct ImpersonateInput {
    pub account_id: String,
}

/// POST /api/v1/admin/portfolio-sync
/// Syncs portfolio companies from configured external endpoints.
/// Currently logs intent — real integration is app-specific.
pub async fn portfolio_sync(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    tracing::info!("Portfolio sync requested");

    // Fetch existing portfolio companies
    let companies = sqlx::query_as::<_, (uuid::Uuid, String)>(
        "SELECT id, name FROM portfolio_companies ORDER BY name",
    )
    .fetch_all(&state.db)
    .await?;

    Ok(Json(json!({
        "status": "synced",
        "count": companies.len(),
        "companies": companies,
        "note": "Full external sync requires integration-specific configuration"
    })))
}

/// Create a temporary JWT for impersonating another user.
fn create_jwt(
    account_id: &str,
    email: &str,
    role: &str,
    secret: &str,
    impersonating: &str,
) -> Result<String, AppError> {
    use base64::Engine;
    use hmac::{Hmac, Mac};
    use serde_json::json;
    use sha2::Sha256;

    type HmacSha256 = Hmac<Sha256>;

    let header = json!({
        "alg": "HS256",
        "typ": "JWT",
    });

    let now = chrono::Utc::now().timestamp();
    let payload = json!({
        "sub": account_id,
        "email": email,
        "role": role,
        "impersonating": impersonating,
        "iat": now,
        "exp": now + 3600, // 1 hour for impersonation tokens
    });

    let header_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_string(&header).unwrap().as_bytes());
    let payload_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_string(&payload).unwrap().as_bytes());

    let message = format!("{}.{}", header_b64, payload_b64);

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|_| AppError::Internal("Failed to create HMAC".to_string()))?;
    mac.update(message.as_bytes());
    let sig = mac.finalize().into_bytes();

    let sig_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig);

    Ok(format!("{}.{}", message, sig_b64))
}

/// POST /api/v1/admin/impersonate
/// Generates a temporary JWT to impersonate another user (admin only).
pub async fn impersonate(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<ImpersonateInput>,
) -> Result<Json<Value>, AppError> {
    // Verify the requester is an admin
    if user.role != "admin" && user.role != "super_admin" {
        return Err(AppError::Forbidden(
            "Only admins can impersonate users".to_string(),
        ));
    }

    // Look up the target account
    let target_id = uuid::Uuid::parse_str(&body.account_id)
        .map_err(|_| AppError::BadRequest("Invalid account_id".to_string()))?;

    let row = sqlx::query("SELECT id, email, role FROM accounts WHERE id = $1")
        .bind(target_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Target account not found".to_string()))?;

    let target_email: String = row.get("email");
    let target_role: String = row.get("role");

    // Create impersonation JWT (short-lived, 1 hour)
    let token = create_jwt(
        &body.account_id,
        &target_email,
        &target_role,
        &state.config.jwt_secret,
        &user.account_id,
    )?;

    Ok(Json(json!({
        "token": token,
        "impersonating": {
            "id": body.account_id,
            "email": target_email,
            "role": target_role,
        },
        "expires_in": 3600,
    })))
}

/// POST /api/v1/admin/stop-impersonation
/// Simply returns a confirmation — the client should discard the impersonation token.
pub async fn stop_impersonation(user: AuthenticatedUser) -> Result<Json<Value>, AppError> {
    Ok(Json(json!({
        "status": "impersonation_stopped",
        "message": "Discard your impersonation token to complete the process"
    })))
}

/// Retire ONE tenant: every dependent row, then the tenant, inside ONE transaction.
///
/// Returns the number of `accounts` rows removed (0 = no such tenant). The transaction is the
/// point: the previous version ran its deletes as separate AUTOCOMMIT statements, so a failure on
/// the last one left the earlier ones committed and the account row alive.
///
/// WHY THIS EXISTS (kanban t_9f3d85dc, measured 2026-10-08): `DELETE /api/v1/admin/tenants/:id`
/// answered HTTP 500 and the account SURVIVED. The handler deleted four hand-picked child tables
/// and then the `accounts` row, so Postgres refused on the first child it had not been told about:
///
/// ```text
/// update or delete on table "accounts" violates foreign key constraint
/// ```
///
/// Measured causes, all six of them sitting on this delete path: `inbound_messages.account_id`,
/// `iqs_funnels.account_id`, `password_resets.account_id` and `provider_keys.account_id` carried NO
/// ACTION edges to `accounts`; `loyalty_checkins.entry_id` and
/// `loyalty_rewards_earned.tier_id` block the SECOND level (accounts -> campaigns -> entries,
/// accounts -> loyalty_programs -> loyalty_reward_tiers); and `loyalty_programs.account_id` had no
/// foreign key at all, so deleting an account left live, readable loyalty programs behind.
/// Migration `20261008_tenant_delete_cascade_arms.sql` gives all six an `ON DELETE CASCADE` arm
/// (the column is the ownership pointer of a row nothing can read without the parent), which is
/// what fixes every OTHER delete path too. The four `accounts` children and `loyalty_programs` are
/// still deleted explicitly below so this endpoint stays correct even on a database where that
/// migration has not run yet.
async fn retire_tenant(state: &AppState, account_id: Uuid) -> Result<u64, AppError> {
    let mut tx = state.db.begin().await?;

    // 1. The direct `accounts` children whose edge was NO ACTION, plus the table that had no edge
    //    at all. Each of these is the ownership pointer of a row no reader can reach without this
    //    account (every SELECT in src/ scopes by it), so the row is not preserved data.
    sqlx::query("DELETE FROM loyalty_programs WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM inbound_messages WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM iqs_funnels WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM password_resets WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM provider_keys WHERE account_id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;

    // 2. The fleet vocabulary rows that share this id. This app never reads `tenants` or `users`
    //    (no SELECT and no INSERT in src/ — they are the shared canary/portfolio-sync vocabulary),
    //    but a delete that leaves them behind has NOT deleted the tenant: the operator's list would
    //    drop the row while the tenant id stayed live. `users.tenant_id -> tenants(id)` is NO
    //    ACTION, so `users` has to go first or `tenants` refuses with 23503.
    sqlx::query("DELETE FROM users WHERE tenant_id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM tenants WHERE id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;

    // 3. The tenant itself. Everything else it owned (campaigns, entries, loyalty children,
    //    contacts, leads, credits, keys, avatars, …) is reached by the ON DELETE CASCADE arms
    //    measured on `accounts`, so this one statement retires the whole tree.
    let result = sqlx::query("DELETE FROM accounts WHERE id = $1")
        .bind(account_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(result.rows_affected())
}

/// David's sister companies (portfolio). Their accounts exist in every app and are kept by rule, so
/// the mass-delete must never be able to remove one — a mistaken click would silently drop a
/// business that is supposed to be permanent.
const PORTFOLIO_MARKERS: [&str; 3] = ["swiftimpact", "zaarhub", "giraudy"];

/// Refuse a retirement that must not happen: the account the operator is signed in as (a lockout,
/// not a cleanup) or a portfolio company. Everything else is allowed — this only ever ADDS a
/// refusal, so the operator's ordinary cleanup path is unchanged.
async fn guard_protected(
    state: &AppState,
    account_id: Uuid,
    caller: &AuthenticatedUser,
) -> Result<(), AppError> {
    if let Ok(own) = Uuid::parse_str(caller.account_id.trim()) {
        if own == account_id {
            return Err(AppError::BadRequest(
                "refusing to delete the account you are signed in as".to_string(),
            ));
        }
    }
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT COALESCE(name, ''), COALESCE(email, '') FROM accounts WHERE id = $1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?;

    // THE TABLE IS THE AUTHORITY (measured live 2026-11-15). A portfolio company is a row the hub
    // writes into `portfolio_companies`, so any account that parents one is one of David's own
    // businesses and must never be retired. The three NAME markers below only know the companies
    // that existed when they were written: the live list showed BV Premiere Products and Xride
    // Drivers as portfolio rows with no protection, i.e. the console offered an enabled delete on two
    // of his own companies. The table cannot go stale — the next company the hub syncs is covered
    // the moment its row lands.
    let is_portfolio: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM portfolio_companies WHERE account_id = $1)",
    )
    .bind(account_id)
    .fetch_one(&state.db)
    .await?;
    if is_portfolio {
        return Err(AppError::BadRequest(
            "refusing to delete a portfolio account (portfolio sync)".to_string(),
        ));
    }

    if let Some((name, email)) = row {
        let hay = format!("{} {}", name, email).to_lowercase();
        if let Some(hit) = PORTFOLIO_MARKERS.iter().find(|m| hay.contains(*m)) {
            return Err(AppError::BadRequest(format!(
                "refusing to delete a portfolio account ({})",
                hit
            )));
        }
    }
    Ok(())
}

/// DELETE /api/v1/admin/tenants/:id
/// Deletes a tenant account and cleans up related data, atomically.
pub async fn delete_tenant(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    let account_id = uuid::Uuid::parse_str(&id)
        .map_err(|_| AppError::BadRequest("Invalid tenant ID".to_string()))?;

    guard_protected(&state, account_id, &user).await?;

    let removed = retire_tenant(&state, account_id).await?;
    if removed == 0 {
        return Err(AppError::NotFound(format!("Tenant not found: {}", id)));
    }

    Ok(Json(json!({
        "status": "deleted",
        "tenant_id": id,
        "deleted": true
    })))
}

/// PUT /api/v1/admin/tenants/:id/portfolio
/// Set the stored portfolio flag (`accounts.is_portfolio`) that gates Marketing Boost reward
/// delivery. This is the ONLY writer for the flag; the account surface publishes it read-only,
/// so a screen can show it but no customer door can flip it.
pub async fn set_tenant_portfolio(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    if user.role != "super_admin" && user.role != "admin" {
        return Err(AppError::Forbidden("Admin only".to_string()));
    }
    let account_id =
        Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;
    let is_portfolio = body
        .get("is_portfolio")
        .and_then(Value::as_bool)
        .ok_or_else(|| AppError::BadRequest("is_portfolio must be true or false".to_string()))?;
    let updated =
        sqlx::query("UPDATE accounts SET is_portfolio = $2, updated_at = now() WHERE id = $1")
            .bind(account_id)
            .bind(is_portfolio)
            .execute(&state.db)
            .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("Account not found: {id}")));
    }
    Ok(Json(json!({ "id": id, "is_portfolio": is_portfolio })))
}

/// Input for the bulk tenant delete.
#[derive(Deserialize)]
pub struct BulkDeleteTenantsInput {
    pub ids: Vec<String>,
}

/// POST /api/v1/admin/tenants/bulk-delete
///
/// The console's "Delete selected" control's only caller (kanban t_9f3d85dc). Each id is retired
/// by the SAME `retire_tenant` the single-id route uses, in its own transaction: a mass cleanup
/// must not be all-or-nothing, so one id that has already gone (or that never existed) cannot roll
/// back the fifteen that are real. The reply carries both lists — what went and what did not, with
/// the reason — so the operator sees a partial result instead of a silent 500.
pub async fn bulk_delete_tenants(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<BulkDeleteTenantsInput>,
) -> Result<Json<Value>, AppError> {
    if body.ids.is_empty() {
        return Err(AppError::BadRequest("ids must not be empty".to_string()));
    }

    let mut deleted: Vec<String> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();

    for raw in &body.ids {
        match Uuid::parse_str(raw.trim()) {
            Err(_) => failed.push(json!({ "id": raw, "error": "invalid tenant id" })),
            Ok(account_id) => match guard_protected(&state, account_id, &user).await {
                Err(e) => failed.push(json!({ "id": raw, "error": e.to_string() })),
                Ok(()) => match retire_tenant(&state, account_id).await {
                    Ok(0) => failed.push(json!({ "id": raw, "error": "tenant not found" })),
                    Ok(_) => deleted.push(raw.clone()),
                    Err(e) => failed.push(json!({ "id": raw, "error": e.to_string() })),
                },
            },
        }
    }

    Ok(Json(json!({
        "status": if failed.is_empty() { "deleted" } else { "partial" },
        "deleted": deleted.len(),
        "deleted_ids": deleted,
        "failed": failed
    })))
}

/// Is this workspace OWNER's address fleet machinery rather than a customer?
///
/// Two arms, both the fleet's own definitions rather than a guess at intent:
///  * `security::probe_addr::attribution_domain` — the harness domains the mail layer suppresses
///    (`swiftsoftware.dev/.net/.local`, `example.*`, `.invalid`, `.test`) plus the fleet's
///    disposable inbox (`maxxspace.com`). An account minted on one is a probe BY CONSTRUCTION.
///  * `security::email_addr::is_reserved_address` — the RFC 2606/6761 class, which can never
///    receive mail and so cannot be a customer's login.
///
/// An ordinary address on a routable domain answers `false`, so a real customer row is untouched.
pub(crate) fn owner_is_fleet_machinery(email: &str) -> bool {
    let addr = email.trim();
    if addr.is_empty() {
        return false;
    }
    crate::security::probe_addr::attribution_domain(addr).is_some()
        || crate::security::email_addr::is_reserved_address(addr)
}

/// GET /api/v1/admin/tenants
/// Lists all accounts with their plan info — for the super admin dashboard.
pub async fn list_all_tenants(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, AppError> {
    // HARNESS TRAFFIC IS NOT A CUSTOMER (measured live 2026-10-21, same class as ADASwift
    // 8cf989d / missedcallrespondr 2a38b95 / WorkflowSwift 61bca4d). `accounts.probe_harness` is
    // stamped at signup from the `X-Swift-Harness` header; a harness retires its identity but not
    // the account, and this app's self-serve door is where every fleet probe lands. The tag is
    // authoritative and NULL for every real customer, so hiding tagged rows cannot hide a customer;
    // `?include_probe=1` keeps them observable for support.
    let include_probe = params
        .get("include_probe")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    // PORTFOLIO IS NOT A CUSTOMER LIST (David, 2026-11-20). The owner's own businesses were mixed
    // into this list, so finding one meant scrolling past every customer, and every one of them read
    // like a customer with only a "Protected" badge to tell them apart. They are a separate
    // population and have their own screen (Portfolio), which now offers Open. Default: customers
    // only. `?include_portfolio=1` brings them back for anyone who wants the whole platform in one
    // table; every row already publishes `is_portfolio` so the two can never be confused.
    let include_portfolio = params
        .get("include_portfolio")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let rows = sqlx::query(
        r#"
        SELECT
            a.id,
            a.name,
            a.email,
            a.created_at,
            COALESCE(pt.name, 'No Plan') as plan_name,
            COALESCE(pt.id::text, '') as plan_id,
            COALESCE(pt.slug, '') as plan_slug,
            -- The tier the app ACTUALLY applies (2026-10-20). `auth_handler` labels an account with
            -- no `plan_tier_id` "Free" (`plan_name.unwrap_or("Free")`), so those accounts are served
            -- Free limits — and this list published the literal 'No Plan', so the operator's screen
            -- and the customer's own screen disagreed about the same account. Name the enforced tier.
            COALESCE(pt.name, (SELECT dt.name FROM plan_tiers dt
                                WHERE dt.slug = 'free' AND dt.is_active
                                ORDER BY dt.created_at LIMIT 1), 'Free') as plan_effective_name,
            (a.plan_tier_id IS NULL) as plan_is_default,
            -- The CATALOGUE row (`plans.id`) that this account's tier maps to, by slug. The two id
            -- spaces are NOT interchangeable (measured live 2026-09-25: `plans.pro` a43b9f9e… vs
            -- `plan_tiers.pro` c3a2d26b…), and POST /admin/plans/assign takes a `plans.id`. Without
            -- this the plan picker could not preselect the account's real plan.
            COALESCE((
                SELECT pl.id::text FROM plans pl
                 WHERE pl.slug = pt.slug AND pl.is_active = true
                 ORDER BY pl.sort_order ASC NULLS LAST, pl.created_at ASC
                 LIMIT 1
            ), '') as catalog_plan_id,
            COALESCE(pt.price_monthly::float8, 0.0) as price_monthly,
            u.user_count,
            -- Whether the customer ever actually got in (cron 2026-10-27). Stamped by the login
            -- handler, so this list can tell a workspace in daily use from one whose credentials
            -- were minted and never used -- the two read identically before this column existed.
            a.last_login_at,
            COALESCE(a.probe_harness, '') as probe_harness,
            -- WHOSE FIRST PASSWORD NOBODY HAS EVER READ (cron 2026-11-05). `accounts.
            -- password_undelivered` is set by the signup door when it mints the first password and
            -- the credentials mail does not go out (the provider refused, or the address is reserved
            -- and the sender withheld it) and cleared when that person chooses a password. That is
            -- the state behind "the customer says they never got the email and cannot sign in", and
            -- no operator surface published it: the row read like any other account, so the only
            -- remedies were "delete and re-mint" (which throws away the account's history) or
            -- direct SQL. Published here so the owner cell can badge it and offer the ONE recovery
            -- action the app already has the plumbing for.
            a.password_undelivered,
            -- A PORTFOLIO COMPANY IS NOT DELETABLE (measured live 2026-11-15). The delete doors
            -- refused a portfolio account only when its NAME matched one of three hard-coded markers,
            -- so BV Premiere Products and Xride Drivers — both rows the hub writes into
            -- `portfolio_companies` — came back unprotected and the console offered an enabled delete
            -- on two of David's own businesses. The parent table is the authority: the next company
            -- the hub syncs is covered the moment its row lands, with no constant to edit.
            EXISTS (SELECT 1 FROM portfolio_companies pc WHERE pc.account_id = a.id) as is_portfolio
        FROM accounts a
        LEFT JOIN plan_tiers pt ON a.plan_tier_id = pt.id
        LEFT JOIN (
            SELECT a2.id as acc_id, COUNT(DISTINCT a3.id)::bigint as user_count
            FROM accounts a2
            LEFT JOIN accounts a3 ON a3.tenant_id = a2.id OR a3.id = a2.id
            WHERE a2.id IS NOT NULL
            GROUP BY a2.id
        ) u ON u.acc_id = a.id
        WHERE $1::bool
           OR COALESCE(a.probe_harness, '') = ''
           OR a.probe_harness ~* '^CNRY'
        ORDER BY a.created_at DESC
        "#,
    )
    .bind(include_probe)
    .fetch_all(&state.db)
    .await?;

    // A HARNESS THAT NEVER SENT THE HEADER IS STILL NOT A CUSTOMER (measured live 2026-10-31).
    // `accounts.probe_harness` is stamped only from the `X-Swift-Harness` header (or the signup
    // door's server-derived domain arm, which post-dates these rows), so an address-only probe row
    // carried NO marker: this install's operator list served "Tenancy Canary A/B"
    // (`probe-canary-a/b@swiftsoftware.dev`) as customers — 9 accounts, 2 of them machinery — while
    // the console already badged them and its own comment says the API holds probe rows back.
    //
    // The ADDRESS is the second signal every account has, and it is the one the request cannot
    // fake: an address on a reserved / fleet-harness domain cannot receive mail and cannot belong to
    // a customer. Such a row is now held back exactly like a tagged harness row and published with
    // `reserved_owner: true` under `?include_probe=1` — the same rule FunnelSwift and
    // missedcallrespondr ship, so every operator list counts customers the same way.
    let portfolio_hidden = if include_portfolio {
        0
    } else {
        rows.iter()
            .filter(|row| row.get::<bool, _>("is_portfolio"))
            .count()
    };
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|row| {
            // PORTFOLIO ACCOUNTS ARE HELD BACK UNLESS ASKED FOR (David, 2026-11-20) — before the
            // probe rules, because they are a different population, not machinery: a portfolio
            // account is a real, active business and `?include_portfolio=1` must still return it.
            let is_portfolio: bool = row.get("is_portfolio");
            if is_portfolio && !include_portfolio {
                return false;
            }
            include_probe || {
                let email: String = row.get("email");
                !owner_is_fleet_machinery(&email)
            }
        })
        .collect();

    let tenants: Vec<Value> = rows
        .iter()
        .map(|row| {
            let id: uuid::Uuid = row.get("id");
            let name: Option<String> = row.get("name");
            let email: String = row.get("email");
            let plan_name: String = row.get("plan_name");
            let plan_id: String = row.get("plan_id");
            let plan_slug: String = row.get("plan_slug");
            // The catalogue-side id the assign writer takes (see the SELECT's comment). Published
            // alongside the tier id so the console's plan picker can both PRESELECT the account's
            // real plan and WRITE the one the operator picks, without guessing which id space.
            let catalog_plan_id: String = row.get("catalog_plan_id");
            let price_monthly: f64 = row.get("price_monthly");
            let user_count: i64 = row.get("user_count");
            // The AUTHORITATIVE harness attribution (kanban t_4a744754): written at signup by the
            // door that minted the account. Published so the operator's list can badge a harness
            // row instead of GUESSING from its address — a harness that signed up with an
            // ordinary-looking address read as a customer. COALESCEd to '' so a pre-column row is
            // empty, never null.
            let probe_harness: String = row.get("probe_harness");
            // NULL means "never signed in", which is a real answer for the operator and not the
            // same thing as an empty date -- published as null so the console can say so in words.
            let last_login_at: Option<chrono::DateTime<chrono::Utc>> = row.get("last_login_at");
            let plan_effective_name: String = row.get("plan_effective_name");
            let plan_is_default: bool = row.get("plan_is_default");
            // TRUE when the first password was minted and the mail carrying it never went out,
            // so nobody has ever read this customer's password (see the SELECT's comment).
            let credentials_undelivered: bool = row.get("password_undelivered");
            // Computed BEFORE the `json!` below moves `email` into the payload. true => the owner's
            // address is on a reserved / fleet-harness domain, i.e. this account is fleet machinery
            // rather than a customer (only reachable with `?include_probe=1`).
            let reserved_owner = owner_is_fleet_machinery(&email);
            // TRUE => this account parents a `portfolio_companies` row, so it is one of David's own
            // businesses: never deletable, and the console disables its delete checkbox (2026-11-15).
            let is_portfolio: bool = row.get("is_portfolio");
            json!({
                "id": id.to_string(),
                "name": name.unwrap_or_default(),
                "email": email,
                "plan_name": plan_name,
                "plan_effective_name": plan_effective_name,
                "plan_is_default": plan_is_default,
                "plan_id": plan_id,
                "plan_slug": plan_slug,
                "catalog_plan_id": catalog_plan_id,
                "price_monthly": price_monthly,
                "user_count": user_count,
                "probe_harness": probe_harness,
                "reserved_owner": reserved_owner,
                // true => the first password was minted and the mail carrying it never went out, so
                // nobody has ever read this customer's password. The owner cell badges it and offers
                // the resend action below.
                "credentials_undelivered": credentials_undelivered,
                "last_login_at": last_login_at.map(|t| t.to_rfc3339()),
                // David's own businesses (the companies the hub mirrors into `portfolio_companies`)
                // are never deletable. Published so the console can disable the row's delete
                // checkbox and say why, instead of offering an action the server will refuse.
                "is_portfolio": is_portfolio,
                "protected": is_portfolio,
                "protected_reason": if is_portfolio {
                    "portfolio (portfolio sync)"
                } else {
                    ""
                },
            })
        })
        .collect();

    Ok(Json(json!({
        "tenants": tenants,
        // How many of the owner's own companies this answer held back, so the console can say so
        // beside the toggle instead of the operator wondering where they went.
        "portfolio_hidden": portfolio_hidden,
    })))
}

/// POST /api/v1/admin/tenants/:id/resend-credentials
///
/// THE OPERATOR'S REMEDY FOR "I never got the email and I can't sign in" (cron 2026-11-05).
///
/// `accounts.password_undelivered` has recorded that state since the signup door started minting
/// first passwords, but no surface published it and no door could clear it from the console: the
/// operator's only options were to retire the account (throwing away its campaigns, leads and
/// credits) or to edit the hash in SQL. The list now badges the row; this is the action behind the
/// badge.
///
/// It mints a NEW password, stores only its hash, clears the latch, ends the account's existing
/// sessions (a re-issued password means the old one is no longer a credential, so a token minted
/// from it must not outlive it) and mails it through the SAME credentials template the signup door
/// uses. The value is returned in the response ONLY when no mail left -- a reserved/harness address,
/// or a provider refusal -- because otherwise the operator would have nothing to hand the customer.
/// The full password is never logged.
pub async fn resend_account_credentials(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    if user.role != "super_admin" && user.role != "admin" {
        return Err(AppError::Forbidden("Admin only".to_string()));
    }
    let account_id =
        Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("Invalid account ID".to_string()))?;

    // An unknown id is a 404, not a silent no-op, so the console can tell "the account is gone"
    // from "the mail failed".
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT email, COALESCE(NULLIF(name, ''), email) FROM accounts WHERE id = $1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?;
    let (email, name) =
        row.ok_or_else(|| AppError::NotFound(format!("Account not found: {id}")))?;

    // NEVER A PASSWORD (David's rule, 2026-12-14; migration is63): this action mints a fresh
    // SINGLE-USE "set your password" link, mails it, and clears the undelivered latch. The
    // customer's existing password (if any) is untouched until they open the link — a reset link
    // they choose to use, not a silent password change mailed in clear text.
    let token = crate::account_claim::mint_token(&state.db, account_id)
        .await
        .map_err(|e| AppError::Internal(format!("Could not mint the claim link: {e}")))?;
    if let Err(e) = sqlx::query(
        "UPDATE accounts SET password_undelivered = false, updated_at = NOW() WHERE id = $1",
    )
    .bind(account_id)
    .execute(&state.db)
    .await
    {
        tracing::warn!(
            "resend-credentials: could not clear the undelivered latch for {account_id}: {e}"
        );
    }

    // The sender records whether the recipient was withheld (reserved / harness address) and still
    // writes the history row the operator's Email panel reads, so it is always called.
    let emailed =
        crate::account_claim::mail_claim(&state.db, account_id, &email, &name, &token).await;

    Ok(Json(json!({
        "id": account_id.to_string(),
        "email": email,
        "claim_email_sent": emailed,
        "credentials_emailed": emailed,
        // Published so the console can say WHY it is handing over a link instead of claiming
        // "check your email" for a message that was deliberately never sent. The link is
        // single-use and expires — never a password.
        "withheld": crate::email::recipient_is_undeliverable(&email),
        "claim_link": if emailed { Value::Null } else { json!(crate::account_claim::claim_link(&token)) },
    })))
}

/// Auth guard helper: ensures company_admin can only access their own tenant.
/// super_admin and admin can access any tenant.
async fn check_tenant_access(
    state: &AppState,
    user: &AuthenticatedUser,
    tenant_id: &str,
) -> Result<(), AppError> {
    if user.role != "super_admin" && user.role != "admin" {
        // company_admin — verify they own this tenant
        // Parse user's account_id as UUID first
        let user_uuid = uuid::Uuid::parse_str(&user.account_id)
            .map_err(|_| AppError::BadRequest("Invalid user account ID".to_string()))?;
        let account_tenant_id: Option<uuid::Uuid> =
            sqlx::query_scalar("SELECT tenant_id FROM accounts WHERE id = $1")
                .bind(user_uuid)
                .fetch_optional(&state.db)
                .await?;
        let tid = uuid::Uuid::parse_str(tenant_id)
            .map_err(|_| AppError::BadRequest("Invalid tenant ID".to_string()))?;
        if account_tenant_id.map(|t| t == tid) != Some(true) {
            return Err(AppError::Forbidden(
                "You can only access your own tenant".into(),
            ));
        }
    }
    Ok(())
}

/// GET /api/v1/admin/tenants/:tenant_id/credits-rate
/// Returns the credit rate for a tenant (account).
/// super_admin, admin, and company_admin all allowed (company_admin on their own tenant).
pub async fn get_credit_rate(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(tenant_id): Path<String>,
) -> Result<Json<Value>, AppError> {
    check_tenant_access(&state, &user, &tenant_id).await?;

    let id = uuid::Uuid::parse_str(&tenant_id)
        .map_err(|_| AppError::BadRequest("Invalid tenant ID".to_string()))?;

    let credit_rate: Option<i32> =
        sqlx::query_scalar("SELECT credit_rate FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Tenant not found: {}", tenant_id)))?;

    Ok(Json(json!({
        "credit_rate": credit_rate
    })))
}

/// Input for updating credit rate.
#[derive(Deserialize)]
pub struct UpdateCreditRateInput {
    pub credit_rate: i32,
}

/// PATCH /api/v1/admin/tenants/:tenant_id/credits-rate
/// Updates the credit rate for a tenant (account).
/// super_admin, admin, and company_admin all allowed (company_admin on their own tenant).
pub async fn update_credit_rate(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(tenant_id): Path<String>,
    Json(body): Json<UpdateCreditRateInput>,
) -> Result<Json<Value>, AppError> {
    check_tenant_access(&state, &user, &tenant_id).await?;

    let id = uuid::Uuid::parse_str(&tenant_id)
        .map_err(|_| AppError::BadRequest("Invalid tenant ID".to_string()))?;

    if body.credit_rate < 0 {
        return Err(AppError::BadRequest(
            "Credit rate must be non-negative".to_string(),
        ));
    }

    let updated = sqlx::query_scalar::<_, i32>(
        "UPDATE accounts SET credit_rate = $1 WHERE id = $2 RETURNING credit_rate",
    )
    .bind(body.credit_rate)
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("Tenant not found: {}", tenant_id)))?;

    Ok(Json(json!({
        "credit_rate": updated
    })))
}

/// GET /api/v1/admin/tenants/:tenant_id/purchase-pin
/// Returns the purchase PIN for a tenant (account). Read-only.
pub async fn get_purchase_pin(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(tenant_id): Path<String>,
) -> Result<Json<Value>, AppError> {
    check_tenant_access(&state, &user, &tenant_id).await?;

    let id = uuid::Uuid::parse_str(&tenant_id)
        .map_err(|_| AppError::BadRequest("Invalid tenant ID".to_string()))?;

    let pin: Option<String> = sqlx::query_scalar("SELECT purchase_pin FROM accounts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("Tenant not found: {}", tenant_id)))?;

    Ok(Json(json!({
        "pin": pin
    })))
}

/// GET /api/v1/admin/allcampaigns
/// List ALL campaigns across every account (admin only).
///
/// Nullability (kanban t_518a02dc): `campaigns.account_id`, `campaigns.status` and
/// `campaigns.created_at` are all NULLABLE in the schema, and a NULL in ANY of those
/// three tuple positions used to fail the whole decode (`?` propagates) — so ONE row
/// with a NULL lost the ENTIRE admin list, not one row. Arms, decided per column:
///   * `account_id` — NULLABLE, NO default ⇒ `Option<Uuid>`: the SQL NULL is data
///     (a seeded campaign need not carry an account) and renders as JSON `null`.
///   * `status` — NULLABLE with DEFAULT `'active'` ⇒ `COALESCE(c.status, 'active')`,
///     the DB's own answer for an unset column; the Rust type stays `String` and the
///     JSON of every non-NULL row is byte-identical.
///   * `created_at` — NULLABLE with DEFAULT `now()`; a `now()` DEFAULT is an
///     insertion-time fact, not a value for an unset column (family call, t_d5da34d0)
///     ⇒ `Option<String>`, rendered as JSON `null`; a synthetic timestamp would put a
///     fabricated date in front of an admin.
pub async fn admin_list_all_campaigns(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    if user.role != "admin" {
        return Err(AppError::Forbidden("Admin access required".to_string()));
    }

    let rows = sqlx::query_as::<
        _,
        (
            Uuid,
            Option<Uuid>,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
        ),
    >(
        r#"SELECT c.id, c.account_id, COALESCE(pc.name, a.name, 'Unknown') as owner_name,
               c.name, c.slug, c.type, COALESCE(c.status, 'active') as status, c.created_at::text
         FROM campaigns c
         LEFT JOIN accounts a ON a.id = c.account_id
         LEFT JOIN portfolio_companies pc ON pc.id = c.account_id
         ORDER BY c.created_at DESC
         LIMIT 200"#,
    )
    .fetch_all(&state.db)
    .await?;

    let campaigns: Vec<Value> = rows
        .iter()
        .map(
            |(id, account_id, owner_name, name, slug, ctype, status, created_at)| {
                if created_at.is_none() {
                    tracing::warn!(
                        campaign_id = %id,
                        "admin campaign list: campaigns.created_at is NULL; rendering created_at as null"
                    );
                }
                json!({
                    "id": id.to_string(),
                    "account_id": account_id.map(|a| a.to_string()),
                    "owner_name": owner_name,
                    "name": name,
                    "slug": slug,
                    "type": ctype,
                    "status": status,
                    "created_at": created_at,
                })
            },
        )
        .collect();

    Ok(Json(
        json!({"campaigns": campaigns, "total": campaigns.len()}),
    ))
}

// Note: purchase_pin is minted at account creation. Read here for support; the tenant rotates its
// own through `PUT /api/v1/loyalty/purchase/pin` (`loyalty_v2::set_purchase_pin`).

/// GET /api/v1/admin/email-queue — the OPERATOR's view of the outbound email queue.
///
/// WHY THIS ROUTE EXISTS (kanban t_9d711589). `email_queue::process_due_emails` only ever flushes
/// `status = 'pending'`; a send that failed was recorded in `last_error` alone, so a dead letter was
/// invisible to every human — no log line, no panel, nothing. 18 rows sat `failed` from 2026-09-20
/// with nobody able to see it until a card measured the table by hand. This is the missing surface:
/// counts per status plus the dead letters themselves (`failed` = gave up, `retired` = deliberately
/// withdrawn), with the row's own stored reason.
///
/// READ-ONLY by design. It does not resend, re-queue or retire anything — a resend is a product
/// decision (see `retire-dead-letters.py` in the ticket's audit dir for how the 18 probe rows were
/// retired), and an operator control that silently re-sends customer mail is worse than none.
///
/// Since kanban t_44a990da the ticker retries a failed send a bounded number of times before a row
/// lands here, so `rows` is the set the app has GIVEN UP on; mail still inside a retry window is
/// neither listed nor lost, and is counted by `retrying`.
///
/// Mounted under `/api/v1/admin/*`, so `security::auth::admin_guard` covers it: anonymous callers
/// answer 401 and a non-admin session cannot read another tenant's queue.
pub async fn email_queue(
    State(state): State<AppState>,
    _user: AuthenticatedUser,
) -> Result<Json<Value>, AppError> {
    let counts = sqlx::query("SELECT status, count(*)::bigint AS n FROM pending_emails GROUP BY 1")
        .fetch_all(&state.db)
        .await?;
    let mut by_status = serde_json::Map::new();
    let mut total: i64 = 0;
    for row in counts {
        let status: String = row.get("status");
        let n: i64 = row.get("n");
        total += n;
        by_status.insert(status, json!(n));
    }

    // POLICY (kanban t_44a990da): a row that failed an attempt is RE-ARMED, not written off — it
    // stays `pending` with `attempts > 0` and `send_at` pushed past its backoff. That is neither
    // `sent` nor a dead letter, so it must NOT appear in the list below, but an operator still has
    // to be able to see that mail is sitting in a retry window. This is that number, and
    // `counts.pending` already includes it.
    let retrying: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM pending_emails WHERE status = 'pending' AND attempts > 0",
    )
    .fetch_one(&state.db)
    .await?;

    let dead: Vec<(
        Uuid,
        Uuid,
        String,
        String,
        String,
        i32,
        Option<String>,
        chrono::DateTime<chrono::Utc>,
        chrono::DateTime<chrono::Utc>,
        Option<chrono::DateTime<chrono::Utc>>,
    )> = sqlx::query_as(
        "SELECT id, account_id, to_email, template_type, status, attempts, last_error,
                created_at, send_at, sent_at
           FROM pending_emails
          WHERE status IN ('failed', 'retired')
          ORDER BY created_at DESC
          LIMIT 100",
    )
    .fetch_all(&state.db)
    .await?;

    let rows: Vec<Value> = dead
        .into_iter()
        .map(
            |(
                id,
                account_id,
                to_email,
                template_type,
                status,
                attempts,
                last_error,
                created_at,
                send_at,
                sent_at,
            )| {
                json!({
                    "id": id.to_string(),
                    "account_id": account_id.to_string(),
                    "to_email": to_email,
                    "template_type": template_type,
                    "status": status,
                    "attempts": attempts,
                    "last_error": last_error,
                    "created_at": created_at.to_rfc3339(),
                    "send_at": send_at.to_rfc3339(),
                    "sent_at": sent_at.map(|t| t.to_rfc3339()),
                })
            },
        )
        .collect();

    Ok(Json(json!({
        "counts": Value::Object(by_status),
        "total": total,
        "retrying": retrying,
        "dead_letters": rows.len(),
        "note": "read-only. 'failed' = the ticker gave up after 3 attempts (it never retries a failed row); 'retired' = withdrawn on purpose, the reason is in last_error. A row that failed and is waiting for its next attempt is NOT listed here — it is still 'pending' with attempts > 0, and is counted by `retrying`.",
        "rows": rows,
    })))
}

/// Query string for [`list_checkout_requests`]. `limit` is clamped server-side.
#[derive(Deserialize)]
pub struct CheckoutRequestQuery {
    pub limit: Option<i64>,
}

/// GET /api/v1/admin/checkout-requests — purchase attempts that never became money.
///
/// `billing::checkout` writes a `checkout_sessions` row for every upgrade attempt and, when the
/// installation has no payment provider, records it as `provider_missing` and tells the CUSTOMER
/// *"the platform team can activate this plan for your workspace by hand"*. Until this route that
/// promise had no screen behind it: the row was written, and nothing in either console read the
/// table — so a buyer asking to pay produced a record the operator could never see. Measured
/// 2026-10-23 (parity with FunnelSwift's `aa5899c`): `checkout_sessions` in this app had no reader
/// at all, and the operator's only trace of a refused purchase was a log line naming no plan.
///
/// Cross-tenant ON PURPOSE — this is the operator's revenue view: which workspace tried to buy
/// which plan, when, and why it did not happen. The admin console already lists every account, so
/// this adds no new reach. `status` is restricted to the states that mean "no money moved", so a
/// completed purchase never appears here as a request. Admin-guarded by path
/// (`security::auth::admin_guard` over `/api/v1/admin/*`) and re-checked in the handler.
///
/// `plan_id` is the catalogue row (`plans.id`) the operator's one-click switch needs: the console
/// renders a "Give them <plan>" button per request, and `POST /admin/plans/assign` takes a
/// `plans.id` (never the slug, and never a `plan_tiers` id). `operator_activated` is included so a
/// request the operator has already satisfied stays in the list as history — the customer kept the
/// plan, so the record must stop reading as "nothing happened" without vanishing.
pub async fn list_checkout_requests(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(params): Query<CheckoutRequestQuery>,
) -> Result<Json<Value>, AppError> {
    if user.role != "admin" && user.role != "super_admin" {
        return Err(AppError::Forbidden("Admin access required".into()));
    }
    let limit = params.limit.unwrap_or(100).clamp(1, 500);

    let rows = sqlx::query(
        r#"SELECT cs.id, cs.account_id, cs.status, cs.price_amount::text AS amount,
                  cs.price_currency AS currency, cs.description, cs.metadata, cs.created_at,
                  a.name AS account_name, a.email AS account_email,
                  p.name AS plan_name, p.slug AS plan_slug, p.id AS plan_id
             FROM checkout_sessions cs
             LEFT JOIN accounts a ON a.id = cs.account_id
             LEFT JOIN plans p ON p.slug = cs.metadata->>'plan_slug'
            WHERE cs.status IN ('provider_missing', 'failed', 'cancelled', 'operator_activated')
            ORDER BY cs.created_at DESC
            LIMIT $1"#,
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await?;

    let requests: Vec<Value> = rows
        .iter()
        .map(|r| {
            let meta = r.try_get::<Option<Value>, _>("metadata").unwrap_or(None);
            json!({
                "id": r.try_get::<Uuid, _>("id").map(|v| v.to_string()).unwrap_or_default(),
                "account_id": r.try_get::<Uuid, _>("account_id").map(|v| v.to_string()).unwrap_or_default(),
                // A workspace row can be gone (deleted) while its attempt survives; the screen
                // renders that as a dash rather than dropping the record.
                "account_name": r.try_get::<Option<String>, _>("account_name").unwrap_or(None),
                "account_email": r.try_get::<Option<String>, _>("account_email").unwrap_or(None),
                "plan_name": r.try_get::<Option<String>, _>("plan_name").unwrap_or(None),
                "plan_slug": r.try_get::<Option<String>, _>("plan_slug")
                    .unwrap_or(None)
                    .or_else(|| meta.as_ref().and_then(|m| m.get("plan_slug")).and_then(|v| v.as_str()).map(|s| s.to_string())),
                // The id the operator's switch posts back. Empty when the plan has since been
                // deleted from the catalogue, which the screen renders as no button at all.
                // (The LEFT JOIN makes the column nullable, so it decodes as Option<Uuid>.)
                "plan_id": r.try_get::<Option<Uuid>, _>("plan_id").unwrap_or(None).map(|v| v.to_string()).unwrap_or_default(),
                "amount": r.try_get::<Option<String>, _>("amount").unwrap_or(None),
                "currency": r.try_get::<Option<String>, _>("currency").unwrap_or(None),
                "status": r.try_get::<String, _>("status").unwrap_or_default(),
                "reason": meta.as_ref().and_then(|m| m.get("reason")).and_then(|v| v.as_str()).map(|s| s.to_string()),
                "description": r.try_get::<Option<String>, _>("description").unwrap_or(None),
                "created_at": r
                    .try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")
                    .map(|t| t.to_rfc3339())
                    .unwrap_or_default(),
            })
        })
        .collect();

    Ok(Json(json!({
        "count": requests.len(),
        "requests": requests,
    })))
}
