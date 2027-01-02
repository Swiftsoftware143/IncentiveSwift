//! SMS credit wallet — the ONE place that decides how a text message is paid for, and sends it.
//!
//! David 2026-12-25 (kanban t_3695b751). A workspace texts EITHER with its own Telnyx account
//! (their bill, IncentiveSwift credits untouched) OR with IncentiveSwift credits:
//!
//! * 1 credit = 1 text message.
//! * Each plan's monthly grant is the `credits_monthly` entitlement (features / tier_features),
//!   i.e. DATA the operator sets per plan in the Admin console — nothing here hard-codes an amount.
//!   `-1` is the app's existing unlimited sentinel, `0` means the plan includes none, `N` grants N.
//! * Unused credits carry forward, but the balance never exceeds `ROLLOVER_CAP_MONTHS` months of
//!   grant (2 x grant). Going over the cap is recorded on the ledger as a 0-credit grant row.
//! * Charged on the send: the credit is taken atomically BEFORE the provider call and refunded if
//!   the provider refuses the message — so a refused text is never billed, and two texts racing for
//!   the last credit cannot both win.
//! * An empty wallet refuses with one plain sentence ([`NO_CREDITS_SENTENCE`]).
//!
//! The grant is LAZY and CATCHES UP: [`ensure_monthly_grant`] grants every month since the last
//! recorded grant, up to this month, capping the balance at each step. That is mathematically the
//! same balance as a monthly cron that never missed a tick, so nothing depends on a scheduler
//! being alive — the monthly cron is a convenience (`POST /api/v1/admin/sms/credits/run-grants`).
//!
//! The wallet is the existing credit wallet: `accounts.credits_balance` + `credit_transactions`.
//! Ledger actions owned by this module: [`GRANT_ACTION`], [`SEND_ACTION`], [`REFUND_ACTION`].

use chrono::{DateTime, Datelike, TimeZone, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::state::AppState;

/// One text message costs one credit.
pub const SMS_COST: i32 = 1;
/// Unused credits roll over, but never more than this many months of grant.
pub const ROLLOVER_CAP_MONTHS: i32 = 2;

pub const GRANT_ACTION: &str = "sms_credit_grant";
pub const SEND_ACTION: &str = "sms_send";
pub const REFUND_ACTION: &str = "sms_refund";
/// The ledger action for an operator's manual credit grant (admin adds credits to any account).
/// Distinct from [`GRANT_ACTION`] (the monthly grant) and [`PURCHASE_ACTION`] (a paid pack) on
/// purpose: it is an audited admin grant (who/when/why/amount) and is NOT subject to the 2x
/// rollover cap — the operator decided the number, so nothing is silently dropped.
pub const ADMIN_GRANT_ACTION: &str = "sms_credit_admin_grant";

/// The ledger action for the automatic PORTFOLIO COMP grant (kanban t_90368bb5, David
/// 2026-12-26): one row per account per month, on top of the plan's monthly grant, admin-funded
/// (the portfolio tenant is not invoiced for it). Distinct from [`GRANT_ACTION`] so the customer
/// can tell a plan grant from a comp grant in the ledger.
pub const COMP_ACTION: &str = "sms_credit_comp";

/// `admin_settings` key holding the portfolio comp setting — DATA, never code:
/// `{"enabled": true|false, "credits_per_month": N}`. An absent row means switched off.
pub const PORTFOLIO_COMP_KEY: &str = "sms_portfolio_comp";

/// The plain refusal when a credits-mode wallet is empty. ONE constant so the API, the send path
/// and the console screen print the same sentence. The wording is the card's (t_3695b751).
pub const NO_CREDITS_SENTENCE: &str =
    "You have run out of text credits — top up or connect your own Telnyx account.";

/// own_key mode with no key stored on the workspace.
pub const NO_KEY_SENTENCE: &str =
    "Connect your own Telnyx account in Integrations to send texts, or switch back to IncentiveSwift credits on the Texting screen.";

/// own_key mode with a key but no sending number saved beside it.
pub const NO_FROM_NUMBER_OWN: &str =
    "Your Telnyx account has no sending number saved yet. Add the number you text from under Integrations -> Telnyx SMS.";

/// The installation has no platform sending credential (operator-side gap). Never leaks detail.
pub const PLATFORM_NOT_READY_SENTENCE: &str =
    "Texting is not switched on for this installation yet. Please contact support.";

/// The fraction of the monthly grant below which a low-balance alert fires, as a whole percent.
pub const ALERT_FRACTION_PERCENT: i64 = 20;

/// The alert threshold when the plan grants no monthly credits (pack-only / Free = 0): 10 credits.
pub const PACK_ONLY_ALERT_THRESHOLD: i64 = 10;

/// The default alert threshold for a monthly grant: 20% of the grant, at least 1 credit.
pub fn default_alert_threshold(grant: i64) -> i64 {
    if grant > 0 {
        (grant * ALERT_FRACTION_PERCENT / 100).max(1)
    } else {
        PACK_ONLY_ALERT_THRESHOLD
    }
}

/// The low-balance banner sentence — ONE constant so the API and the console print the same words.
/// The card's wording (t_3695b751 follow-on): the number is the live balance, and the sentence never
/// names the platform's provider (Telnyx) — it names the customer's OWN account as the alternative.
pub fn low_balance_banner(balance: i64) -> String {
    if balance == 1 {
        "You have 1 text credit left. Buy a pack, connect your own account, or wait for next month's grant."
            .to_string()
    } else {
        format!(
            "You have {balance} text credits left. Buy a pack, connect your own account, or wait for next month's grant."
        )
    }
}

/// The rollover-cap banner sentence (kanban t_96097172): this month's grant added nothing because
/// the balance was already at the 2-month cap. One constant, so the API, the console and the email
/// say the same thing. Names no provider — the reader's own account is the alternative.
pub fn cap_hit_banner(cap: i64) -> String {
    format!(
        "This month's grant added nothing: your balance is already at or above the {cap}-credit cap (two months of credits). Spend some texts and next month's grant will fit."
    )
}

/// Telnyx host. Overridable ONLY by the process environment (`TELNYX_API_BASE`) so a proof harness
/// can point the one outbound transport at a stub without a code change; production leaves it unset.
pub fn telnyx_messages_url() -> String {
    let base = std::env::var("TELNYX_API_BASE")
        .ok()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| "https://api.telnyx.com".to_string());
    format!("{}/v2/messages", base.trim().trim_end_matches('/'))
}

// ── months ───────────────────────────────────────────────────────────────────────────────────────

/// `YYYY-MM` (UTC) — the ledger reference_id of a monthly grant row.
pub fn period_of(t: DateTime<Utc>) -> String {
    format!("{:04}-{:02}", t.year(), t.month())
}

fn parse_period(p: &str) -> Option<(i32, u32)> {
    let (y, m) = p.split_once('-')?;
    let y: i32 = y.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    if !(1..=12).contains(&m) || !(2000..=2200).contains(&y) {
        return None;
    }
    Some((y, m))
}

/// The month after `p` as `YYYY-MM`.
fn next_period(p: &str) -> Option<String> {
    let (y, m) = parse_period(p)?;
    if m == 12 {
        Some(format!("{:04}-01", y + 1))
    } else {
        Some(format!("{:04}-{:02}", y, m + 1))
    }
}

/// First instant of the following month, UTC — when the next monthly grant lands.
pub fn next_grant_at(now: DateTime<Utc>) -> DateTime<Utc> {
    let (y, m) = if now.month() == 12 {
        (now.year() + 1, 1)
    } else {
        (now.year(), now.month() + 1)
    };
    Utc.with_ymd_and_hms(y, m, 1, 0, 0, 0)
        .single()
        .unwrap_or(now)
}

fn month_start(now: DateTime<Utc>) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .unwrap_or(now)
}

// ── the plan's monthly grant (DATA) ──────────────────────────────────────────────────────────────

/// The plan's monthly credit grant for this account, straight from the entitlement model that the
/// Admin console writes (`features::credit_limit`). -1 unlimited, 0 none, N credits.
pub async fn plan_monthly_grant(pool: &PgPool, account_id: Uuid) -> Result<i64, String> {
    crate::features::credit_limit(pool, account_id, crate::features::CREDIT_MONTHLY_KEY)
        .await
        .map_err(|e| format!("plan grant read failed: {e}"))
}

/// Rollover cap in credits: 2 months of everything granted each month. When the account also gets
/// a portfolio comp grant the cap counts it — 2 x (plan grant + comp grant) — so the one rule
/// ("unused credits roll over, up to two months of credits") stays true (David, 2026-12-26).
/// 0 when the plan grant is unlimited (an unlimited wallet has nothing to cap).
pub fn rollover_cap_including(grant: i64, comp: i64) -> i64 {
    if grant < 0 {
        return 0;
    }
    let monthly = grant.max(0) + comp.max(0);
    if monthly > 0 {
        monthly * ROLLOVER_CAP_MONTHS as i64
    } else {
        0
    }
}

/// Rollover cap in credits: 2 months of the plan grant alone (no comp grant).
pub fn rollover_cap(grant: i64) -> i64 {
    rollover_cap_including(grant, 0)
}

// ── the portfolio comp grant (DATA: admin_settings.sms_portfolio_comp) ──────────────────────────

/// The operator's portfolio comp setting, read from `admin_settings.sms_portfolio_comp`.
/// An absent row means switched off — nothing is comped until an operator turns it on.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Default)]
pub struct PortfolioCompSetting {
    pub enabled: bool,
    pub credits_per_month: i64,
}

/// Read `admin_settings.sms_portfolio_comp` (DATA — the operator sets it on the Texting screen).
pub async fn portfolio_comp_setting(pool: &PgPool) -> Result<PortfolioCompSetting, String> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM admin_settings WHERE key = $1")
            .bind(PORTFOLIO_COMP_KEY)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("portfolio comp setting read failed: {e}"))?;
    let Some(v) = value else {
        return Ok(PortfolioCompSetting::default());
    };
    Ok(PortfolioCompSetting {
        enabled: v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(false),
        credits_per_month: v
            .get("credits_per_month")
            .and_then(|n| n.as_i64())
            .unwrap_or(0)
            .max(0),
    })
}

/// Is this account one of the portfolio companies? The population is
/// `portfolio_companies.account_id` — the table the hub writes and the same one `plan_seating`
/// seats on the top tier. The `accounts.is_portfolio` flag is NOT the authority: it is also set
/// on the operator's own workspace and on David's login account (kanban t_90368bb5).
///
/// `portfolio_companies` is FORCE RLS, so this read runs in the SERVICE scope: who is comped is
/// the system's decision, never one tenant's view of the table.
pub async fn is_portfolio_account(pool: &PgPool, account_id: Uuid) -> Result<bool, String> {
    crate::db::scope::service_scope(async {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM portfolio_companies WHERE account_id = $1)",
        )
        .bind(account_id)
        .fetch_one(pool)
        .await
    })
    .await
    .map_err(|e| format!("portfolio lookup failed: {e}"))
}

/// The monthly comp grant this account is owed: 0 unless the setting is enabled AND the account
/// parents a portfolio company. DATA-only: the number comes from `admin_settings.sms_portfolio_comp`.
pub async fn portfolio_comp_for(pool: &PgPool, account_id: Uuid) -> Result<i64, String> {
    let setting = portfolio_comp_setting(pool).await?;
    if !setting.enabled || setting.credits_per_month <= 0 {
        return Ok(0);
    }
    if !is_portfolio_account(pool, account_id).await? {
        return Ok(0);
    }
    Ok(setting.credits_per_month)
}

/// The months a ledger action still owes, in order: everything after the last recorded row for
/// `action`, up to and including `current`. With nothing on record the first month is `current`
/// (a new wallet is never back-paid for months before the feature existed).
async fn due_periods(
    pool: &PgPool,
    account_id: Uuid,
    action: &str,
    current: &str,
) -> Result<Vec<String>, String> {
    let last: Option<String> = sqlx::query_scalar::<_, Option<String>>(
        "SELECT max(reference_id) FROM credit_transactions
          WHERE account_id = $1 AND action = $2 AND reference_type = 'month'",
    )
    .bind(account_id)
    .bind(action)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("grant read failed: {e}"))?
    .flatten();

    let mut due: Vec<String> = Vec::new();
    match last.as_deref().and_then(parse_period) {
        Some(_) => {
            let mut cursor = last.clone().unwrap_or_default();
            for _ in 0..120 {
                let Some(next) = next_period(&cursor) else {
                    break;
                };
                if next.as_str() > current {
                    break;
                }
                due.push(next.clone());
                cursor = next;
            }
        }
        None => due.push(current.to_string()),
    }
    Ok(due)
}

/// The balance after one monthly grant: it may top a balance UP to the rollover cap, and it must
/// never pull one DOWN.
///
/// A balance can legitimately sit ABOVE the cap — an operator's admin grant
/// ([`admin_grant_credits`]) and a credit-pack purchase are both outside the rollover rule. The
/// old `min(balance + grant, cap)` clamped those down to the cap, so the monthly grant silently
/// destroyed credits the operator had just given (measured live: a 10,000-credit admin grant was
/// cut to the 1,000-credit cap the moment the workspace next opened the Texting screen, kanban
/// t_36c4cedb). `max(balance, ..)` keeps a grant that fits at the cap and a balance above it
/// exactly where it is.
pub fn granted_balance(balance: i64, grant: i64, cap: i64) -> i64 {
    std::cmp::max(balance, std::cmp::min(balance + grant, cap))
}

// ── the monthly grant ────────────────────────────────────────────────────────────────────────────

/// Credit every monthly grant that is due and not yet recorded, up to and including `now`'s month.
/// Idempotent by construction: the ledger's partial unique index
/// (`credit_transactions_sms_grant_uidx`, one row per account per month) decides a grant has
/// already happened, and the balance update happens ONLY for the row that actually inserted.
/// Returns the credits added.
pub async fn ensure_monthly_grant(
    pool: &PgPool,
    account_id: Uuid,
    now: DateTime<Utc>,
) -> Result<i64, String> {
    let grant = plan_monthly_grant(pool, account_id).await?;
    if grant <= 0 {
        // -1 = unlimited (nothing to grant, never runs out) | 0 = the plan includes none.
        return Ok(0);
    }
    let current = period_of(now);
    // Which months are due? Everything after the last recorded grant, up to this month. With no
    // grant on record the first grant is THIS month (a new wallet is not back-paid for months
    // before the feature existed).
    let due = due_periods(pool, account_id, GRANT_ACTION, &current).await?;
    if due.is_empty() {
        return Ok(0);
    }

    // The cap counts a portfolio comp grant too (David 2026-12-26): 2 x (plan + comp).
    let comp = match portfolio_comp_for(pool, account_id).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(account_id = %account_id, error = %e, "portfolio comp lookup failed — capping on the plan grant alone");
            0
        }
    };
    let cap = rollover_cap_including(grant, comp);
    let mut added: i64 = 0;

    for period in due {
        let mut tx = pool
            .begin()
            .await
            .map_err(|e| format!("grant tx failed: {e}"))?;

        // Lock the wallet row so two readers of the same account cannot both compute a balance
        // from the same starting point.
        let balance: i32 =
            sqlx::query_scalar("SELECT credits_balance FROM accounts WHERE id = $1 FOR UPDATE")
                .bind(account_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| format!("grant balance read failed: {e}"))?;

        let new_balance = granted_balance(balance as i64, grant, cap);
        let delta = (new_balance - balance as i64).max(0) as i32;
        let description = if delta > 0 {
            format!(
                "Monthly text-message credits for {period}: {grant} granted; balance is now {new_balance} (unused credits roll over, up to {cap})."
            )
        } else {
            format!(
                "Monthly text-message credits for {period}: {grant} granted, but the balance is already at or above the {cap} rollover cap, so nothing was added."
            )
        };

        let inserted: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO credit_transactions
                (account_id, amount, balance_after, action, reference_type, reference_id, description)
             VALUES ($1, $2, $3, $4, 'month', $5, $6)
             ON CONFLICT (account_id, reference_id) WHERE action = 'sms_credit_grant' DO NOTHING
             RETURNING id",
        )
        .bind(account_id)
        .bind(delta)
        .bind(new_balance as i32)
        .bind(GRANT_ACTION)
        .bind(&period)
        .bind(&description)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("grant ledger write failed: {e}"))?;

        if inserted.is_some() {
            sqlx::query(
                "UPDATE accounts SET credits_balance = $1, updated_at = now() WHERE id = $2",
            )
            .bind(new_balance as i32)
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("grant balance write failed: {e}"))?;
            added += delta as i64;
        }
        tx.commit()
            .await
            .map_err(|e| format!("grant commit failed: {e}"))?;

        // A grant that inserted a ZERO-credit row was dropped at the rollover cap (kanban
        // t_96097172). Tell the owner once for this period — the ledger row alone is only read by
        // somebody who opens the screen. After the commit, and best-effort: an alert must never
        // fail a grant.
        if inserted.is_some() && delta == 0 {
            if let Err(e) =
                maybe_alert_cap_hit(pool, account_id, &period, balance as i64, grant, cap).await
            {
                tracing::warn!(account_id = %account_id, error = %e, "rollover-cap alert failed");
            }
        }
    }

    Ok(added)
}

/// Credit every PORTFOLIO COMP month that is due and not yet recorded, up to `now`'s month
/// (kanban t_90368bb5, David 2026-12-26).
///
/// Same idiom as [`ensure_monthly_grant`]: the partial unique index
/// (`credit_transactions_sms_comp_uidx`, one row per account per month) is the once-per-month
/// guard, the wallet row is locked `FOR UPDATE`, and only the row that actually inserted moves
/// the balance. The cap counts the comp — 2 x (plan grant + comp grant) — so a month's comp that
/// lands on a full wallet is recorded as a 0-credit row rather than silently dropped.
///
/// Only a portfolio company (`portfolio_companies.account_id`) with the operator setting switched
/// on is comped; every other account gets `Ok(0)` and no ledger row. Returns the credits added.
pub async fn ensure_portfolio_comp_grant(
    pool: &PgPool,
    account_id: Uuid,
    now: DateTime<Utc>,
) -> Result<i64, String> {
    let comp = portfolio_comp_for(pool, account_id).await?;
    if comp <= 0 {
        return Ok(0);
    }
    let grant = plan_monthly_grant(pool, account_id).await.unwrap_or(0);
    let cap = rollover_cap_including(grant, comp);
    let current = period_of(now);
    let due = due_periods(pool, account_id, COMP_ACTION, &current).await?;
    if due.is_empty() {
        return Ok(0);
    }

    let mut added: i64 = 0;
    for period in due {
        let mut tx = pool
            .begin()
            .await
            .map_err(|e| format!("comp grant tx failed: {e}"))?;

        let balance: i32 =
            sqlx::query_scalar("SELECT credits_balance FROM accounts WHERE id = $1 FOR UPDATE")
                .bind(account_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| format!("comp grant balance read failed: {e}"))?;

        let new_balance = granted_balance(balance as i64, comp, cap);
        let delta = (new_balance - balance as i64).max(0) as i32;
        let description = if delta > 0 {
            format!(
                "Portfolio credit — {comp} text-message credits added at no charge for {period}; balance is now {new_balance} (unused credits roll over, up to {cap})."
            )
        } else {
            format!(
                "Portfolio credit — {comp} text-message credits allocated at no charge for {period}, but the balance is already at or above the {cap} rollover cap, so nothing was added."
            )
        };

        let inserted: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO credit_transactions
                (account_id, amount, balance_after, action, reference_type, reference_id, description)
             VALUES ($1, $2, $3, $4, 'month', $5, $6)
             ON CONFLICT (account_id, reference_id) WHERE action = 'sms_credit_comp' DO NOTHING
             RETURNING id",
        )
        .bind(account_id)
        .bind(delta)
        .bind(new_balance as i32)
        .bind(COMP_ACTION)
        .bind(&period)
        .bind(&description)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("comp grant ledger write failed: {e}"))?;

        if inserted.is_some() {
            sqlx::query(
                "UPDATE accounts SET credits_balance = $1, updated_at = now() WHERE id = $2",
            )
            .bind(new_balance as i32)
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("comp grant balance write failed: {e}"))?;
            added += delta as i64;
        }
        tx.commit()
            .await
            .map_err(|e| format!("comp grant commit failed: {e}"))?;
    }

    Ok(added)
}

/// Apply every grant this account is owed for `now`'s month: the plan's monthly grant, then the
/// portfolio comp grant. Returns the credits added in total. The plan grant failure is returned
/// (it is the wallet's core grant); a comp-grant failure is logged and never fails the read or
/// the send — the comp is extra, and the next read retries it.
pub async fn ensure_grants(
    pool: &PgPool,
    account_id: Uuid,
    now: DateTime<Utc>,
) -> Result<i64, String> {
    let plan = ensure_monthly_grant(pool, account_id, now).await?;
    let comp = match ensure_portfolio_comp_grant(pool, account_id, now).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(account_id = %account_id, error = %e, "portfolio comp grant could not be applied");
            0
        }
    };
    Ok(plan + comp)
}

// ── charging ─────────────────────────────────────────────────────────────────────────────────────

/// What the charge did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChargeOutcome {
    /// One credit taken; `balance_after` is the wallet after the debit.
    Charged { balance_after: i32 },
    /// The plan's grant is unlimited (-1): the text costs nothing.
    Unlimited,
}

#[derive(Debug)]
pub enum ChargeError {
    /// The wallet is empty — the caller answers [`NO_CREDITS_SENTENCE`].
    NoCredits,
    /// This team seat has spent its own monthly credit allowance (`limits.monthly_credits`), which
    /// the workspace owner set on the seat. The workspace wallet may still hold credits.
    MemberLimit {
        limit: i64,
    },
    Db(String),
}

/// Take one credit for a text message. Atomic: the `WHERE credits_balance >= 1` guard means two
/// concurrent sends for the last credit cannot both succeed, and the ledger row is written in the
/// same transaction as the balance.
pub async fn charge_text(
    pool: &PgPool,
    account_id: Uuid,
    to: &str,
) -> Result<ChargeOutcome, ChargeError> {
    let grant = plan_monthly_grant(pool, account_id)
        .await
        .map_err(ChargeError::Db)?;
    if grant < 0 {
        return Ok(ChargeOutcome::Unlimited);
    }

    // TEAM SEAT LIMIT (David, 2027-01-02): a member's own monthly credit allowance —
    // `limits.monthly_credits` counts the credits THIS seat spent since the month began.
    let member_id: Option<Uuid> = crate::team_ctx::current_member().map(|m| m.member_id);
    if let Some(m) = crate::team_ctx::current_member() {
        if let Some(limit) = crate::team_ctx::limit_of(&m.limits, "monthly_credits") {
            if limit > 0 {
                let spent: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(sum(-amount), 0)::bigint FROM credit_transactions
                      WHERE member_id = $1 AND amount < 0
                        AND created_at >= date_trunc('month', now())",
                )
                .bind(m.member_id)
                .fetch_one(pool)
                .await
                .map_err(|e| ChargeError::Db(format!("member credit count failed: {e}")))?;
                if spent + SMS_COST as i64 > limit {
                    return Err(ChargeError::MemberLimit { limit });
                }
            }
        }
    }

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ChargeError::Db(format!("charge tx failed: {e}")))?;

    let after: Option<i32> = sqlx::query_scalar(
        "UPDATE accounts
            SET credits_balance = credits_balance - $2,
                credits_lifetime_used = credits_lifetime_used + $2,
                updated_at = now()
          WHERE id = $1 AND credits_balance >= $2
          RETURNING credits_balance",
    )
    .bind(account_id)
    .bind(SMS_COST)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| ChargeError::Db(format!("charge balance write failed: {e}")))?;

    let Some(balance_after) = after else {
        return Err(ChargeError::NoCredits);
    };

    sqlx::query(
        "INSERT INTO credit_transactions
            (account_id, amount, balance_after, action, reference_type, reference_id, description, member_id)
         VALUES ($1, $2, $3, $4, 'sms', $5, $6, $7)",
    )
    .bind(account_id)
    .bind(-SMS_COST)
    .bind(balance_after)
    .bind(SEND_ACTION)
    .bind(to)
    .bind(format!("Text message to {to}"))
    .bind(member_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| ChargeError::Db(format!("charge ledger write failed: {e}")))?;

    tx.commit()
        .await
        .map_err(|e| ChargeError::Db(format!("charge commit failed: {e}")))?;

    // The debit may have just crossed the low-balance threshold. Fire the once-per-period email if
    // so. A failure here is logged and swallowed: an alert problem must never block a text.
    if let Err(e) = maybe_alert_low_balance(pool, account_id, balance_after as i64).await {
        tracing::warn!(account_id = %account_id, error = %e, "low-balance alert check failed after a charge");
    }

    Ok(ChargeOutcome::Charged { balance_after })
}

/// Give back the credit for a text the provider refused (or that could not be delivered to it).
/// Best-effort by design: the caller is already on an error path and logs a failure here.
pub async fn refund_text(
    pool: &PgPool,
    account_id: Uuid,
    to: &str,
    reason: &str,
) -> Result<(), String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("refund tx failed: {e}"))?;

    let balance: i32 =
        sqlx::query_scalar("SELECT credits_balance FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(account_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("refund balance read failed: {e}"))?;
    let new_balance = balance + SMS_COST;

    sqlx::query(
        "UPDATE accounts
            SET credits_balance = $2,
                credits_lifetime_used = GREATEST(credits_lifetime_used - $3, 0),
                updated_at = now()
          WHERE id = $1",
    )
    .bind(account_id)
    .bind(new_balance)
    .bind(SMS_COST)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("refund balance write failed: {e}"))?;

    sqlx::query(
        "INSERT INTO credit_transactions
            (account_id, amount, balance_after, action, reference_type, reference_id, description)
         VALUES ($1, $2, $3, $4, 'sms', $5, $6)",
    )
    .bind(account_id)
    .bind(SMS_COST)
    .bind(new_balance)
    .bind(REFUND_ACTION)
    .bind(to)
    .bind(format!("Refund for the text to {to}: {reason}"))
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("refund ledger write failed: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("refund commit failed: {e}"))?;
    Ok(())
}

// ── credentials ──────────────────────────────────────────────────────────────────────────────────

/// Which way a text will be paid for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayMode {
    /// The workspace's own Telnyx account: their bill, credits untouched.
    OwnKey,
    /// IncentiveSwift credits, one per text, sent through the installation's Telnyx credential.
    Credits,
    /// No workspace (a carrier-required STOP/HELP confirmation): the installation's credential,
    /// never charged.
    Platform,
}

impl PayMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PayMode::OwnKey => "own_key",
            PayMode::Credits => "credits",
            PayMode::Platform => "platform",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            PayMode::OwnKey => "My own Telnyx account",
            PayMode::Credits => "IncentiveSwift credits",
            PayMode::Platform => "IncentiveSwift",
        }
    }
}

/// A decrypted, ready-to-use sending credential.
#[derive(Clone)]
pub struct ResolvedSender {
    pub api_key: String,
    pub from_number: String,
    pub mode: PayMode,
}

pub async fn decrypt_key(pool: &PgPool, stored: &str) -> Result<String, String> {
    let key = crate::security::provider_key_crypto::decrypt_from_storage(pool, stored.trim())
        .await
        .map_err(|e| format!("provider key decrypt failed: {e}"))?;
    if key.trim().is_empty() {
        return Err("provider key is empty".to_string());
    }
    Ok(key)
}

fn from_number_of(meta: &Option<serde_json::Value>) -> String {
    meta.as_ref()
        .and_then(|m| m.get("from_number"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// The installation's own Telnyx credential: an active `telnyx_sms` row on an ADMIN workspace
/// (today the only telnyx_sms row there is, the one every send already used). Derived from the
/// account's role, not from a marker on the row, so re-saving the key in Integrations can never
/// silently drop the platform credential.
///
/// Returns the decrypted api_key and the key's OWN `from_number` from metadata — which may be
/// empty. The caller decides whether an empty from_number is fatal (the number pass-over lets a
/// workspace text from an ASSIGNED number instead, so the key itself needs no number).
async fn platform_credential(pool: &PgPool) -> Result<(String, String), String> {
    let row: Option<(String, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT pk.api_key, pk.metadata
           FROM provider_keys pk
           JOIN accounts a ON a.id = pk.account_id
          WHERE pk.provider = 'telnyx_sms'
            AND pk.is_active = true
            AND a.role IN ('admin', 'super_admin')
          ORDER BY pk.created_at ASC
          LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("platform credential read failed: {e}"))?;

    let Some((stored, meta)) = row else {
        return Err(PLATFORM_NOT_READY_SENTENCE.to_string());
    };
    let api_key = decrypt_key(pool, &stored).await?;
    let from_number = from_number_of(&meta);
    Ok((api_key, from_number))
}

/// The platform sender for carrier-required confirmations (no workspace): the key's OWN number is
/// the sender, so it must be present.
async fn platform_sender(pool: &PgPool) -> Result<ResolvedSender, String> {
    let (api_key, from_number) = platform_credential(pool).await?;
    if from_number.is_empty() {
        tracing::warn!(
            "SMS platform credential has no from_number in metadata — a text cannot leave until one is stored (Integrations -> Telnyx SMS)"
        );
        return Err(PLATFORM_NOT_READY_SENTENCE.to_string());
    }
    Ok(ResolvedSender {
        api_key,
        from_number,
        mode: PayMode::Platform,
    })
}

/// A workspace's own Telnyx credential.
async fn own_sender(pool: &PgPool, account_id: Uuid) -> Result<ResolvedSender, String> {
    let row: Option<(String, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT api_key, metadata FROM provider_keys
          WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true
          ORDER BY updated_at DESC
          LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("workspace credential read failed: {e}"))?;

    let Some((stored, meta)) = row else {
        return Err(NO_KEY_SENTENCE.to_string());
    };
    let from_number = from_number_of(&meta);
    if from_number.is_empty() {
        return Err(NO_FROM_NUMBER_OWN.to_string());
    }
    let api_key = decrypt_key(pool, &stored).await?;
    Ok(ResolvedSender {
        api_key,
        from_number,
        mode: PayMode::OwnKey,
    })
}

/// The workspace's chosen texting mode (`accounts.sms_mode`).
pub async fn account_mode(pool: &PgPool, account_id: Uuid) -> Result<String, String> {
    let mode: Option<String> = sqlx::query_scalar("SELECT sms_mode FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("sms_mode read failed: {e}"))?
        .flatten();
    Ok(mode.unwrap_or_else(|| "credits".to_string()))
}

/// Does this workspace have its own active Telnyx key stored?
pub async fn has_own_key(pool: &PgPool, account_id: Uuid) -> Result<bool, String> {
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM provider_keys
          WHERE account_id = $1 AND provider = 'telnyx_sms' AND is_active = true",
    )
    .bind(account_id)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("own key check failed: {e}"))?;
    Ok(n > 0)
}

// ── low-balance alerts (kanban t_3695b751 follow-on) ────────────────────────────────────────────

/// The workspace's effective alert threshold: its own override (`accounts.sms_alert_threshold`), or
/// the default (20% of the monthly grant, or 10 credits when the plan grants none). `grant` is the
/// value `plan_monthly_grant` already resolved.
pub async fn alert_threshold_for(
    pool: &PgPool,
    account_id: Uuid,
    grant: i64,
) -> Result<i64, String> {
    let overridden: Option<i32> =
        sqlx::query_scalar("SELECT sms_alert_threshold FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("alert threshold read failed: {e}"))?
            .flatten();
    Ok(overridden
        .map(i64::from)
        .unwrap_or_else(|| default_alert_threshold(grant)))
}

/// Fire the once-per-period low-balance email when a credits-mode workspace is at or below its
/// threshold. Returns true when THIS call sent the email.
///
/// Idempotency is the `accounts.sms_alert_sent_period` claim: the UPDATE below sets the current
/// `YYYY-MM` only when it differs, and only the call that actually changed the row sends. Two
/// readers racing for the first email both observe the claim and exactly one sends — never a
/// second on every text. The email goes through the app's own mail path and never names the
/// platform's provider (the body says "connect your own account", the customer's own bill).
pub async fn maybe_alert_low_balance(
    pool: &PgPool,
    account_id: Uuid,
    balance: i64,
) -> Result<bool, String> {
    // BYO-key mode is never alerted: the workspace pays its own provider bill, its balance here is
    // untouched, so "low balance" would be a lie about money it never holds.
    if account_mode(pool, account_id).await? != "credits" {
        return Ok(false);
    }
    let grant = plan_monthly_grant(pool, account_id).await?;
    // Unlimited plans never run low.
    if grant < 0 {
        return Ok(false);
    }
    let threshold = alert_threshold_for(pool, account_id, grant).await?;
    // At or below threshold, but still holding at least one credit: the EMPTY wallet has its own
    // refusal sentence and needs no email. The 1-credit state IS the last-text warning.
    if balance > threshold || balance < 1 {
        return Ok(false);
    }

    let period = period_of(Utc::now());
    let claimed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE accounts
            SET sms_alert_sent_period = $2, updated_at = now()
          WHERE id = $1 AND (sms_alert_sent_period IS DISTINCT FROM $2)
          RETURNING id",
    )
    .bind(account_id)
    .bind(&period)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("alert claim failed: {e}"))?;

    if claimed.is_none() {
        return Ok(false);
    }

    let (to, name): (String, Option<String>) =
        sqlx::query_as("SELECT email, name FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .map_err(|e| format!("alert recipient read failed: {e}"))?;

    let vars = serde_json::json!({
        "name": name.unwrap_or_default(),
        "balance": balance,
        "threshold": threshold,
    });
    // The period is already claimed; a send failure is logged, not retried (an error here must
    // never turn into a storm of retries, and record_last_send already wrote an honest history row).
    if let Err(e) =
        crate::email::send_template_email(pool, Some(account_id), &to, "sms_low_balance", &vars)
            .await
    {
        tracing::warn!(account_id = %account_id, error = %e, "low-balance SMS alert email failed");
    }
    Ok(true)
}

/// Fire the once-per-period ROLLOVER-CAP email (kanban t_96097172).
///
/// Called from [`ensure_monthly_grant`] at the exact moment a 0-credit grant row is inserted: the
/// month's credits were granted on paper and dropped because the balance was already at the
/// 2-month cap. The insert is itself once per account per month (the partial unique index), and
/// the `sms_cap_alert_period` claim below is the second lock — only the call that changed the row
/// sends, so a read racing the grant can never mail twice.
///
/// BYO-key mode is not alerted: its balance is untouched by the grant and the cap is irrelevant.
/// Returns true when THIS call sent the email.
pub async fn maybe_alert_cap_hit(
    pool: &PgPool,
    account_id: Uuid,
    period: &str,
    balance: i64,
    grant: i64,
    cap: i64,
) -> Result<bool, String> {
    if account_mode(pool, account_id).await? != "credits" {
        return Ok(false);
    }
    let claimed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE accounts
            SET sms_cap_alert_period = $2, updated_at = now()
          WHERE id = $1 AND (sms_cap_alert_period IS DISTINCT FROM $2)
          RETURNING id",
    )
    .bind(account_id)
    .bind(period)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("cap-alert claim failed: {e}"))?;

    if claimed.is_none() {
        return Ok(false);
    }

    let (to, name): (String, Option<String>) =
        sqlx::query_as("SELECT email, name FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .map_err(|e| format!("cap-alert recipient read failed: {e}"))?;

    let vars = serde_json::json!({
        "name": name.unwrap_or_default(),
        "balance": balance,
        "grant": grant,
        "cap": cap,
        "period": period,
    });
    if let Err(e) =
        crate::email::send_template_email(pool, Some(account_id), &to, "sms_cap_hit", &vars).await
    {
        tracing::warn!(account_id = %account_id, error = %e, "rollover-cap SMS alert email failed");
    }
    Ok(true)
}

// ── assigned numbers (number pass-over, kanban t_3695b751) ──────────────────────────────────────

/// A phone number the operator bought on the fleet Telnyx account and assigned to a workspace. It
/// carries NO price: numbers are passed at cost (the operator's Telnyx bill is theirs).
#[derive(Debug, Clone, serde::Serialize)]
pub struct AssignedNumber {
    pub id: Uuid,
    pub number: String,
    pub messaging_profile_id: Option<String>,
    pub label: Option<String>,
    pub active: bool,
    pub assigned_at: DateTime<Utc>,
}

/// The workspace's active assigned number (the one it texts FROM in credits mode), if any.
pub async fn assigned_number(
    pool: &PgPool,
    account_id: Uuid,
) -> Result<Option<AssignedNumber>, String> {
    let row: Option<(
        Uuid,
        String,
        Option<String>,
        Option<String>,
        bool,
        DateTime<Utc>,
    )> = sqlx::query_as(
        "SELECT id, number, messaging_profile_id, label, active, assigned_at
               FROM sms_numbers
              WHERE account_id = $1 AND active = true
              ORDER BY assigned_at DESC
              LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("assigned number read failed: {e}"))?;

    Ok(row.map(
        |(id, number, messaging_profile_id, label, active, assigned_at)| AssignedNumber {
            id,
            number,
            messaging_profile_id,
            label,
            active,
            assigned_at,
        },
    ))
}

/// The account that owns a RECEIVING number — inbound routing looks up the NUMBER, never the key
/// (several workspaces share the installation's Telnyx key, so a key cannot say whose number it is).
///
/// Two places hold a workspace's receiving number, and BOTH are matched on the digits only (a
/// number arrives as `+1306…` or `1306…` depending on the caller):
///   1. `sms_numbers` — the fleet number the operator assigned to a credits-mode workspace;
///   2. `provider_keys.metadata.from_number` — a BYOK (`own_key`) workspace's OWN Telnyx number
///      (kanban t_09bcb6fd). Without arm 2 an inbound reply on a BYOK number resolved to no
///      workspace, so a STOP/HELP reply went out on the platform credential and the chat/campaign
///      arms could not attribute the message to the workspace the number belongs to.
///
/// The assigned fleet number wins when both could match: it is an explicit operator assignment.
pub async fn account_for_number(pool: &PgPool, number: &str) -> Result<Option<Uuid>, String> {
    let digits: String = number.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return Ok(None);
    }

    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT account_id FROM sms_numbers
          WHERE active = true
            AND regexp_replace(number, '[^0-9]', '', 'g') = $1
          ORDER BY assigned_at DESC
          LIMIT 1",
    )
    .bind(&digits)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("number lookup failed: {e}"))?;
    if id.is_some() {
        return Ok(id);
    }

    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT account_id FROM provider_keys
          WHERE provider = 'telnyx_sms' AND is_active = true
            AND regexp_replace(COALESCE(metadata->>'from_number', ''), '[^0-9]', '', 'g') = $1
          ORDER BY updated_at DESC
          LIMIT 1",
    )
    .bind(&digits)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("BYOK number lookup failed: {e}"))?;
    Ok(id)
}

/// Resolve the credential + pay mode for one send. `None` = no workspace (compliance confirmation).
pub async fn resolve_sender(
    pool: &PgPool,
    account_id: Option<Uuid>,
) -> Result<ResolvedSender, String> {
    let Some(account_id) = account_id else {
        return platform_sender(pool).await;
    };
    match account_mode(pool, account_id).await?.as_str() {
        "own_key" => own_sender(pool, account_id).await,
        _ => {
            let (api_key, mut from_number) = platform_credential(pool).await?;
            // Number pass-over: the workspace texts FROM its assigned fleet number, not the key's.
            // The key carries no number of its own on purpose — a number is assigned per workspace.
            if let Some(n) = assigned_number(pool, account_id).await? {
                from_number = n.number;
            }
            if from_number.is_empty() {
                return Err(
                    "No sending number is assigned to this workspace yet. Please contact support to have a number assigned."
                        .to_string(),
                );
            }
            Ok(ResolvedSender {
                api_key,
                from_number,
                mode: PayMode::Credits,
            })
        }
    }
}

// ── the one send path ────────────────────────────────────────────────────────────────────────────

/// What a send attempt did.
#[derive(Debug, Clone)]
pub struct SendReceipt {
    /// The message actually left for the provider.
    pub sent: bool,
    /// Credits taken for it (0 when the workspace uses its own key, or the plan is unlimited).
    pub charged: i32,
    pub mode: PayMode,
    /// Set when the gate withheld the text before any provider call (undeliverable / STOP list).
    pub withheld: Option<String>,
}

/// True when a text costs a credit. A carrier-required keyword confirmation (STOP/HELP/START,
/// `compliance_reply = true`) is never billed — every other text is.
pub fn text_is_billable(compliance_reply: bool) -> bool {
    !compliance_reply
}

/// Send one text message for a workspace, charging the wallet when that workspace is on
/// IncentiveSwift credits. Every gate lives here, in one order:
///   1. a reserved fiction number is never texted;
///   2. the do-not-text list (STOP) is never texted — except a carrier-required confirmation;
///   3. the credential comes from the workspace's mode (own key, or the installation's);
///   4. credits mode: the monthly grant is caught up, then one credit is taken atomically —
///      an empty wallet refuses here, BEFORE the provider is called;
///   5. the text is sent; if the provider refuses (or cannot be reached) the credit is refunded.
///
/// `compliance_reply = true` is the carrier-required STOP/HELP/START confirmation: it bypasses
/// the do-not-text gate and is NEVER billed ([`text_is_billable`]), even when the receiving
/// number belongs to a workspace and the reply goes out from that workspace's number.
pub async fn send_text(
    state: &AppState,
    account_id: Option<Uuid>,
    to: &str,
    message: &str,
    compliance_reply: bool,
    purpose: &str,
) -> Result<SendReceipt, String> {
    let pool = &state.db;

    // 1. A reserved fiction number can never receive a text.
    if let Some(reason) = crate::security::probe_addr::undeliverable_number(to) {
        tracing::info!(to = %to, reason = %reason, "text withheld: the number cannot receive one, so nothing was sent");
        return Ok(SendReceipt {
            sent: false,
            charged: 0,
            mode: PayMode::Platform,
            withheld: Some(reason.to_string()),
        });
    }

    // 2. The do-not-text list.
    if !compliance_reply {
        if let Some(reason) = crate::sms_opt_out::is_suppressed(pool, to).await {
            tracing::info!(
                to = %to,
                reason = %reason,
                "text withheld: the number replied STOP and is on the do-not-text list"
            );
            return Ok(SendReceipt {
                sent: false,
                charged: 0,
                mode: PayMode::Platform,
                withheld: Some(reason.to_string()),
            });
        }
    }

    if let Some(acc) = account_id {
        if let Some(reason) = crate::consent_check::gate(
            pool,
            &crate::consent_check::CheckRequest {
                account_id: acc,
                channel: "sms",
                purpose,
                identifier_kind: "phone",
                identifier: to,
                correlation_key: &format!("incentiveswift:sms:send:{acc}:{purpose}"),
                point: crate::consent_check::Point::Send,
                template_type: None,
                never_block: compliance_reply,
            },
        )
        .await
        {
            return Ok(SendReceipt {
                sent: false,
                charged: 0,
                mode: PayMode::Platform,
                withheld: Some(reason),
            });
        }
    }
    // no account credential exists for the installation's own carrier reply (account_id = None)

    // 3. Who sends, and who pays.
    let sender = resolve_sender(pool, account_id).await?;
    let to_e164 = if to.starts_with('+') {
        to.to_string()
    } else {
        format!("+{to}")
    };

    // 4. Credits mode: catch up the monthly grant, then take one credit (or refuse). A
    // carrier-required keyword confirmation (STOP/HELP/START) is never billed — it must still
    // reach a number on an empty wallet, so the charge step is skipped for it.
    let mut charged = 0i32;
    if sender.mode == PayMode::Credits && text_is_billable(compliance_reply) {
        let Some(account_id) = account_id else {
            return Err(PLATFORM_NOT_READY_SENTENCE.to_string());
        };
        if let Err(e) = ensure_grants(pool, account_id, Utc::now()).await {
            tracing::warn!(error = %e, "monthly SMS credit grant could not be applied before a send");
        }
        match charge_text(pool, account_id, &to_e164).await {
            Ok(ChargeOutcome::Charged { balance_after }) => {
                charged = SMS_COST;
                tracing::info!(to = %to, balance_after, "SMS credit taken");
            }
            Ok(ChargeOutcome::Unlimited) => {}
            Err(ChargeError::NoCredits) => {
                tracing::info!(to = %to, "text refused: the credit wallet is empty");
                return Err(NO_CREDITS_SENTENCE.to_string());
            }
            Err(ChargeError::MemberLimit { limit }) => {
                tracing::info!(to = %to, limit, "text refused: this team seat reached its monthly credit allowance");
                return Err(format!(
                    "This team seat has reached its {limit}-credit monthly allowance — ask the workspace owner to raise it."
                ));
            }
            Err(ChargeError::Db(e)) => return Err(format!("credit wallet error: {e}")),
        }
    }

    // 5. Send. A refusal refunds the credit — a text that did not go out is not billed.
    let payload = serde_json::json!({
        "from": sender.from_number,
        "to": to_e164,
        "text": message,
    });
    let url = telnyx_messages_url();
    let resp = state
        .http_client
        .post(&url)
        .header("Authorization", format!("Bearer {}", sender.api_key))
        .header("Content-Type", "application/json")
        .json(&payload)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;

    let outcome = match resp {
        Ok(r) => {
            let status = r.status();
            if status.is_success() {
                Ok(())
            } else {
                let snippet: String = r
                    .text()
                    .await
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect();
                tracing::warn!(to = %to, status = %status, body = %snippet, "Telnyx SMS refused the message");
                Err(format!("Telnyx API answered {status}"))
            }
        }
        Err(e) => {
            tracing::warn!(to = %to, error = %e, "Telnyx SMS send failed");
            Err(format!("Telnyx send failed: {e}"))
        }
    };

    match outcome {
        Ok(()) => {
            tracing::info!(to = %to, mode = sender.mode.as_str(), charged, "Telnyx SMS accepted by Telnyx");
            Ok(SendReceipt {
                sent: true,
                charged,
                mode: sender.mode,
                withheld: None,
            })
        }
        Err(e) => {
            if charged > 0 {
                if let Some(account_id) = account_id {
                    if let Err(re) = refund_text(pool, account_id, &to_e164, &e).await {
                        tracing::error!(error = %re, to = %to, "SMS credit refund FAILED after a refused send");
                    }
                }
            }
            Err(e)
        }
    }
}

// ── the console screen's read ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
pub struct LedgerLine {
    pub created_at: DateTime<Utc>,
    pub action: String,
    pub amount: i32,
    pub balance_after: i32,
    pub description: Option<String>,
}

/// Everything the Texting screen (and any API caller) needs, in one read.
#[derive(Debug, Clone, serde::Serialize)]
pub struct WalletSummary {
    pub mode: String,
    pub mode_label: String,
    pub balance: i64,
    /// The plan's monthly grant: -1 unlimited, 0 none, N credits.
    pub monthly_grant: i64,
    /// The automatic portfolio COMP grant this workspace gets each month ON TOP of the plan grant
    /// (kanban t_90368bb5). 0 for every workspace that is not a portfolio company, or while the
    /// operator has the comp switched off. Admin-funded — the workspace is not invoiced for it.
    pub portfolio_comp: i64,
    pub unlimited: bool,
    pub rollover_cap: i64,
    pub this_month_used: i64,
    pub granted_this_month: i64,
    /// The part of this month's credits that came from the portfolio comp grant (its own ledger
    /// line under [`COMP_ACTION`]); 0 when no comp applies.
    pub comp_granted_this_month: i64,
    pub next_grant_at: String,
    /// What the next monthly grant will add if nothing is spent in between.
    pub next_grant_amount: i64,
    pub period: String,
    pub plan_name: String,
    pub own_key_connected: bool,
    /// The workspace's own Telnyx account public key (webhook signing key) is saved — required for
    /// inbound replies on its own number to verify (kanban t_09bcb6fd).
    pub webhook_public_key_saved: bool,
    /// Masked fingerprint of that key for the screen (`ABCDEF…WXYZ`); never the full value.
    pub webhook_public_key_masked: Option<String>,
    /// The workspace's assigned fleet number (number pass-over), if any.
    pub my_number: Option<AssignedNumber>,
    pub platform_ready: bool,
    pub can_text: bool,
    /// The plain sentence shown instead of a text when this workspace cannot send one.
    pub refusal: Option<String>,
    /// The effective low-balance alert threshold (owner's override, or the default).
    pub alert_threshold: i64,
    /// The owner's own override, when set (`None` = the default applies).
    pub alert_threshold_override: Option<i32>,
    /// Credits mode, balance at/below threshold, still holding at least one credit.
    pub below_threshold: bool,
    /// The exact banner sentence when [`Self::below_threshold`], else `None`.
    pub low_balance_banner: Option<String>,
    /// This month's monthly grant hit the 2-month rollover cap (a 0-credit grant row): the month's
    /// credits were granted on paper and added nothing (kanban t_96097172).
    pub cap_hit_this_period: bool,
    /// The exact cap sentence when [`Self::cap_hit_this_period`], else `None`.
    pub cap_hit_banner: Option<String>,
    pub last_charged_at: Option<DateTime<Utc>>,
    pub recent: Vec<LedgerLine>,
}

/// Read the wallet: catch up the monthly grant, then report balance, usage, the grant, the cap and
/// whether the workspace can text right now.
pub async fn wallet_summary(
    pool: &PgPool,
    account_id: Uuid,
    now: DateTime<Utc>,
) -> Result<WalletSummary, String> {
    if let Err(e) = ensure_grants(pool, account_id, now).await {
        tracing::warn!(error = %e, "monthly SMS credit grant could not be applied on read");
    }

    let row: Option<(String, i32, Option<i32>)> = sqlx::query_as(
        "SELECT sms_mode, credits_balance, sms_alert_threshold FROM accounts WHERE id = $1",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("wallet read failed: {e}"))?;
    let (mode, balance, alert_override) = row.unwrap_or_else(|| ("credits".to_string(), 0, None));

    let grant = plan_monthly_grant(pool, account_id).await?;
    let unlimited = grant < 0;
    // The portfolio comp grant (DATA: admin_settings.sms_portfolio_comp) — 0 unless this workspace
    // parents a portfolio company and the operator has the comp switched on.
    let comp = match portfolio_comp_for(pool, account_id).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(account_id = %account_id, error = %e, "portfolio comp lookup failed on the wallet read");
            0
        }
    };
    // The cap counts the comp too: 2 x (plan + comp).
    let cap = rollover_cap_including(grant, comp);
    let period = period_of(now);
    let month_start_at = month_start(now);

    // A credits-mode workspace already at/below its threshold gets its once-per-period email here on
    // the READ (the send path fires it on the charge too). Idempotent by `sms_alert_sent_period`.
    if let Err(e) = maybe_alert_low_balance(pool, account_id, balance as i64).await {
        tracing::warn!(account_id = %account_id, error = %e, "low-balance alert check failed on read");
    }

    let alert_threshold = alert_threshold_for(pool, account_id, grant).await?;
    let below_threshold =
        mode == "credits" && !unlimited && balance >= 1 && balance as i64 <= alert_threshold;
    let low_balance_banner = if below_threshold {
        Some(low_balance_banner(balance as i64))
    } else {
        None
    };

    // Did THIS month's grant get dropped at the rollover cap? The ledger says so: the grant row for
    // this period carries amount = 0 (kanban t_96097172).
    let cap_hit_this_period: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM credit_transactions
                        WHERE account_id = $1 AND action IN ($2, $3) AND reference_id = $4 AND amount = 0)",
    )
    .bind(account_id)
    .bind(GRANT_ACTION)
    .bind(COMP_ACTION)
    .bind(&period)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("cap-hit read failed: {e}"))?;
    let cap_hit_banner = if cap_hit_this_period && mode == "credits" && cap > 0 {
        Some(cap_hit_banner(cap))
    } else {
        None
    };

    let this_month_used: i64 = sqlx::query_scalar(
        "SELECT COALESCE(-SUM(amount), 0)::bigint FROM credit_transactions
          WHERE account_id = $1 AND action = $2 AND created_at >= $3",
    )
    .bind(account_id)
    .bind(SEND_ACTION)
    .bind(month_start_at)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("usage read failed: {e}"))?;

    let granted_this_month: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount), 0)::bigint FROM credit_transactions
          WHERE account_id = $1 AND action IN ($2, $3) AND reference_id = $4",
    )
    .bind(account_id)
    .bind(GRANT_ACTION)
    .bind(COMP_ACTION)
    .bind(&period)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("grant read failed: {e}"))?;

    // What a comp credit line looks like on the ledger this month (its own line, separate from the
    // plan grant, so the Texting screen can tell them apart — kanban t_90368bb5).
    let comp_granted_this_month: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount), 0)::bigint FROM credit_transactions
          WHERE account_id = $1 AND action = $2 AND reference_id = $3",
    )
    .bind(account_id)
    .bind(COMP_ACTION)
    .bind(&period)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("comp grant read failed: {e}"))?;

    let own_key_connected = has_own_key(pool, account_id).await?;
    let saved_webhook_key = crate::sms_byok::saved_public_key(pool, account_id)
        .await
        .unwrap_or(None);
    let webhook_public_key_saved = saved_webhook_key.is_some();
    let webhook_public_key_masked = saved_webhook_key
        .as_deref()
        .map(crate::sms_byok::mask_public_key);
    let my_number = assigned_number(pool, account_id).await?;
    // The platform credential belongs to an ADMIN workspace, so a tenant-scoped connection cannot
    // see it: read it in the service scope (the scope the send path itself runs in). Without this
    // every tenant's Texting screen read "not switched on" while the sender was in fact working.
    // A workspace with an ASSIGNED number is ready when the key merely exists (the number is the
    // sender); without one, the key's own number must be present.
    let platform_ready = if my_number.is_some() {
        crate::db::scope::service_scope(async { platform_credential(pool).await.is_ok() }).await
    } else {
        crate::db::scope::service_scope(async { platform_sender(pool).await.is_ok() }).await
    };
    let plan_name = crate::features::plan_tier_name(pool, account_id)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| "Unknown".to_string());

    // The next monthly grant: the plan grant plus any portfolio comp, capped by what the rollover
    // cap has room for.
    let monthly_total = if grant < 0 { 0 } else { grant.max(0) + comp };
    let next_grant_amount = if monthly_total > 0 {
        std::cmp::min(monthly_total, (cap - balance as i64).max(0))
    } else {
        0
    };

    // Can this workspace text right now? and if not, the one plain sentence it reads instead.
    let (can_text, refusal) = if mode == "own_key" {
        if own_key_connected {
            (true, None)
        } else {
            (false, Some(NO_KEY_SENTENCE.to_string()))
        }
    } else if !platform_ready {
        (false, Some(PLATFORM_NOT_READY_SENTENCE.to_string()))
    } else if unlimited || balance >= SMS_COST {
        (true, None)
    } else {
        (false, Some(NO_CREDITS_SENTENCE.to_string()))
    };

    let last_charged_at: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT max(created_at) FROM credit_transactions WHERE account_id = $1 AND action = $2",
    )
    .bind(account_id)
    .bind(SEND_ACTION)
    .fetch_one(pool)
    .await
    .map_err(|e| format!("last send read failed: {e}"))?;

    let recent_rows: Vec<(DateTime<Utc>, String, i32, i32, Option<String>)> = sqlx::query_as(
        "SELECT created_at, action, amount, balance_after, description
           FROM credit_transactions
          WHERE account_id = $1 AND action IN ($2, $3, $4, $5)
          ORDER BY created_at DESC
          LIMIT 8",
    )
    .bind(account_id)
    .bind(GRANT_ACTION)
    .bind(COMP_ACTION)
    .bind(SEND_ACTION)
    .bind(REFUND_ACTION)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("ledger read failed: {e}"))?;

    let recent = recent_rows
        .into_iter()
        .map(
            |(created_at, action, amount, balance_after, description)| LedgerLine {
                created_at,
                action,
                amount,
                balance_after,
                description,
            },
        )
        .collect();

    let mode_enum = if mode == "own_key" {
        PayMode::OwnKey
    } else {
        PayMode::Credits
    };

    Ok(WalletSummary {
        mode: mode_enum.as_str().to_string(),
        mode_label: mode_enum.label().to_string(),
        balance: balance as i64,
        monthly_grant: grant,
        portfolio_comp: comp,
        unlimited,
        rollover_cap: cap,
        this_month_used,
        granted_this_month,
        comp_granted_this_month,
        next_grant_at: next_grant_at(now).to_rfc3339(),
        next_grant_amount,
        period,
        plan_name,
        own_key_connected,
        webhook_public_key_saved,
        webhook_public_key_masked,
        my_number,
        platform_ready,
        can_text,
        refusal,
        alert_threshold,
        alert_threshold_override: alert_override,
        below_threshold,
        low_balance_banner,
        cap_hit_this_period,
        cap_hit_banner,
        last_charged_at,
        recent,
    })
}

// ── credit pack top-ups (one-off purchase, NOT the monthly grant) ───────────────────────────────

/// The ledger action for a one-off credit purchase. Distinct from [`GRANT_ACTION`] on purpose: a
/// purchase is NOT subject to the rollover cap, so the balance write goes around
/// [`ensure_monthly_grant`] and is recorded under its own action.
pub const PURCHASE_ACTION: &str = "sms_credit_purchase";

/// One credit pack, as set by the operator in `admin_settings.sms_credit_packs`. DATA, never code.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CreditPack {
    pub id: String,
    pub label: String,
    pub credits: i32,
    pub price_cents: i64,
}

/// The packs offered on the Texting screen, from the operator's `admin_settings.sms_credit_packs`
/// JSON. Empty when none are configured.
pub async fn credit_packs(pool: &PgPool) -> Result<Vec<CreditPack>, String> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM admin_settings WHERE key = 'sms_credit_packs'")
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("credit pack read failed: {e}"))?;

    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    if let Some(packs) = value.get("packs").and_then(|p| p.as_array()) {
        for p in packs {
            let id = p
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let label = p
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let credits = p.get("credits").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let price_cents = p.get("price_cents").and_then(|v| v.as_i64()).unwrap_or(0);
            if !id.is_empty() && credits > 0 && price_cents > 0 {
                out.push(CreditPack {
                    id,
                    label,
                    credits,
                    price_cents,
                });
            }
        }
    }
    Ok(out)
}

/// The `checkout.session.completed` arm for a one-off SMS credit pack purchase.
///
/// `None` means the event does NOT name a credit-pack checkout of ours (the `kind` column says so,
/// or no row carries that session id) — the caller must continue with its other arms. `Some(…)`
/// means it IS ours and has been claimed or already was.
///
/// The workspace is resolved from the SIGNED event's session id against OUR OWN row, never from the
/// request body; the session is claimed exactly once (`AND status = 'pending'`); and the credits
/// are added to `accounts.credits_balance` with NO rollover cap — a purchase is not a grant.
pub async fn complete_credit_pack_session(
    state: &AppState,
    payload: &serde_json::Value,
) -> Result<Option<&'static str>, crate::error::AppError> {
    use sqlx::Row;

    let session = &payload["data"]["object"];
    let session_id = session["id"].as_str().unwrap_or("").trim();
    if session_id.is_empty() {
        tracing::warn!("Credit pack webhook: checkout.session.completed without a session id");
        return Ok(Some("ignored_missing_session_id"));
    }

    let row = sqlx::query(
        "SELECT account_id, credits FROM stripe_checkout_sessions \
         WHERE stripe_session_id = $1 AND kind = 'credit_pack'",
    )
    .bind(session_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(row) = row else {
        return Ok(None); // not a credit-pack checkout — another arm owns it (or nothing does)
    };

    let account_id: Uuid = row.try_get("account_id")?;
    let credits: i32 = row.try_get("credits")?;

    let claimed = sqlx::query(
        "UPDATE stripe_checkout_sessions SET status = 'completed', completed_at = NOW(), webhook_raw = $1 \
         WHERE stripe_session_id = $2 AND kind = 'credit_pack' AND status = 'pending'",
    )
    .bind(payload)
    .bind(session_id)
    .execute(&state.db)
    .await?;

    if claimed.rows_affected() == 0 {
        tracing::info!(
            %account_id,
            stripe_session_id = %session_id,
            "credit pack: session already completed — no second credit"
        );
        return Ok(Some("ignored_already_completed"));
    }

    // Add the purchased credits with NO cap. One statement returns the new balance for the ledger.
    let new_balance: i32 = sqlx::query_scalar(
        "UPDATE accounts SET credits_balance = credits_balance + $1, updated_at = NOW() \
         WHERE id = $2 RETURNING credits_balance",
    )
    .bind(credits)
    .bind(account_id)
    .fetch_one(&state.db)
    .await?;

    sqlx::query(
        "INSERT INTO credit_transactions \
            (account_id, amount, balance_after, action, reference_type, reference_id, description) \
         VALUES ($1, $2, $3, $4, 'credit_pack', $5, $6)",
    )
    .bind(account_id)
    .bind(credits)
    .bind(new_balance)
    .bind(PURCHASE_ACTION)
    .bind(session_id)
    .bind(format!(
        "Bought {credits} text credits — a one-off purchase, not part of the monthly grant."
    ))
    .execute(&state.db)
    .await?;

    tracing::info!(
        account_id = %account_id,
        stripe_session_id = %session_id,
        credits,
        "SMS credit pack purchased"
    );
    Ok(Some("credit_pack_completed"))
}

/// Add `amount` credits to `account_id` on the operator's authority, with NO rollover cap.
///
/// One statement returns the new balance so the ledger row it writes is always consistent with the
/// balance it records (`balance_after`), exactly like a credit-pack purchase. The operator's
/// identity is recorded as the reference (their account id) and their email inside the description,
/// so the row answers who / when / why / how much on its own.
pub async fn admin_grant_credits(
    pool: &PgPool,
    account_id: Uuid,
    amount: i32,
    admin_account_id: Uuid,
    admin_email: &str,
    note: &str,
) -> Result<i32, String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("admin grant tx failed: {e}"))?;

    let new_balance: i32 = sqlx::query_scalar(
        "UPDATE accounts SET credits_balance = credits_balance + $1, updated_at = now() \
         WHERE id = $2 RETURNING credits_balance",
    )
    .bind(amount)
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("admin grant balance write failed: {e}"))?
    .ok_or_else(|| "no such account".to_string())?;

    let note = note.trim();
    let description = if note.is_empty() {
        format!(
            "Admin credit grant by {admin_email}: {amount} text credit(s) added. Balance is now {new_balance}."
        )
    } else {
        format!(
            "Admin credit grant by {admin_email}: {amount} text credit(s) added — {note}. Balance is now {new_balance}."
        )
    };

    sqlx::query(
        "INSERT INTO credit_transactions \
            (account_id, amount, balance_after, action, reference_type, reference_id, description) \
         VALUES ($1, $2, $3, $4, 'admin_grant', $5, $6)",
    )
    .bind(account_id)
    .bind(amount)
    .bind(new_balance)
    .bind(ADMIN_GRANT_ACTION)
    .bind(admin_account_id.to_string())
    .bind(&description)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("admin grant ledger write failed: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("admin grant commit failed: {e}"))?;

    Ok(new_balance)
}

/// Create a one-off Stripe checkout for a credit pack. Returns `checkout_url` on success, or an
/// `error` sentence (200, matching the loyalty-plan till) when there is no payment provider.
pub async fn create_credit_pack_checkout(
    state: &AppState,
    account_id: Uuid,
    pack_id: &str,
) -> Result<serde_json::Value, crate::error::AppError> {
    let pack = credit_packs(&state.db)
        .await
        .map_err(crate::error::AppError::Internal)?
        .into_iter()
        .find(|p| p.id == pack_id);

    let Some(pack) = pack else {
        return Ok(serde_json::json!({
            "checkout_url": null,
            "error": "That credit pack is not available."
        }));
    };

    // Same merchant resolution as every other money path (buyer's own active provider first, then a
    // platform-operator's) — so a workspace that brought its own Stripe account pays through it.
    let resolved = crate::billing::checkout::resolve_plan_provider(state, account_id).await?;
    let Some((provider_account, provider_type)) = resolved else {
        tracing::warn!(%account_id, pack = %pack.id, "credit pack REFUSED: no active payment provider");
        return Ok(serde_json::json!({
            "checkout_url": null,
            "error": "Buying extra credits is not available yet — no payment provider is configured. Please contact support."
        }));
    };

    if provider_type != "stripe" {
        return Ok(serde_json::json!({
            "checkout_url": null,
            "error": format!("A {provider_type} provider is configured, but only Stripe checkout is implemented. No charge can occur.")
        }));
    }

    let stored: Option<String> = sqlx::query_scalar(
        "SELECT api_key FROM payment_providers \
         WHERE account_id = $1 AND provider_type = 'stripe' AND is_active = true \
         ORDER BY created_at, id LIMIT 1",
    )
    .bind(provider_account)
    .fetch_optional(&state.db)
    .await?;

    let stripe_key = match crate::security::provider_key_crypto::decrypt_from_storage(
        &state.db,
        stored.as_deref().unwrap_or("").trim(),
    )
    .await
    .ok()
    .filter(|k| !k.trim().is_empty())
    {
        Some(k) => k,
        None => {
            return Ok(serde_json::json!({
                "checkout_url": null,
                "error": "No charge was made — the payment key on file could not be read. Please contact support."
            }))
        }
    };

    let base_url = std::env::var("APP_BASE_URL")
        .unwrap_or_else(|_| "https://app.incentiveswift.com".to_string());
    let success_url = format!("{base_url}/admin/#texting?purchase=success");
    let cancel_url = format!("{base_url}/admin/#texting?purchase=cancelled");

    let client = &state.http_client;
    let params = [
        ("mode", "payment"),
        ("payment_method_types[]", "card"),
        ("line_items[0][price_data][currency]", "usd"),
        (
            "line_items[0][price_data][unit_amount]",
            &pack.price_cents.to_string(),
        ),
        (
            "line_items[0][price_data][product_data][name]",
            &format!("Text credits — {}", pack.label),
        ),
        ("line_items[0][quantity]", "1"),
        ("success_url", &success_url),
        ("cancel_url", &cancel_url),
        ("metadata[account_id]", &account_id.to_string()),
        ("metadata[credit_pack_id]", &pack.id),
    ];

    let api_base =
        std::env::var("STRIPE_API_BASE").unwrap_or_else(|_| "https://api.stripe.com".to_string());

    let resp = client
        .post(format!("{api_base}/v1/checkout/sessions"))
        .header("Authorization", format!("Bearer {stripe_key}"))
        .form(&params)
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            let json: serde_json::Value = r
                .json()
                .await
                .map_err(|e| crate::error::AppError::Internal(e.to_string()))?;
            let stripe_session_id = json["id"].as_str().unwrap_or("").to_string();
            let checkout_url = json["url"].as_str().unwrap_or("").to_string();

            if !stripe_session_id.is_empty() {
                sqlx::query(
                    "INSERT INTO stripe_checkout_sessions \
                        (account_id, stripe_session_id, amount, credits, status, kind) \
                     VALUES ($1, $2, $3, $4, 'pending', 'credit_pack')",
                )
                .bind(account_id)
                .bind(&stripe_session_id)
                .bind(pack.price_cents as i32)
                .bind(pack.credits)
                .execute(&state.db)
                .await?;
            }

            Ok(serde_json::json!({
                "checkout_url": checkout_url,
                "session_id": stripe_session_id,
                "pack": pack,
            }))
        }
        Ok(r) => {
            tracing::warn!(%account_id, status = %r.status(), "credit pack: Stripe refused the checkout");
            Ok(serde_json::json!({
                "checkout_url": null,
                "error": format!("No charge was made — the payment provider refused the checkout ({}).", r.status())
            }))
        }
        Err(e) => {
            tracing::warn!(%account_id, error = %e, "credit pack: Stripe checkout failed");
            Ok(serde_json::json!({
                "checkout_url": null,
                "error": "No charge was made — the payment provider could not be reached. Please try again."
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_roll_over_the_year_end() {
        assert_eq!(next_period("2026-12").as_deref(), Some("2027-01"));
        assert_eq!(next_period("2026-01").as_deref(), Some("2026-02"));
        assert_eq!(next_period("bad"), None);
    }

    #[test]
    fn period_is_utc_month() {
        let t = Utc
            .with_ymd_and_hms(2026, 12, 25, 23, 59, 59)
            .single()
            .unwrap();
        assert_eq!(period_of(t), "2026-12");
        let n = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).single().unwrap();
        assert_eq!(next_grant_at(t), n);
    }

    #[test]
    fn cap_is_two_months_of_grant() {
        assert_eq!(rollover_cap(100), 200);
        assert_eq!(rollover_cap(-1), 0);
        assert_eq!(rollover_cap(0), 0);
    }

    #[test]
    fn monthly_grant_tops_up_to_the_cap_and_never_clamps_down() {
        // A fresh wallet gets the grant whole.
        assert_eq!(granted_balance(0, 500, 1000), 500);
        // A balance that almost fills the cap is topped up exactly to it.
        assert_eq!(granted_balance(900, 500, 1000), 1000);
        // A balance already at the cap gains nothing and loses nothing.
        assert_eq!(granted_balance(1000, 500, 1000), 1000);
        // An operator admin grant (or a pack purchase) may sit ABOVE the cap; the monthly grant
        // must leave it alone — not cut it back to the cap (kanban t_36c4cedb).
        assert_eq!(granted_balance(10_000, 500, 1000), 10_000);
        assert_eq!(granted_balance(1200, 500, 1000), 1200);
    }

    #[test]
    fn compliance_reply_is_never_billed() {
        // A carrier keyword confirmation is not a billable text; every other text is.
        assert!(!text_is_billable(true));
        assert!(text_is_billable(false));
    }

    #[test]
    fn comp_counts_toward_the_rollover_cap() {
        // David 2026-12-26: cap = 2 x (plan grant + comp grant) = 8,000 for a 2,000 + 2,000 wallet.
        assert_eq!(rollover_cap_including(2000, 2000), 8000);
        // No comp = the old plan-only cap.
        assert_eq!(rollover_cap_including(2000, 0), 4000);
        // Comp alone still caps at two months of comp.
        assert_eq!(rollover_cap_including(0, 2000), 4000);
        // An unlimited plan grant has nothing to cap.
        assert_eq!(rollover_cap_including(-1, 2000), 0);
        // Nothing granted at all = no cap.
        assert_eq!(rollover_cap_including(0, 0), 0);
        // Nothing can go negative.
        assert_eq!(rollover_cap_including(-5, -5), 0);
    }

    #[test]
    fn plan_and_comp_grants_fill_the_cap_in_two_months() {
        // Month 1 from an empty wallet: 2,000 plan + 2,000 comp = 4,000.
        let cap = rollover_cap_including(2000, 2000);
        let after_plan = granted_balance(0, 2000, cap);
        let after_comp = granted_balance(after_plan, 2000, cap);
        assert_eq!((after_plan, after_comp), (2000, 4000));
        // Month 2 with nothing spent: both grants land whole at the 8,000 cap.
        let after_plan2 = granted_balance(after_comp, 2000, cap);
        let after_comp2 = granted_balance(after_plan2, 2000, cap);
        assert_eq!((after_plan2, after_comp2), (6000, 8000));
        // Month 3 with nothing spent: at the cap, so neither grant adds anything.
        assert_eq!(granted_balance(after_comp2, 2000, cap), 8000);
        assert_eq!(granted_balance(8000, 2000, cap), 8000);
    }

    #[test]
    fn comp_action_is_its_own_ledger_line() {
        // Distinct from the plan grant so the Texting screen and the history can tell them apart.
        assert_ne!(COMP_ACTION, GRANT_ACTION);
        assert_ne!(COMP_ACTION, ADMIN_GRANT_ACTION);
        assert_eq!(PORTFOLIO_COMP_KEY, "sms_portfolio_comp");
    }
}
