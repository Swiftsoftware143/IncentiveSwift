//! Viral campaign engine ??? DB operations.
//! Earn channels, click-through logs, campaign referrals, referral credit, points balance.

use crate::error::AppError;
use sqlx::PgPool;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Earn Channels
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct EarnChannel {
    pub id: Uuid,
    pub account_id: Uuid,
    pub campaign_id: Uuid,
    pub channel_code: String,
    pub label: String,
    pub description: String,
    pub points_per_click: i32,
    pub max_clicks_per_contact: i32,
    pub redirect_url: String,
    pub verification_type: String, /* auto_approve_all | auto_approve_answer | manual_approve */
    pub expected_answer: Option<String>,
    pub verification_label: String,
    pub approval_notes: String,
    pub is_active: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

pub async fn get_active_channel_by_code(
    pool: &PgPool,
    code: &str,
) -> Result<EarnChannel, AppError> {
    // Every field of EarnChannel is listed: sqlx::FromRow fails the whole query with
    // "no column found for name: <field>" when even one is missing from the SELECT list.
    sqlx::query_as::<_, EarnChannel>(
        r#"SELECT id, account_id, campaign_id, channel_code, label, description,
                  points_per_click, max_clicks_per_contact, redirect_url,
                  verification_type, expected_answer, verification_label, approval_notes,
                  is_active, created_at, updated_at
           FROM earn_channels WHERE channel_code = $1 AND is_active = true"#,
    )
    .bind(code)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound("Earn channel not found or inactive".to_string()))
}

pub async fn count_contact_clicks_for_channel(
    pool: &PgPool,
    channel_id: &Uuid,
    contact_id: &Uuid,
) -> Result<i32, AppError> {
    let count: (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM earn_click_log
           WHERE channel_id = $1 AND contact_id = $2"#,
    )
    .bind(channel_id)
    .bind(contact_id)
    .fetch_one(pool)
    .await?;
    Ok(count.0 as i32)
}

pub async fn log_earn_click(
    pool: &PgPool,
    channel_id: &Uuid,
    contact_id: Option<&Uuid>,
    campaign_id: &Uuid,
    ip_address: Option<&str>,
    user_agent: Option<&str>,
    referrer_url: Option<&str>,
    utm_source: Option<&str>,
    utm_medium: Option<&str>,
    utm_campaign: Option<&str>,
    points_awarded: i32,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO earn_click_log
           (channel_id, contact_id, campaign_id, ip_address, user_agent,
            referrer_url, utm_source, utm_medium, utm_campaign, points_awarded)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(channel_id)
    .bind(contact_id)
    .bind(campaign_id)
    .bind(ip_address)
    .bind(user_agent)
    .bind(referrer_url)
    .bind(utm_source)
    .bind(utm_medium)
    .bind(utm_campaign)
    .bind(points_awarded)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Campaign Referrals
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct CampaignReferral {
    pub id: Uuid,
    pub campaign_id: Uuid,
    pub referrer_contact_id: Option<Uuid>,
    pub referee_contact_id: Option<Uuid>,
    pub referral_code: String,
    pub source: String,
    pub converted: bool,
    pub converted_at: Option<chrono::DateTime<chrono::Utc>>,
    pub click_count: i32,
    pub points_earned: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn find_referral_by_code(
    pool: &PgPool,
    campaign_id: &Uuid,
    code: &str,
) -> Result<Option<CampaignReferral>, AppError> {
    let result = sqlx::query_as::<_, CampaignReferral>(
        r#"SELECT id, campaign_id, referrer_contact_id, referee_contact_id,
                  referral_code, source, converted, converted_at,
                  click_count, points_earned, created_at
           FROM campaign_referrals
           WHERE campaign_id = $1 AND referral_code = $2"#,
    )
    .bind(campaign_id)
    .bind(code)
    .fetch_optional(pool)
    .await?;
    Ok(result)
}

/// A fresh 6-character `[0-9a-z]` code.
///
/// The RNG is created and dropped INSIDE this synchronous helper on purpose. `rand::rngs::ThreadRng`
/// is `!Send`, and the first caller of `generate_unique_referral_code` (kanban t_ad98b6ab) awaits it
/// from an axum handler: a `ThreadRng` held across the `.await` in the retry loop made the HANDLER's
/// future `!Send`, which surfaces as `Handler<_, _> is not satisfied` on the route in `main.rs`, not
/// as a Send error on this function. The helper had 0 callers before, so the trap was latent.
fn random_referral_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..6)
        .map(|_| {
            let idx = rng.gen_range(0..36);
            if idx < 10 {
                (b'0' + idx as u8) as char
            } else {
                (b'a' + (idx - 10) as u8) as char
            }
        })
        .collect()
}

fn random_referral_suffix() -> u32 {
    use rand::Rng;
    rand::thread_rng().gen_range(100000..999999)
}

pub async fn generate_unique_referral_code(
    pool: &PgPool,
    campaign_id: &Uuid,
) -> Result<String, AppError> {
    for _ in 0..20 {
        let code = random_referral_code();
        let exists: Option<(String,)> = sqlx::query_as(
            "SELECT referral_code FROM campaign_referrals WHERE campaign_id = $1 AND referral_code = $2"
        )
        .bind(campaign_id)
        .bind(&code)
        .fetch_optional(pool)
        .await?;
        if exists.is_none() {
            return Ok(code);
        }
    }
    // Fallback: append random suffix
    Ok(format!("ref{}", random_referral_suffix()))
}

pub async fn create_referral(
    pool: &PgPool,
    campaign_id: &Uuid,
    referrer_contact_id: Option<Uuid>,
    referral_code: &str,
    source: &str,
) -> Result<CampaignReferral, AppError> {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO campaign_referrals
           (id, campaign_id, referrer_contact_id, referral_code, source)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(id)
    .bind(campaign_id)
    .bind(referrer_contact_id)
    .bind(referral_code)
    .bind(source)
    .execute(pool)
    .await?;

    Ok(CampaignReferral {
        id,
        campaign_id: *campaign_id,
        referrer_contact_id,
        referee_contact_id: None,
        referral_code: referral_code.to_string(),
        source: source.to_string(),
        converted: false,
        converted_at: None,
        click_count: 0,
        points_earned: 0,
        created_at: chrono::Utc::now(),
    })
}

/// The ONLY producer of a `campaign_referrals` row (kanban t_ad98b6ab).
///
/// Before this, the table had no writer anywhere: `create_referral` and
/// `generate_unique_referral_code` below had 0 callers, so no reachable code path could create a
/// code, and every reader was structurally inert. A participant who enters a campaign now gets a
/// personal referral code for that campaign; the served `/play/{slug}` page shows the share link
/// `{origin}/c/{slug}?ref={code}` returned alongside it, a click on that link moves `click_count`,
/// and an entry that arrives with `?ref=` credits the referrer.
///
/// Idempotent per (campaign, referrer contact) through the
/// `campaign_referrals_campaign_referrer_key` unique index: a second entry by the same contact
/// reuses the code it already has (and a concurrent one returns whichever row won the index).
///
/// NAMESPACE (decided on this card): `referrer_contact_id` is a `contacts.id`. The credit path
/// (`handle_referral_credit`) compares it against the EARNING contact's id, every sibling campaign
/// table (`entries.contact_id`, `earn_click_log.contact_id`, `campaign_points_balance.contact_id`)
/// is contacts.id keyed, and `accounts` has no contact_id column and no relation to `contacts` at
/// all — so an `accounts.id` can never be a valid value here.
pub async fn ensure_campaign_referral(
    pool: &PgPool,
    campaign_id: &Uuid,
    referrer_contact_id: &Uuid,
    source: &str,
) -> Result<CampaignReferral, AppError> {
    // LITERAL SQL on purpose — both statements, with the column list spelled out twice. Gate rule 5d
    // forbids building a statement at run time (`format!` around a query), and the duplication is the
    // price of a literal; the fleet learned this on gate 5d (fleet/docs, skill
    // runtime-built-sql-to-const-literal).
    if let Some(existing) = sqlx::query_as::<_, CampaignReferral>(
        r#"SELECT id, campaign_id, referrer_contact_id, referee_contact_id,
                  referral_code, source, converted, converted_at,
                  click_count, points_earned, created_at
           FROM campaign_referrals
           WHERE campaign_id = $1 AND referrer_contact_id = $2"#,
    )
    .bind(campaign_id)
    .bind(referrer_contact_id)
    .fetch_optional(pool)
    .await?
    {
        return Ok(existing);
    }

    let code = generate_unique_referral_code(pool, campaign_id).await?;
    // DO UPDATE (not DO NOTHING) so the statement always RETURNS a row: the arm re-writes the
    // winner's own code, i.e. a no-op, and hands back the row that owns the index.
    let row = sqlx::query_as::<_, CampaignReferral>(
        r#"INSERT INTO campaign_referrals
               (id, campaign_id, referrer_contact_id, referral_code, source)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (campaign_id, referrer_contact_id) DO UPDATE
               SET referral_code = campaign_referrals.referral_code
           RETURNING id, campaign_id, referrer_contact_id, referee_contact_id,
                     referral_code, source, converted, converted_at,
                     click_count, points_earned, created_at"#,
    )
    .bind(Uuid::new_v4())
    .bind(campaign_id)
    .bind(referrer_contact_id)
    .bind(&code)
    .bind(source)
    .fetch_one(pool)
    .await?;
    Ok(row)
}
pub async fn increment_referral_click(pool: &PgPool, referral_id: &Uuid) -> Result<(), AppError> {
    sqlx::query(r#"UPDATE campaign_referrals SET click_count = click_count + 1 WHERE id = $1"#)
        .bind(referral_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn mark_referral_converted(
    pool: &PgPool,
    referral_id: &Uuid,
    referee_contact_id: &Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"UPDATE campaign_referrals
           SET converted = true, converted_at = now(), referee_contact_id = COALESCE(referee_contact_id, $2)
           WHERE id = $1"#
    )
    .bind(referral_id)
    .bind(referee_contact_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The campaign-side of one referral code resolved WITHIN a workspace. The code alone names its
/// campaign, so a link used under the WRONG campaign path still resolves here (and never credits a
/// different campaign).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ReferralRoute {
    pub referral_id: Uuid,
    pub referrer_contact_id: Option<Uuid>,
    pub referral_code: String,
    pub campaign_type: String,
    pub campaign_path: String,
    pub campaign_status: String,
}

/// Resolve a referral code to its campaign inside ONE workspace — the host-scoped lookup behind
/// both `/r/<code>` and `/<path>/r/<code>`. The JOIN filters by workspace, never by the path
/// segment, so the code is authoritative. Zero rows = a dead code; more than one = a code collision
/// across campaigns, which is refused (ambiguous) rather than credited to whichever row won.
pub async fn find_referral_by_code_in_workspace(
    pool: &PgPool,
    workspace_id: &Uuid,
    code: &str,
) -> Result<Option<ReferralRoute>, AppError> {
    let rows: Vec<ReferralRoute> = sqlx::query_as::<_, ReferralRoute>(
        r#"SELECT cr.id AS referral_id, cr.referrer_contact_id, cr.referral_code,
                  c.type AS campaign_type, c.path AS campaign_path, c.status AS campaign_status
           FROM campaign_referrals cr
           JOIN campaigns c ON c.id = cr.campaign_id
           WHERE cr.referral_code = $1 AND c.workspace_id = $2"#,
    )
    .bind(code)
    .bind(workspace_id)
    .fetch_all(pool)
    .await?;
    if rows.len() == 1 {
        Ok(rows.into_iter().next())
    } else {
        Ok(None)
    }
}

/// Record that `friend` completed the campaign's qualifying action through `referral_id`. Two
/// idempotent writes, guarded by the child table's unique index and the `qualified_at IS NULL`
/// condition, so a double submit can never count a friend or a qualification twice. A self-referral
/// (the friend IS the referrer) is never recorded — it returns Ok without writing a row.
pub async fn record_referral_friend(
    pool: &PgPool,
    referral_id: &Uuid,
    referrer_contact_id: Option<Uuid>,
    friend_contact_id: &Uuid,
) -> Result<(), AppError> {
    if referrer_contact_id == Some(*friend_contact_id) {
        return Ok(());
    }
    // The friend joined (exactly once per referral).
    sqlx::query(
        r#"INSERT INTO campaign_referral_friends (referral_id, friend_contact_id)
           VALUES ($1, $2)
           ON CONFLICT (referral_id, friend_contact_id) DO NOTHING"#,
    )
    .bind(referral_id)
    .bind(friend_contact_id)
    .execute(pool)
    .await?;
    // The friend qualified (exactly once: only rows whose qualified_at is still NULL).
    sqlx::query(
        r#"UPDATE campaign_referral_friends
           SET qualified_at = now()
           WHERE referral_id = $1 AND friend_contact_id = $2 AND qualified_at IS NULL"#,
    )
    .bind(referral_id)
    .bind(friend_contact_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The three numbers for ONE referral row, derived from the row and its friend ledger.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ReferralCounts {
    pub clicks: i64,
    pub signups: i64,
    pub qualified: i64,
}

pub async fn referral_counts(
    pool: &PgPool,
    referral_id: &Uuid,
) -> Result<ReferralCounts, AppError> {
    let clicks: i64 =
        sqlx::query_scalar(r#"SELECT click_count::bigint FROM campaign_referrals WHERE id = $1"#)
            .bind(referral_id)
            .fetch_one(pool)
            .await?;
    let (signups, qualified): (i64, i64) = sqlx::query_as(
        r#"SELECT count(*)::bigint,
                  count(*) FILTER (WHERE qualified_at IS NOT NULL)::bigint
           FROM campaign_referral_friends WHERE referral_id = $1"#,
    )
    .bind(referral_id)
    .fetch_one(pool)
    .await?;
    Ok(ReferralCounts {
        clicks,
        signups,
        qualified,
    })
}

/// The share link PLUS the three numbers, for the play page's "share this campaign" affordance.
pub async fn referral_share_payload(
    pool: &PgPool,
    campaign: &crate::db::campaigns::Campaign,
    referral: &CampaignReferral,
) -> Result<(String, ReferralCounts), AppError> {
    let link = referral_share_link(pool, campaign, &referral.referral_code).await?;
    let counts = referral_counts(pool, &referral.id).await?;
    Ok((link, counts))
}

/// The participant-facing share link for one campaign referral: the workspace-scoped
/// `https://<workspace-host>/<path>/r/<code>` when the campaign's workspace has a public address,
/// else the legacy platform link `https://app.incentiveswift.com/c/<slug>?ref=<code>` (which still
/// works). Both short routes resolve host-agnostically, so a custom domain serving the workspace
/// behaves identically.
pub async fn referral_share_link(
    pool: &PgPool,
    campaign: &crate::db::campaigns::Campaign,
    referral_code: &str,
) -> Result<String, AppError> {
    if let Some(workspace_id) = campaign.workspace_id {
        if let Some(addr) = crate::subdomains::address_for_workspace(pool, workspace_id).await? {
            if let Some(sub) = addr.subdomain.as_deref().filter(|s| !s.is_empty()) {
                return Ok(format!(
                    "{}/{}/r/{}",
                    crate::subdomains::url_for(sub),
                    campaign.path.trim_matches('/'),
                    referral_code
                ));
            }
        }
    }
    Ok(format!(
        "{}/c/{}?ref={}",
        crate::email::APP_URL,
        campaign.slug,
        referral_code
    ))
}

/// One row of the per-campaign referral leaderboard (the three numbers plus rank).
#[derive(Debug, sqlx::FromRow)]
struct ReferralListRow {
    referral_id: Uuid,
    referral_code: String,
    clicks: i64,
    points_earned: i32,
    created_at: chrono::DateTime<chrono::Utc>,
    first_name: Option<String>,
    last_name: Option<String>,
    email: Option<String>,
    signups: i64,
    qualified: i64,
}

/// The per-campaign referral leaderboard: every referrer with their three numbers and rank, ordered
/// by confirmed referrals (then joined friends, then earliest) descending. This is THE one function
/// both the REST handler and the MCP tool call, so the two doors can never disagree about the
/// numbers.
pub async fn campaign_referral_list(
    pool: &PgPool,
    campaign_id: &Uuid,
) -> Result<Vec<serde_json::Value>, AppError> {
    let rows: Vec<ReferralListRow> = sqlx::query_as::<_, ReferralListRow>(
        r#"SELECT cr.id AS referral_id, cr.referral_code, cr.click_count::bigint AS clicks,
                  cr.points_earned, cr.created_at,
                  con.first_name, con.last_name, con.email,
                  (SELECT count(*)::bigint FROM campaign_referral_friends f WHERE f.referral_id = cr.id) AS signups,
                  (SELECT count(*)::bigint FROM campaign_referral_friends f WHERE f.referral_id = cr.id AND f.qualified_at IS NOT NULL) AS qualified
           FROM campaign_referrals cr
           LEFT JOIN contacts con ON con.id = cr.referrer_contact_id
           WHERE cr.campaign_id = $1
           ORDER BY qualified DESC, signups DESC, cr.created_at ASC"#,
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let name = match (r.first_name.as_deref(), r.last_name.as_deref()) {
            (Some(f), Some(l)) => format!("{f} {l}"),
            (Some(f), None) => f.to_string(),
            (None, Some(l)) => l.to_string(),
            (None, None) => "\u{2014}".to_string(),
        };
        out.push(serde_json::json!({
            "rank": (i + 1) as i64,
            "referral_id": r.referral_id,
            "referral_code": r.referral_code,
            "referrer_name": name,
            "referrer_email": r.email,
            "clicks": r.clicks,
            "signups": r.signups,
            "qualified": r.qualified,
            "points_earned": r.points_earned,
            "created_at": r.created_at,
        }));
    }
    Ok(out)
}

pub async fn log_referral_credit(
    pool: &PgPool,
    referral_id: &Uuid,
    referrer_contact_id: Option<Uuid>,
    campaign_id: &Uuid,
    entry_id: Option<&Uuid>,
    action_type: &str,
    points_awarded: i32,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO referral_credit_log
           (referral_id, referrer_contact_id, campaign_id, entry_id, action_type, points_awarded)
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(referral_id)
    .bind(referrer_contact_id)
    .bind(campaign_id)
    .bind(entry_id)
    .bind(action_type)
    .bind(points_awarded)
    .execute(pool)
    .await?;

    // Update referrer's total points earned
    sqlx::query(
        r#"UPDATE campaign_referrals SET points_earned = points_earned + $1 WHERE id = $2"#,
    )
    .bind(points_awarded)
    .bind(referral_id)
    .execute(pool)
    .await?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Campaign-Specific Points Balance
// ---------------------------------------------------------------------------

pub async fn upsert_campaign_points<'e, E>(
    executor: E,
    campaign_id: &Uuid,
    contact_id: &Uuid,
    points_to_add: i32,
) -> Result<i32, AppError>
where
    E: sqlx::PgExecutor<'e>,
{
    // Upsert and return new balance.
    //
    // Takes any Postgres executor (pool or transaction) so callers that must award inside the
    // same transaction as their own claim row can do so — `&PgPool` still works, so every
    // pre-existing call site is unchanged.
    let row: (i32,) = sqlx::query_as(
        r#"INSERT INTO campaign_points_balance (campaign_id, contact_id, points_balance, lifetime_points)
           VALUES ($1, $2, $3, GREATEST($3, 0))
           ON CONFLICT (campaign_id, contact_id)
           DO UPDATE SET
               points_balance = campaign_points_balance.points_balance + $3,
               lifetime_points = campaign_points_balance.lifetime_points + GREATEST($3, 0),
               updated_at = now()
           RETURNING points_balance"#
    )
    .bind(campaign_id)
    .bind(contact_id)
    .bind(points_to_add)
    .fetch_one(executor)
    .await?;

    Ok(row.0)
}

pub async fn get_campaign_points(
    pool: &PgPool,
    campaign_id: &Uuid,
    contact_id: &Uuid,
) -> Result<i32, AppError> {
    let result: Option<(i32,)> = sqlx::query_as(
        r#"SELECT points_balance FROM campaign_points_balance
           WHERE campaign_id = $1 AND contact_id = $2"#,
    )
    .bind(campaign_id)
    .bind(contact_id)
    .fetch_optional(pool)
    .await?;

    Ok(result.map(|r| r.0).unwrap_or(0))
}

pub async fn get_campaign_leaderboard(
    pool: &PgPool,
    campaign_id: &Uuid,
    limit: i64,
) -> Result<Vec<(Uuid, Uuid, i32, i32)>, AppError> {
    let rows: Vec<(Uuid, Uuid, i32, i32)> = sqlx::query_as(
        r#"SELECT contact_id, campaign_id, lifetime_points, points_balance
           FROM campaign_points_balance
           WHERE campaign_id = $1 AND lifetime_points > 0
           ORDER BY lifetime_points DESC
           LIMIT $2"#,
    )
    .bind(campaign_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;

    Ok(rows)
}

// ---------------------------------------------------------------------------
// Referral + Earn Stats (for admin)
// ---------------------------------------------------------------------------

#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct ReferralStats {
    pub total_referrals: i64,
    pub total_conversions: i64,
    pub total_points_awarded: i64,
    pub total_clicks: i64,
}

pub async fn get_campaign_referral_stats(
    pool: &PgPool,
    campaign_id: &Uuid,
) -> Result<ReferralStats, AppError> {
    let stats = sqlx::query_as::<_, ReferralStats>(
        r#"SELECT
               COUNT(*)::bigint AS total_referrals,
               COUNT(*) FILTER (WHERE converted)::bigint AS total_conversions,
               COALESCE(SUM(points_earned), 0)::bigint AS total_points_awarded,
               COALESCE(SUM(click_count), 0)::bigint AS total_clicks
           FROM campaign_referrals WHERE campaign_id = $1"#,
    )
    .bind(campaign_id)
    .fetch_one(pool)
    .await?;
    Ok(stats)
}

pub async fn list_campaign_earn_channels(
    pool: &PgPool,
    campaign_id: &Uuid,
) -> Result<Vec<EarnChannel>, AppError> {
    let channels = sqlx::query_as::<_, EarnChannel>(
        r#"SELECT id, account_id, campaign_id, channel_code, label, description,
                  points_per_click, max_clicks_per_contact, redirect_url,
                  verification_type, expected_answer, verification_label, approval_notes,
                  is_active, created_at, updated_at
           FROM earn_channels WHERE campaign_id = $1
           ORDER BY created_at DESC"#,
    )
    .bind(campaign_id)
    .fetch_all(pool)
    .await?;
    Ok(channels)
}
