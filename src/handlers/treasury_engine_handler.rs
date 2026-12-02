//! The treasury engine — collect from businesses, guard the float, keep the ledger.
//!
//! David, 2026-10-02: *"the main concern is the loyalty engine so there's always money in there ... I
//! also have to be able to collect payment from the businesses for the loyalty program. And I'll connect
//! Stripe later on but that system needs to be built in ... and those rules need to be added into it so
//! the businesses understand."*
//!
//! WHAT WAS THERE (measured, see migrations/20261002_treasury_engine.sql): the counters existed and were
//! written on issue and on redemption; `minimum_float` was displayed and compared against NOTHING; no
//! money was ever collected from a business; the ledger table had no writer.
//!
//! THIS FILE IS THE MONEY. Three rules, and they are the whole engine:
//!   1. MONEY IN is recorded against a business, with a provider seam (`method` + `reference`) so Stripe
//!      plugs in later without touching this logic.
//!   2. THE FLOAT IS GUARDED. A redemption that would take the float below the minimum does NOT quietly
//!      succeed — it becomes a HOLD, because the customer is standing at the counter and the business
//!      has to be told to top up.
//!   3. EVERY MOVEMENT IS WRITTEN DOWN. If it moved money and it is not in `journal_entries`, it did not
//!      happen as far as an audit is concerned.
//!
//! ── STAGED STATUS, MEASURED 2026-10-06 (kanban t_0107d46b) — READ THIS BEFORE "CLEANING UP" ──────
//! The engine is HALF LIVE, and the two halves must be described differently:
//!   * LIVE (a route reaches it): money in (`record_funding`), the rule + the position for DISPLAY
//!     (`get_state`, the business rules page, `set_rule`), and the human-resolve arm of a hold
//!     (`list_holds` / `resolve_hold`, which the console renders only when a hold exists).
//!   * NOT WIRED (routed nothing, called by nothing): the anonymous clearinghouse redemption in
//!     `loyalty_badges.rs` that used to CALL the guard. That surface was RETIRED on purpose
//!     (f3d212e4, kanban t_5e244255: anonymous + unscoped), and that retire also removed the only
//!     writer of `point_redemption_log`, so nothing raises a NEW hold today.
//!
//! ── THE PAYOUT RULE, SET BY DAVID 2026-12-01 (kanban t_d3715c95) — HOLD UNTIL CLEARED ────────────
//! David, asked to review the float rule before it mattered: *"HOLD payouts until a balance clears
//! (safest). Implement hold-until-cleared as the rule, and say so where a payout is shown."*
//!
//! So the ONE live way money leaves the treasury — `resolve_hold`'s approve decision — calls
//! `check_float` BEFORE it writes anything. While the float is short the payout is refused with a 409
//! naming the short condition and the top-up it needs, and the hold stays PENDING: nothing is paid
//! against a balance that has not cleared, and no record claims a payment that did not happen.
//! `list_holds` marks each pending hold `payable` / `blocked_because`, so a console cannot offer a
//! payment the app will refuse, and `get_state` / `get_business_rules` publish the same rule under the
//! key `hold_until_cleared` — what an operator and a business read is what the app does.
//!
//! The guard is therefore ENFORCED on the payout arm and STAGED on the redemption arm; when that arm
//! returns it calls `check_float` too — one gate, every payer. Do NOT delete it to satisfy a dead-code
//! census, and do not dismantle the hold arms.

use axum::{
    extract::{Path, State},
    Json,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::AppError;
use crate::handlers::float_rule;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;

/// ── THE BREACH BEHAVIOURS — the ONE source of truth every surface reads ───────────────────────────
///
/// The DB CHECK admits `hold | allow_and_bill | suspend` so an unknown behaviour can never be
/// configured. Measured 2026-10-02 (kanban t_d5754642): the constraint worked and the behaviour behind
/// it did not exist. `allow_and_bill` and `suspend` appeared in exactly four places — the CHECK, this
/// vocabulary, and two published sentences — and the breach arm branched on NOTHING, so both behaved
/// exactly like `hold` while the console and the page the businesses read promised "it is paid and the
/// shortfall is billed to the business" / "the programme stops redeeming". Copy promising an outcome
/// the system does not perform is a lie in writing.
///
/// ARM CHOSEN: REFUSE what is not built. A behaviour the enforcement does not perform is not saved
/// (400 naming it), not offered by the console, and never described on the published rules — until the
/// arm exists. `allow_and_bill` needs a product decision before it can be implemented (who the bill
/// goes to, on what cycle, where the receivable lives) and `suspend` needs the customer-facing story
/// (what the person standing at the counter is told), so neither was invented here.
pub const IMPLEMENTED_ON_FLOAT_BREACH: [&str; 1] = ["hold"];
pub const UNIMPLEMENTED_ON_FLOAT_BREACH: [&str; 2] = ["allow_and_bill", "suspend"];

/// Is this a behaviour the enforcement actually performs? ONE gate for every surface — the writer, the
/// console payload, the published rules and the hold record all ask this, so they cannot drift.
pub fn on_breach_is_implemented(behaviour: &str) -> bool {
    IMPLEMENTED_ON_FLOAT_BREACH.contains(&behaviour)
}

/// The rule the app APPLIES, given what the row stores.
///
/// The breach arm holds under every setting, so `hold` is what is in force whatever the column says.
/// An unimplemented stored value (only reachable by writing the DB outside this API, which refuses it)
/// is reported separately and never as the rule in force.
pub fn effective_rule(stored: &str) -> &str {
    if on_breach_is_implemented(stored) {
        stored
    } else {
        IMPLEMENTED_ON_FLOAT_BREACH[0]
    }
}

/// THE PAYOUT RULE IN FORCE — David, 2026-12-01 (kanban t_d3715c95): *"HOLD payouts until a balance
/// clears (safest). Implement hold-until-cleared as the rule, and say so where a payout is shown."*
///
/// ONE name for ONE behaviour, so the gate, the API payloads, the console and the page a business
/// reads cannot describe different rules. It governs the PAYOUT — money leaving the treasury to
/// reimburse a redemption — never the customer's reward: the customer was already given it at the
/// counter and nothing is taken back.
pub const PAYOUT_RULE: &str = "hold_until_cleared";

/// The rule in one plain sentence, carrying the numbers that decided it. `verdict` is the position
/// judged by [`float_rule::evaluate`], so this sentence cannot disagree with the gate.
pub fn payout_rule_sentence(verdict: &float_rule::FloatVerdict) -> String {
    match verdict.failures().first() {
        None => format!(
            "Payouts are released as they are claimed: the float holds {} and clears all three conditions.",
            float_rule::money(verdict.available)
        ),
        Some(first) => format!(
            "Payouts are held until the balance clears. {} The float needs {} more before it clears all three conditions.",
            first.sentence,
            float_rule::money(verdict.shortfall())
        ),
    }
}

/// ── MONEY IN HAS TO CLEAR BEFORE IT CAN FUND A PAYOUT (kanban t_8e014de6) ───────────────────────
///
/// David, 2026-12-01: *"HOLD payouts until a balance clears (safest)."* The float rule above says a
/// payout is held while the float is SHORT. It could not say the other half of the same sentence:
/// whether the money IN behind the balance has actually arrived. `treasury_funding` could only say
/// 'received' or 'refunded', and `record_funding` credited the float in the same breath as the INSERT,
/// so a payment recorded the minute it was promised — an ACH that had not settled, a provider payment
/// under review — counted toward the balance immediately and could fund a payout the same minute.
///
/// The balance now counts exactly ONE of these statuses, and `cleared_at` says when it did:
///   pending   — recorded as incoming, NOT yet settled. Not money yet.
///   on_hold   — the provider is holding the funds (dispute, review). Not money yet.
///   received  — cleared. Counts toward the float and may back a payout.
///   refunded  — reversed. Never counts.
///
/// A payout whose balance still has a pending or held row is REFUSED, and the refusal names the payment
/// that is outstanding and what clears it (see [`uncleared_sentence`]). The lookup is scoped to the
/// business the payout is for, so one business's unsettled ACH cannot freeze another's payout.
pub const FUNDING_RECEIVED: &str = "received";
pub const FUNDING_PENDING: &str = "pending";
pub const FUNDING_ON_HOLD: &str = "on_hold";
pub const FUNDING_REFUNDED: &str = "refunded";
/// The whole vocabulary, for refusals and the console — one list, so a new state cannot be half-added.
pub const FUNDING_STATUSES: [&str; 4] = [
    FUNDING_RECEIVED,
    FUNDING_PENDING,
    FUNDING_ON_HOLD,
    FUNDING_REFUNDED,
];

/// Is this money still on its way? Both states mean the same thing to a payout: the balance has not
/// cleared. `received` and `refunded` are settled states and never block.
pub fn funding_is_uncleared(status: &str) -> bool {
    matches!(status, FUNDING_PENDING | FUNDING_ON_HOLD)
}

/// What clears a row — the sentence shown beside it on the console AND carried by the refusal, so the
/// operator reads the same words wherever the money is mentioned.
pub fn funding_clears_sentence(status: &str) -> &'static str {
    match status {
        FUNDING_PENDING => {
            "A pending payment counts toward the balance only once it settles: mark it cleared, and the payout it is holding is released."
        }
        FUNDING_ON_HOLD => {
            "A payment on hold with the provider cannot back a payout. Once the provider releases it, mark it cleared and the payout is released."
        }
        FUNDING_REFUNDED => "This payment was refunded and never counts toward the balance.",
        _ => "This payment has cleared and counts toward the balance.",
    }
}

/// One payment that has not cleared yet — the row a refusal NAMES, so "the balance has not cleared" is
/// never a sentence without a payment behind it.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct UnclearedItem {
    pub id: Uuid,
    pub business_id: Option<Uuid>,
    pub business_name: String,
    pub amount: Decimal,
    pub method: String,
    pub reference: Option<String>,
    pub status: String,
    pub received_at: chrono::DateTime<chrono::Utc>,
}

/// Every payment that has not cleared, newest first. Read once per request and matched in memory per
/// payout, so judging 200 holds does not become 200 queries. Capped: a refusal only has to name a
/// payment, and an operator with 500 unsettled payments has a different problem than this screen.
pub(crate) async fn uncleared_funds(s: &AppState) -> Result<Vec<UnclearedItem>, AppError> {
    let rows = sqlx::query_as::<_, UnclearedItem>(
        r#"SELECT id, business_id, business_name, amount, method, reference, status, received_at
             FROM treasury_funding
            WHERE status IN ('pending','on_hold')
            ORDER BY received_at ASC
            LIMIT 500"#,
    )
    .fetch_all(&s.db)
    .await?;
    Ok(rows)
}

/// The uncleared money BEHIND one payout.
///
/// Scoped to the business the payout is for: a row is the same business when the ids match, or when the
/// names match case-insensitively (most holds in this app carry a name and no id, and refusing to match
/// them would mean the rule never fires). A payout with no business at all cannot be attributed, so it
/// is judged against every unsettled payment — the safe direction: hold, never pay.
pub(crate) fn uncleared_for(
    all: &[UnclearedItem],
    business_id: Option<Uuid>,
    business_name: Option<&str>,
) -> Vec<UnclearedItem> {
    let unattributed = business_id.is_none() && business_name.map_or(true, |n| n.trim().is_empty());
    if unattributed {
        return all.to_vec();
    }
    all.iter()
        .filter(|item| {
            let id_match = match (business_id, item.business_id) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            };
            let name_match = match (business_name, item.business_name.as_str()) {
                (Some(a), b) => !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim()),
                _ => false,
            };
            id_match || name_match
        })
        .cloned()
        .collect()
}

/// The sentence a held payout carries when the BALANCE (not the float) is what has not cleared. It names
/// every outstanding payment, its amount and its provider reference, and says what releases the payout —
/// what the card requires: hold, say why, and say what clears it.
pub fn uncleared_sentence(items: &[UnclearedItem]) -> String {
    if items.is_empty() {
        return "The balance behind this payout has cleared.".to_string();
    }
    let total: Decimal = items.iter().map(|i| i.amount).sum();
    let named: Vec<String> = items
        .iter()
        .map(|i| {
            let reference = i
                .reference
                .as_deref()
                .filter(|r| !r.trim().is_empty())
                .map(|r| format!(", reference {r}"))
                .unwrap_or_default();
            format!(
                "{} from {} by {} ({}{}) is {}",
                float_rule::money(i.amount),
                i.business_name,
                i.method,
                i.status.replace('_', " "),
                reference,
                if i.status == FUNDING_ON_HOLD {
                    "on hold with the provider"
                } else {
                    "still pending and has not cleared"
                }
            )
        })
        .collect();
    format!(
        "Payout held until the balance clears — {} of money behind this balance has not cleared: {}. {}",
        float_rule::money(total),
        named.join("; "),
        if items.iter().any(|i| i.status == FUNDING_ON_HOLD) {
            funding_clears_sentence(FUNDING_ON_HOLD)
        } else {
            funding_clears_sentence(FUNDING_PENDING)
        }
    )
}

/// The ONE plain-English sentence for the rule in force — read by the businesses' rules page AND the
/// operator console, generated from the rule the app APPLIES so the published copy cannot disagree
/// with the enforcement.
///
/// `stored` is what the ROW says, which is what the sentence has to speak about: when the app performs
/// it the sentence is the promise, and when it does not the sentence refuses to promise and names the
/// stored value as not applied alongside the hold that really happens. Callers publish
/// `effective_rule(stored)` as the rule IN FORCE, so a stored value the app cannot perform is never
/// presented as an outcome (kanban t_d5754642).
pub fn on_breach_sentence(rule: &float_rule::FloatRule, stored: &str) -> String {
    let base = format!(
        "If paying a reward would leave the programme short on any of its three float conditions — cover {}% of the value of the points members are holding, hold {} month(s) of recent redemptions, or stay at or above the {} safety balance — the payment to the business for that reward is held and the business is asked to top up before it is paid out. The customer has already been given their reward at the counter; nothing is taken back.",
        float_rule::plain_number(rule.coverage_pct),
        float_rule::plain_number(rule.burn_months),
        float_rule::money(rule.floor)
    );
    if on_breach_is_implemented(stored) {
        base
    } else {
        format!(
            "{base} Note: this programme's stored float rule ('{stored}') is not supported by the software and is not applied."
        )
    }
}

/// What a hold record should say the rule WAS. The record describes what the app DID, so an
/// unimplemented stored setting is named as such instead of being quoted as the rule in force.
///
/// STAGED (kanban t_0107d46b): no caller today — the hold record it writes is produced by `check_float`,
/// which nothing calls since the redemption payout path was retired. Kept with its consumer so the two
/// land together; see the STAGED STATUS note at the top of this file.
#[allow(dead_code)]
pub fn on_breach_applied_note(behaviour: &str) -> String {
    if on_breach_is_implemented(behaviour) {
        format!("Rule in force: {behaviour}")
    } else {
        format!("Rule applied: hold (the stored setting '{behaviour}' is not implemented)")
    }
}

/// The full vocabulary the DB CHECK admits, for refusal messages — so a caller who sends nonsense is
/// told what IS implemented instead of only what is not.
pub fn on_breach_vocabulary() -> String {
    IMPLEMENTED_ON_FLOAT_BREACH
        .iter()
        .chain(UNIMPLEMENTED_ON_FLOAT_BREACH.iter())
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

/// The whole float position, as one object — so a UI can never show a stale half of it.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct TreasuryState {
    pub total_points_issued: Option<i64>,
    pub total_points_redeemed: Option<i64>,
    pub total_revenue_collected: Option<Decimal>,
    pub total_reimbursements_paid: Option<Decimal>,
    pub outstanding_liability: Option<Decimal>,
    pub minimum_float: Option<Decimal>,
    pub float_coverage_pct: Option<Decimal>,
    pub float_burn_months: Option<Decimal>,
    pub on_float_breach: Option<String>,
    pub float_breaches: Option<i32>,
}

/// Write one line of the ledger. Every money movement in this file goes through here, so "the ledger is
/// complete" is a property of the code rather than a promise in a comment.
///
/// `tenant_id` is deliberately NULL: the treasury belongs to the PLATFORM, not to one tenant, and a row
/// that has to lie about its tenant to be written is a row nobody can trust.
#[allow(clippy::too_many_arguments)]
async fn ledger(
    s: &AppState,
    entry_type: &str,
    description: &str,
    amount: Decimal,
    direction: &str,
    reference_id: Option<Uuid>,
    reference_type: &str,
    balance_after: Option<Decimal>,
) -> Result<(), AppError> {
    sqlx::query(
        r#"INSERT INTO journal_entries
               (id, tenant_id, entry_type, description, amount, direction, account,
                reference_id, reference_type, balance_after, created_at)
           VALUES ($1, NULL, $2, $3, $4, $5, 'treasury', $6, $7, $8, now())"#,
    )
    .bind(Uuid::new_v4())
    .bind(entry_type)
    .bind(description)
    .bind(amount)
    .bind(direction)
    .bind(reference_id)
    .bind(reference_type)
    .bind(balance_after)
    .execute(&s.db)
    .await?;
    Ok(())
}

/// The rule in force + the position it judges. Read in ONE place so the console, the business rules
/// page and the enforcement can never judge different numbers.
pub(crate) struct FloatPosition {
    pub available: Decimal,
    pub outstanding_liability: Decimal,
    pub monthly_burn: Decimal,
    pub rule: float_rule::FloatRule,
    pub stored_behaviour: String,
}

/// The trailing-30-day redemption volume, in money — what "one month" means to the burn condition.
/// `point_redemption_log` WAS written by the redemption path in `loyalty_badges.rs`; that path was
/// retired (kanban t_5e244255) and nothing writes it now, so this measures 0 and the burn condition
/// cannot fail. It stays as the measurement of the same rows the programme actually paid — the moment a
/// payout path writes them again, burn becomes real with no change here (kanban t_0107d46b).
pub(crate) async fn monthly_burn(s: &AppState) -> Result<Decimal, AppError> {
    let burn: Decimal = sqlx::query_scalar(
        "SELECT COALESCE(SUM(total_reimbursement),0) FROM point_redemption_log
          WHERE created_at >= now() - interval '30 days'",
    )
    .fetch_one(&s.db)
    .await?;
    Ok(burn.max(Decimal::ZERO))
}

/// Load the position and the rule together (one query for the row, one for the burn).
pub(crate) async fn load_position(s: &AppState) -> Result<Option<FloatPosition>, AppError> {
    let row: Option<TreasuryState> = sqlx::query_as::<_, TreasuryState>(
        r#"SELECT total_points_issued, total_points_redeemed, total_revenue_collected,
                  total_reimbursements_paid, outstanding_liability, minimum_float,
                  float_coverage_pct, float_burn_months, on_float_breach, float_breaches
             FROM point_treasury LIMIT 1"#,
    )
    .fetch_optional(&s.db)
    .await?;
    let Some(t) = row else { return Ok(None) };
    let available = t.total_revenue_collected.unwrap_or(Decimal::ZERO)
        - t.total_reimbursements_paid.unwrap_or(Decimal::ZERO);
    let rule = float_rule::rule_from_columns(
        t.float_coverage_pct,
        t.float_burn_months,
        t.minimum_float.unwrap_or(Decimal::ZERO),
    );
    Ok(Some(FloatPosition {
        available,
        outstanding_liability: t.outstanding_liability.unwrap_or(Decimal::ZERO),
        monthly_burn: monthly_burn(s).await?,
        rule,
        stored_behaviour: t.on_float_breach.clone().unwrap_or_else(|| "hold".into()),
    }))
}

/// GET /api/v1/admin/treasury/state — the float, whether it is safe, and the rule in force.
pub async fn get_state(State(s): State<AppState>) -> Result<Json<Value>, AppError> {
    let row: Option<TreasuryState> = sqlx::query_as::<_, TreasuryState>(
        r#"SELECT total_points_issued, total_points_redeemed, total_revenue_collected,
                  total_reimbursements_paid, outstanding_liability, minimum_float,
                  float_coverage_pct, float_burn_months, on_float_breach, float_breaches
             FROM point_treasury LIMIT 1"#,
    )
    .fetch_optional(&s.db)
    .await?;

    let Some(t) = row else {
        // An empty treasury is a real and dangerous state — reporting it beats reporting zeroes.
        return Ok(Json(json!({
            "configured": false,
            "warning": "No treasury row exists. Nothing is funding redemptions.",
        })));
    };

    let collected = t.total_revenue_collected.unwrap_or(Decimal::ZERO);
    let reimbursed = t.total_reimbursements_paid.unwrap_or(Decimal::ZERO);
    let minimum = t.minimum_float.unwrap_or(Decimal::ZERO);
    let available = collected - reimbursed;

    // The three-condition rule in force, judged against the LIVE position by the SAME function the
    // guard uses (`float_rule::evaluate`) — so the verdict on screen is computed from the same rule with
    // the same numbers the payout gate judges.
    //
    // It IS acted on (2026-12-01, kanban t_d3715c95): `resolve_hold`'s approve arm refuses while a
    // payout would leave any condition short, so `payouts_released: false` below is a promise the app
    // keeps, not a report. (Only the redemption arm that used to raise NEW holds is still retired —
    // kanban t_5e244255.)
    let rule = float_rule::rule_from_columns(t.float_coverage_pct, t.float_burn_months, minimum);
    let burn = monthly_burn(&s).await?;
    let verdict = float_rule::evaluate(available, t.outstanding_liability, Some(burn), &rule);
    let failed_rules = verdict.failed_keys();
    let verdict_sentence = verdict.sentence();
    let shortfall = verdict.shortfall();
    let binding_required = verdict
        .outcomes
        .iter()
        .map(|o| o.required)
        .max()
        .unwrap_or(Decimal::ZERO);

    // The pending holds are part of the position: they are money the platform has been asked for but has
    // not paid, and hiding them would make the float look healthier than it is.
    let (pending_holds, pending_amount): (i64, Option<Decimal>) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(amount),0) FROM treasury_holds WHERE status = 'pending'",
    )
    .fetch_one(&s.db)
    .await?;

    // MONEY THAT HAS NOT CLEARED (kanban t_8e014de6). A payment recorded as pending or on hold counts
    // toward nothing above, and it is the reason a payout is held — so it is part of the position too.
    let uncleared = uncleared_funds(&s).await?;
    let uncleared_amount: Decimal = uncleared.iter().map(|i| i.amount).sum();
    let balance_cleared = uncleared.is_empty();

    // The rule the app APPLIES, never a stored value the enforcement does not perform. The breach arm
    // holds under every setting, so a column written outside this API cannot make the console claim a
    // behaviour the code does not have.
    let stored_behaviour = t.on_float_breach.clone().unwrap_or_else(|| "hold".into());
    let behaviour = effective_rule(&stored_behaviour);

    Ok(Json(json!({
        "configured": true,
        "collected": collected,
        "reimbursed": reimbursed,
        "available": available,
        "minimum_float": minimum,
        "float_coverage_pct": rule.coverage_pct,
        "float_burn_months": rule.burn_months,
        "monthly_burn": burn,
        // The three independent conditions, each carrying the numbers that decided it. `is_safe` is
        // true only when ALL THREE pass; `failed_rules` names the short ones and
        // `float_rule_plain_english` says which and by how much.
        "rules": verdict.outcomes,
        "failed_rules": failed_rules,
        "float_rule_plain_english": verdict_sentence,
        "shortfall": shortfall,
        // Headroom against the BINDING condition (the largest requirement), not just the floor.
        "headroom": available - binding_required,
        "is_safe": verdict.safe,
        // THE PAYOUT RULE (David, 2026-12-01, kanban t_d3715c95): hold until the balance clears. The
        // same sentence the holds list and the refusal carry, so no surface can promise a payout the
        // gate would hold.
        "payout_rule": PAYOUT_RULE,
        // A payout needs BOTH halves: the money behind it cleared, AND the float clearing with the
        // payment leaving it. `payouts_released` is false while either half says no.
        "payouts_released": verdict.safe && balance_cleared,
        "payout_rule_plain_english": if balance_cleared {
            payout_rule_sentence(&verdict)
        } else {
            uncleared_sentence(&uncleared)
        },
        // The clearing half, stated separately from the float so the operator can tell which rule held it.
        "balance_cleared": balance_cleared,
        "uncleared_amount": uncleared_amount,
        "uncleared_count": uncleared.len(),
        "uncleared_items": uncleared,
        "on_float_breach": behaviour,
        // What the row stores. Equals `on_float_breach` unless the column was written outside this API
        // (which refuses an unimplemented value) — kept so a divergence is visible, not silent.
        "stored_on_float_breach": stored_behaviour,
        // The console offers ONLY these, so it can never propose a setting the API would refuse.
        "on_float_breach_choices": IMPLEMENTED_ON_FLOAT_BREACH,
        "on_float_breach_not_implemented": UNIMPLEMENTED_ON_FLOAT_BREACH,
        "float_breaches": t.float_breaches,
        "points_issued": t.total_points_issued,
        "points_redeemed": t.total_points_redeemed,
        "outstanding_liability": t.outstanding_liability,
        "pending_holds": pending_holds,
        "pending_hold_amount": pending_amount,
        // The plain-English sentence — the SAME function the businesses' rules page reads, spoken about
        // the STORED value so an unimplemented one is named as not applied rather than silently dropped.
        "rule_plain_english": on_breach_sentence(&rule, &stored_behaviour),
    })))
}

#[derive(Debug, Deserialize)]
pub struct FundingBody {
    pub business_id: Option<String>,
    pub business_name: String,
    pub amount: Decimal,
    /// PROVIDER SEAM. 'manual' today; 'stripe' when David connects it. Nothing else changes.
    pub method: Option<String>,
    /// The provider's own id (a Stripe payment_intent or invoice id), kept so a payment can always be
    /// traced back to the system that took it.
    pub reference: Option<String>,
    /// HAS THIS MONEY ARRIVED? `cleared` (default) means the money is in hand and counts toward the
    /// balance. `pending` means recorded as incoming but not settled; `on_hold` means the provider is
    /// holding it. Neither counts toward the float, and while one exists for a business its payouts are
    /// held until it clears (kanban t_8e014de6). Defaulting to cleared keeps every existing caller's
    /// meaning exactly as it was.
    pub clearing: Option<String>,
}

/// Map the caller's `clearing` wording onto a stored status. One vocabulary, one refuser.
fn funding_status_from_clearing(clearing: Option<&str>) -> Result<&'static str, AppError> {
    match clearing.map(str::trim).filter(|c| !c.is_empty()) {
        None | Some("cleared") | Some("received") => Ok(FUNDING_RECEIVED),
        Some("pending") => Ok(FUNDING_PENDING),
        Some("on_hold") => Ok(FUNDING_ON_HOLD),
        Some(other) => Err(AppError::BadRequest(format!(
            "clearing must be one of cleared, pending, on_hold (got '{other}'). Money that has not arrived can never be recorded as available."
        ))),
    }
}

/// POST /api/v1/admin/treasury/funding — a business has paid in.
pub async fn record_funding(
    State(s): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<FundingBody>,
) -> Result<Json<Value>, AppError> {
    if body.business_name.trim().is_empty() {
        return Err(AppError::BadRequest("which business paid?".into()));
    }
    if body.amount <= Decimal::ZERO {
        return Err(AppError::BadRequest("amount must be more than zero".into()));
    }
    let method = body.method.clone().unwrap_or_else(|| "manual".into());
    const METHODS: [&str; 4] = ["manual", "stripe", "paypal", "bank_transfer"];
    if !METHODS.contains(&method.as_str()) {
        return Err(AppError::BadRequest(format!(
            "method must be one of {}",
            METHODS.join(", ")
        )));
    }
    let business_id = match body.business_id.as_deref() {
        Some(v) if !v.is_empty() => Some(
            Uuid::parse_str(v)
                .map_err(|_| AppError::BadRequest("business_id is not a uuid".into()))?,
        ),
        _ => None,
    };
    let recorded_by = Uuid::parse_str(&user.account_id).ok();
    let id = Uuid::new_v4();
    // THE CLEARING STATE (kanban t_8e014de6). Only money that has ARRIVED may count toward the balance
    // and back a payout — so the status is decided here, once, and every write below branches on it.
    let status = funding_status_from_clearing(body.clearing.as_deref())?;
    let cleared = status == FUNDING_RECEIVED;

    sqlx::query(
        r#"INSERT INTO treasury_funding
               (id, business_id, business_name, amount, method, reference, status, received_at,
                recorded_by, cleared_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, now(), $8,
                   CASE WHEN $9 THEN now() ELSE NULL END)"#,
    )
    .bind(id)
    .bind(business_id)
    .bind(&body.business_name)
    .bind(body.amount)
    .bind(&method)
    .bind(&body.reference)
    .bind(status)
    .bind(recorded_by)
    .bind(cleared)
    .execute(&s.db)
    .await?;

    // The counter the rest of the app reads, and the position the guard tests. A pending or held payment
    // is NOT money yet: it is recorded, it is visible, and it counts toward NOTHING until it clears.
    if cleared {
        sqlx::query(
            "UPDATE point_treasury SET total_revenue_collected = COALESCE(total_revenue_collected,0) + $1,
                                       updated_at = now()",
        )
        .bind(body.amount)
        .execute(&s.db)
        .await?;

        let balance_after: Option<Decimal> = sqlx::query_scalar(
            "SELECT COALESCE(total_revenue_collected,0) - COALESCE(total_reimbursements_paid,0)
               FROM point_treasury LIMIT 1",
        )
        .fetch_optional(&s.db)
        .await?;

        ledger(
            &s,
            "funding",
            &format!(
                "Loyalty funding received from {} ({})",
                body.business_name, method
            ),
            body.amount,
            "credit",
            Some(id),
            "treasury_funding",
            balance_after,
        )
        .await?;

        return Ok(Json(json!({
            "recorded": true,
            "id": id,
            "method": method,
            "status": status,
            "counts_toward_balance": true,
            "cleared_at": chrono::Utc::now(),
            "available_after": balance_after,
            "what_clears_it": funding_clears_sentence(status),
        })));
    }

    // Not cleared: no counter movement, no ledger line (nothing moved), and the response says exactly
    // what the operator has to do to turn it into money.
    let balance_after: Option<Decimal> = sqlx::query_scalar(
        "SELECT COALESCE(total_revenue_collected,0) - COALESCE(total_reimbursements_paid,0)
           FROM point_treasury LIMIT 1",
    )
    .fetch_optional(&s.db)
    .await?;

    Ok(Json(json!({
        "recorded": true,
        "id": id,
        "method": method,
        "status": status,
        "counts_toward_balance": false,
        "available_after": balance_after,
        "what_clears_it": funding_clears_sentence(status),
        "clears_url": format!("/api/v1/admin/treasury/funding/{id}/clear"),
    })))
}

/// GET /api/v1/admin/treasury/funding — the money-in history, with the clearing state of every row.
///
/// A row that has not cleared is not decoration: it is the reason a payout is held, so each row says
/// whether it counts toward the balance and what turns it into money (kanban t_8e014de6).
pub async fn list_funding(State(s): State<AppState>) -> Result<Json<Value>, AppError> {
    let rows: Vec<(
        Uuid,
        Option<Uuid>,
        String,
        Decimal,
        String,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        r#"SELECT id, business_id, business_name, amount, method, reference, status,
                  cleared_at::text, held_reason
             FROM treasury_funding ORDER BY received_at DESC LIMIT 200"#,
    )
    .fetch_all(&s.db)
    .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(
            |(id, bid, name, amount, method, reference, status, cleared_at, held_reason)| {
                let cleared = status == FUNDING_RECEIVED;
                json!({"id": id, "business_id": bid, "business_name": name, "amount": amount,
                   "method": method, "reference": reference, "status": status,
                   "cleared_at": cleared_at,
                   // Money that has not arrived counts toward nothing and blocks the payouts behind it.
                   "counts_toward_balance": cleared,
                   "holding_payouts": funding_is_uncleared(&status),
                   "what_clears_it": funding_clears_sentence(&status),
                   "held_reason": held_reason})
            },
        )
        .collect();
    // The totals the panel shows: what has actually arrived, and what has not.
    let rows_all: Vec<UnclearedItem> = uncleared_funds(&s).await?;
    let uncleared_total: Decimal = rows_all.iter().map(|i| i.amount).sum();
    Ok(Json(json!({
        "items": items,
        "uncleared_amount": uncleared_total,
        "uncleared_count": rows_all.len(),
    })))
}

/// POST /api/v1/admin/treasury/funding/:id/clear — THE ONE DOOR that turns an inbound payment into money.
///
/// A payment recorded as pending or on hold counts toward nothing until it settles; this is how an
/// operator records that it did. The update is GUARDED on the row still being uncleared, so a double
/// press cannot credit the balance twice — the second call finds no row to flip and is refused with the
/// state it actually saw (kanban t_8e014de6).
///
/// No provider call happens here and no money moves: this records a settlement that already happened.
pub async fn clear_funding(
    State(s): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    let funding_id =
        Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("id is not a uuid".into()))?;

    let mut tx = s.db.begin().await?;
    let row: Option<(Decimal, String)> = sqlx::query_as(
        r#"UPDATE treasury_funding
              SET status = 'received', cleared_at = now(), held_reason = NULL
            WHERE id = $1 AND status IN ('pending','on_hold')
        RETURNING amount, business_name"#,
    )
    .bind(funding_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((amount, business_name)) = row else {
        // Nothing was flipped: say WHY, from the row as it actually is.
        let existing: Option<String> =
            sqlx::query_scalar("SELECT status FROM treasury_funding WHERE id = $1")
                .bind(funding_id)
                .fetch_optional(&mut *tx)
                .await?;
        tx.rollback().await?;
        return match existing {
            None => Err(AppError::NotFound("no such payment".into())),
            Some(state) if state == FUNDING_RECEIVED => Err(AppError::BadRequest(
                "that payment has already cleared — nothing was credited twice".into(),
            )),
            Some(state) => Err(AppError::BadRequest(format!(
                "that payment is {state} and cannot be cleared: {}",
                funding_clears_sentence(&state)
            ))),
        };
    };

    // The balance counts it only now.
    sqlx::query(
        "UPDATE point_treasury SET total_revenue_collected = COALESCE(total_revenue_collected,0) + $1,
                                   updated_at = now()",
    )
    .bind(amount)
    .execute(&mut *tx)
    .await?;

    let balance_after: Option<Decimal> = sqlx::query_scalar(
        "SELECT COALESCE(total_revenue_collected,0) - COALESCE(total_reimbursements_paid,0)
           FROM point_treasury LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;

    sqlx::query(
        r#"INSERT INTO journal_entries
               (id, tenant_id, entry_type, description, amount, direction, account,
                reference_id, reference_type, balance_after, created_at)
           VALUES ($1, NULL, 'funding_cleared', $2, $3, 'credit', 'treasury', $4,
                   'treasury_funding', $5, now())"#,
    )
    .bind(Uuid::new_v4())
    .bind(format!(
        "Payment cleared for {business_name} — {} is now available for payouts",
        float_rule::money(amount)
    ))
    .bind(amount)
    .bind(funding_id)
    .bind(balance_after)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Json(json!({
        "cleared": true,
        "id": funding_id,
        "amount": amount,
        "counts_toward_balance": true,
        "available_after": balance_after,
        "cleared_by": user.account_id,
        // The sentence the console shows beside the amount it just released.
        "what_clears_it": funding_clears_sentence(FUNDING_RECEIVED),
    })))
}

#[derive(Debug, Deserialize)]
pub struct HoldFundingBody {
    /// Why the provider is holding the funds, in the provider's own words.
    pub reason: Option<String>,
}

/// POST /api/v1/admin/treasury/funding/:id/hold — the provider is holding money that had cleared.
///
/// The mirror of `clear_funding`: the balance stops counting it, so payouts it was backing are held
/// again. Guarded on the row being cleared, so it can never double-debit. No provider call and no money
/// movement — this records a hold that already exists at the provider (kanban t_8e014de6).
pub async fn hold_funding(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<HoldFundingBody>,
) -> Result<Json<Value>, AppError> {
    let funding_id =
        Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("id is not a uuid".into()))?;

    let mut tx = s.db.begin().await?;
    let row: Option<(Decimal, String)> = sqlx::query_as(
        r#"UPDATE treasury_funding
              SET status = 'on_hold', cleared_at = NULL, held_reason = $2
            WHERE id = $1 AND status = 'received'
        RETURNING amount, business_name"#,
    )
    .bind(funding_id)
    .bind(body.reason.as_deref())
    .fetch_optional(&mut *tx)
    .await?;

    let Some((amount, business_name)) = row else {
        let existing: Option<String> =
            sqlx::query_scalar("SELECT status FROM treasury_funding WHERE id = $1")
                .bind(funding_id)
                .fetch_optional(&mut *tx)
                .await?;
        tx.rollback().await?;
        return match existing {
            None => Err(AppError::NotFound("no such payment".into())),
            Some(state) => Err(AppError::BadRequest(format!(
                "that payment is {state}, so there is nothing to put on hold: {}",
                funding_clears_sentence(&state)
            ))),
        };
    };

    // It no longer counts toward the balance, so it can no longer back a payout.
    sqlx::query(
        "UPDATE point_treasury SET total_revenue_collected = GREATEST(COALESCE(total_revenue_collected,0) - $1, 0),
                                   updated_at = now()",
    )
    .bind(amount)
    .execute(&mut *tx)
    .await?;

    let balance_after: Option<Decimal> = sqlx::query_scalar(
        "SELECT COALESCE(total_revenue_collected,0) - COALESCE(total_reimbursements_paid,0)
           FROM point_treasury LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;

    sqlx::query(
        r#"INSERT INTO journal_entries
               (id, tenant_id, entry_type, description, amount, direction, account,
                reference_id, reference_type, balance_after, created_at)
           VALUES ($1, NULL, 'funding_held', $2, $3, 'debit', 'treasury', $4,
                   'treasury_funding', $5, now())"#,
    )
    .bind(Uuid::new_v4())
    .bind(format!(
        "Payment for {business_name} put on hold by the provider — {} no longer counts toward the balance",
        float_rule::money(amount)
    ))
    .bind(amount)
    .bind(funding_id)
    .bind(balance_after)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Json(json!({
        "held": true,
        "id": funding_id,
        "amount": amount,
        "counts_toward_balance": false,
        "available_after": balance_after,
        "what_clears_it": funding_clears_sentence(FUNDING_ON_HOLD),
    })))
}

#[derive(Debug, Deserialize)]
pub struct RuleBody {
    pub on_float_breach: Option<String>,
    pub minimum_float: Option<Decimal>,
    /// Coverage condition: the float must cover this percentage of the points members hold.
    pub float_coverage_pct: Option<Decimal>,
    /// Burn condition: the float must hold this many months of recent redemptions.
    pub float_burn_months: Option<Decimal>,
}

/// PUT /api/v1/admin/treasury/rule — set the rule. Constrained in the DB too, so an unknown behaviour
/// cannot be configured and then silently ignored by the enforcement.
///
/// ARM (a), decided 2026-10-02 (kanban t_d5754642): a behaviour the enforcement does NOT perform is
/// REFUSED (400 naming it) instead of stored-and-ignored. The DB CHECK still admits the intended space,
/// so this handler is the only door that could save such a value — and it no longer can. Nothing is
/// written when the behaviour is refused, not even a valid `minimum_float` sent alongside it.
pub async fn set_rule(
    State(s): State<AppState>,
    Json(body): Json<RuleBody>,
) -> Result<Json<Value>, AppError> {
    if let Some(behaviour) = body.on_float_breach.as_deref() {
        if !on_breach_is_implemented(behaviour) {
            return Err(AppError::BadRequest(
                if UNIMPLEMENTED_ON_FLOAT_BREACH.contains(&behaviour) {
                    format!(
                        "on_float_breach '{}' is not implemented: the app can only hold a redemption that would breach the safety balance. Implemented: {}. Not implemented: {}. Nothing was saved.",
                        behaviour,
                        IMPLEMENTED_ON_FLOAT_BREACH.join(", "),
                        UNIMPLEMENTED_ON_FLOAT_BREACH.join(", ")
                    )
                } else {
                    format!(
                        "on_float_breach must be one of {} (implemented: {})",
                        on_breach_vocabulary(),
                        IMPLEMENTED_ON_FLOAT_BREACH.join(", ")
                    )
                },
            ));
        }
        sqlx::query("UPDATE point_treasury SET on_float_breach = $1, updated_at = now()")
            .bind(behaviour)
            .execute(&s.db)
            .await?;
    }
    if let Some(minimum) = body.minimum_float {
        if minimum < Decimal::ZERO {
            return Err(AppError::BadRequest(
                "minimum_float cannot be negative".into(),
            ));
        }
        sqlx::query("UPDATE point_treasury SET minimum_float = $1, updated_at = now()")
            .bind(minimum)
            .execute(&s.db)
            .await?;
    }
    // The two adaptive conditions. Zero would mean "protect nothing", so it is refused the same way an
    // unimplemented breach behaviour is: nothing is saved and the caller is told why.
    if let Some(coverage) = body.float_coverage_pct {
        if let Some(why) = float_rule::setting_refusal("float_coverage_pct", coverage) {
            return Err(AppError::BadRequest(why));
        }
        sqlx::query("UPDATE point_treasury SET float_coverage_pct = $1, updated_at = now()")
            .bind(coverage)
            .execute(&s.db)
            .await?;
    }
    if let Some(burn) = body.float_burn_months {
        if let Some(why) = float_rule::setting_refusal("float_burn_months", burn) {
            return Err(AppError::BadRequest(why));
        }
        sqlx::query("UPDATE point_treasury SET float_burn_months = $1, updated_at = now()")
            .bind(burn)
            .execute(&s.db)
            .await?;
    }
    Ok(Json(json!({"updated": true})))
}

/// GET /api/v1/admin/treasury/holds — rewards parked by the guard, and whether each one may be PAID
/// today. This is where a payout is shown, so it carries the rule: `payout_rule` at the top and
/// `payable` / `blocked_because` per row, computed by the SAME `judge_payout` the approve arm
/// enforces (David, 2026-12-01, kanban t_d3715c95). It is a read: one position load for the whole
/// page, and the breach counter is never touched.
pub async fn list_holds(State(s): State<AppState>) -> Result<Json<Value>, AppError> {
    let rows: Vec<(
        Uuid,
        Option<Uuid>,
        Option<String>,
        i64,
        Decimal,
        Decimal,
        String,
        Option<String>,
    )> = sqlx::query_as(
        r#"SELECT id, business_id, business_name, points, amount, shortfall, status, reason
             FROM treasury_holds ORDER BY created_at DESC LIMIT 200"#,
    )
    .fetch_all(&s.db)
    .await?;

    let position = load_position(&s).await?;
    // ONE read of every unsettled payment for the whole page, matched per hold in memory — a per-row
    // query would turn a 200-row page into 200 round trips.
    let all_uncleared = uncleared_funds(&s).await?;
    let position_verdict = position.as_ref().map(|p| {
        float_rule::evaluate(
            p.available,
            Some(p.outstanding_liability),
            Some(p.monthly_burn),
            &p.rule,
        )
    });
    // The page-level sentence. When any balance behind any payout has money still on its way, THAT is
    // the reason payouts are held, so it is the sentence the operator reads first.
    let rule_sentence = if !all_uncleared.is_empty() {
        uncleared_sentence(&all_uncleared)
    } else {
        match &position_verdict {
            Some(v) => payout_rule_sentence(v),
            None => {
                "Payouts are held: there is no treasury row, so nothing is funding redemptions."
                    .to_string()
            }
        }
    };

    let items: Vec<Value> = rows
        .into_iter()
        .map(
            |(id, business_id, business, points, amount, shortfall, status, reason)| {
                // Money behind THIS payout that has not cleared. The rule is judged by the SAME function
                // the approve arm enforces, so the button and the API cannot disagree.
                let behind = uncleared_for(&all_uncleared, business_id, business.as_deref());
                let uncleared_amount: Decimal = behind.iter().map(|i| i.amount).sum();
                // Only a PENDING hold can be paid, and only once the balance behind it has cleared AND
                // the float clears with that payment leaving it. A resolved hold keeps `payable: false`
                // so no caller can re-pay it.
                let (payable, blocked_because) = if status == "pending" {
                    match judge_payout_with_clearing(position.as_ref(), amount, &behind) {
                        FloatCheck::Allowed { .. } => (true, None),
                        FloatCheck::Breached { reason, .. } => (false, Some(reason)),
                    }
                } else {
                    (false, None)
                };
                json!({"id": id, "business_name": business, "points": points, "amount": amount,
                   "shortfall": shortfall, "status": status, "reason": reason,
                   "payable": payable, "blocked_because": blocked_because,
                   // The clearing state, stated beside the amount: has the money behind this payout
                   // actually arrived, and if not, which payment is outstanding and what clears it.
                   "balance_cleared": behind.is_empty(),
                   "uncleared_amount": uncleared_amount,
                   "pending_items": behind})
            },
        )
        .collect();

    Ok(Json(json!({
        "items": items,
        "payout_rule": PAYOUT_RULE,
        "payout_rule_plain_english": rule_sentence,
        "uncleared_amount": all_uncleared.iter().map(|i| i.amount).sum::<Decimal>(),
        "uncleared_count": all_uncleared.len(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct ResolveBody {
    /// 'approved' pays the held reward — but ONLY once the float clears every condition (409 otherwise);
    /// 'declined' refuses it. Nothing is ever paid against a balance that has not cleared.
    pub decision: String,
    pub note: Option<String>,
}

/// POST /api/v1/admin/treasury/holds/:id/resolve — a human decides a parked redemption.
pub async fn resolve_hold(
    State(s): State<AppState>,
    user: AuthenticatedUser,
    Path(id): Path<String>,
    Json(body): Json<ResolveBody>,
) -> Result<Json<Value>, AppError> {
    if body.decision != "approved" && body.decision != "declined" {
        return Err(AppError::BadRequest(
            "decision must be approved or declined".into(),
        ));
    }
    let hold_id =
        Uuid::parse_str(&id).map_err(|_| AppError::BadRequest("id is not a uuid".into()))?;

    let row: Option<(Decimal, String, Option<String>, Option<Uuid>)> = sqlx::query_as(
        "SELECT amount, status, business_name, business_id FROM treasury_holds WHERE id = $1",
    )
    .bind(hold_id)
    .fetch_optional(&s.db)
    .await?;
    let (amount, status, business, business_id) =
        row.ok_or_else(|| AppError::NotFound("no such hold".into()))?;
    if status != "pending" {
        return Err(AppError::BadRequest(format!(
            "that hold is already {status}"
        )));
    }

    // ── THE PAYOUT RULE: HOLD UNTIL THE BALANCE CLEARS (David, 2026-12-01, kanban t_d3715c95) ─────
    // This is the one live arm that pays money out of the treasury, so it is the arm the rule binds.
    // The gate runs BEFORE the write below: a refused approval must leave the hold PENDING, otherwise
    // the row would record a payment nobody made and the next reader would believe it.
    if body.decision == "approved" {
        if let FloatCheck::Breached {
            available,
            shortfall,
            failed_label,
            reason,
            failed_rules,
            ..
        } = check_float(&s, amount, business_id, business.as_deref()).await?
        {
            let _ = (&shortfall, &failed_label);
            // The tail names the ONE thing that releases THIS refusal: an unsettled payment is cleared
            // by clearing it; a short float is cleared by a top-up. Never tell an operator to top up
            // when the money is merely on its way.
            let tail = if failed_rules.contains(&"uncleared") {
                "Nothing was paid and the hold is still pending: clear the payment named above, then pay it."
                    .to_string()
            } else {
                format!(
                    "Nothing was paid (the float holds {}) and the hold is still pending: record the \
                     top-up, then pay it.",
                    float_rule::money(available)
                )
            };
            return Err(AppError::Conflict(format!(
                "Payout held — the balance has not cleared. {reason} {tail}"
            )));
        }
    }

    sqlx::query(
        "UPDATE treasury_holds SET status = $1, resolved_by = $2, resolved_at = now(), reason = $3 WHERE id = $4",
    )
    .bind(&body.decision)
    .bind(Uuid::parse_str(&user.account_id).ok())
    .bind(&body.note)
    .bind(hold_id)
    .execute(&s.db)
    .await?;

    if body.decision == "approved" {
        // Past the gate above: every condition still holds with this payment leaving the float.
        // Approving stays a human decision (nothing is paid automatically) and, like every other
        // movement of money, it goes in the ledger.
        sqlx::query(
            "UPDATE point_treasury SET total_reimbursements_paid = COALESCE(total_reimbursements_paid,0) + $1,
                                       updated_at = now()",
        )
        .bind(amount)
        .execute(&s.db)
        .await?;
    }

    let balance_after: Option<Decimal> = sqlx::query_scalar(
        "SELECT COALESCE(total_revenue_collected,0) - COALESCE(total_reimbursements_paid,0)
           FROM point_treasury LIMIT 1",
    )
    .fetch_optional(&s.db)
    .await?;

    ledger(
        &s,
        "hold_resolved",
        &format!(
            "Held reward {} for {}",
            if body.decision == "approved" {
                "paid"
            } else {
                "refused"
            },
            business.as_deref().unwrap_or("unknown business")
        ),
        amount,
        if body.decision == "approved" {
            "debit"
        } else {
            "credit"
        },
        Some(hold_id),
        "treasury_hold",
        balance_after,
    )
    .await?;

    Ok(Json(
        json!({"resolved": true, "decision": body.decision, "available_after": balance_after}),
    ))
}

/// GET /api/v1/treasury/rules — WHAT THE BUSINESSES READ.
///
/// David: *"those rules need to be added into it so the businesses understand"*. Generated from the rule
/// actually in force, so the published rules and the enforcement cannot drift apart.
pub async fn get_business_rules(State(s): State<AppState>) -> Result<Json<Value>, AppError> {
    let row: Option<(
        Option<Decimal>,
        Option<String>,
        Option<Decimal>,
        Option<Decimal>,
    )> = sqlx::query_as(
        "SELECT minimum_float, on_float_breach, float_coverage_pct, float_burn_months
           FROM point_treasury LIMIT 1",
    )
    .fetch_optional(&s.db)
    .await?;
    let (minimum, behaviour, coverage_col, burn_col) = row.unwrap_or((None, None, None, None));
    let minimum = minimum.unwrap_or(Decimal::ZERO);
    let stored = behaviour.unwrap_or_else(|| "hold".into());
    let rule = float_rule::rule_from_columns(coverage_col, burn_col, minimum);
    // The conditions are stated as TEXT (thresholds), never as the live position: this page is public,
    // and publishing the programme's real balance would hand every reader the treasury. The rule the app
    // APPLIES is published — never a stored setting the enforcement does not perform — so this page
    // describes what the software DOES and a value it cannot perform never gets a promise here.
    let applied = effective_rule(&stored);
    let on_breach = on_breach_sentence(&rule, &stored);

    let conditions = float_rule::rule_conditions_plain_english(&rule);
    Ok(Json(json!({
        "safety_balance": minimum,
        "float_coverage_pct": rule.coverage_pct,
        "float_burn_months": rule.burn_months,
        "conditions": conditions,
        "rule_in_force": applied,
        // What the row stores. Equals `rule_in_force` unless the column was written outside this API
        // (which refuses an unimplemented value) — surfaced so a divergence is visible, not silent.
        "stored_setting": stored,
        "rules": [
            "Businesses fund the rewards their customers earn before they are earned.",
            conditions[0].clone(),
            conditions[1].clone(),
            conditions[2].clone(),
            on_breach,
            // THE CLEARING HALF (kanban t_8e014de6). David's rule is "hold until the balance clears", and
            // a balance has not cleared while a payment behind it is still on its way.
            "Money a business pays in counts toward the balance only once it has CLEARED. While a payment is pending or on hold with the provider, it counts toward nothing and the payouts it would fund are held until it settles.",
            "Every payment in and every reward paid out is recorded, and businesses can see both.",
        ],
        // THE PAYOUT RULE (David, 2026-12-01, kanban t_d3715c95), stated as the RULE and never as the
        // live position: this page is public, and publishing the programme's balance would hand every
        // reader the treasury. The numbers stay in the console.
        "payout_rule": PAYOUT_RULE,
        "payout_rule_plain_english": "A payment to a business is released only once the balance behind it has cleared: every payment that business paid in must have settled at the bank or provider, and the float must clear all three conditions. While any payment is pending or on hold, the payout it would fund is held — the customer keeps the reward they were already given, nothing is taken back, and the business is told which payment is outstanding, which condition is short and by how much, before it tops up.",
        // WHAT IS EXPECTED OF THE BUSINESS — the same conditions, said as a duty.
        "what_is_expected_of_you": [
            "Fund your programme before you launch it: rewards are paid out of money you have put in.",
            "Top up BEFORE you grow. A promotion raises redemptions immediately, so the float has to be ahead of it.",
            "A payment counts only once it has cleared. While one is pending or on hold with the provider, it cannot pay a reward and the console names it until it settles.",
            "If any condition is short, the payment to you for each new redemption is held — it does not vanish. Payouts are held until the balance clears all three conditions; the customer has already been given their reward and nothing is taken back.",
            "You are always told which condition is short and by how much, in plain numbers.",
        ],
    })))
}

/// THE FLOAT GUARD — the rule David asked for, in one place so every payer uses the same test.
///
/// Measured before this existed: `minimum_float` was read for display and compared against NOTHING, so a
/// redemption could take the programme below its safety balance with no record and no warning. The live
/// treasury row (issued=110, redeemed=200, collected=1.10, reimbursed=1.60, min_float=100.00) is what
/// that looks like after the fact.
///
/// The guard applies the SAME three-condition rule the console shows (`float_rule::evaluate`) — coverage
/// against the outstanding liability, burn against trailing-30-day redemptions, and the floor — to the
/// position the payout would LEAVE BEHIND. That is the same "after this payment" test the single floor
/// rule always used, extended to all three: a verdict the display would call unsafe can never be paid
/// here, and the reason names WHICH condition is short.
///
/// Returns whether `amount` may leave the treasury right now. It never silently refuses and never
/// silently pays: the caller gets a verdict, and a breach is counted.
///
/// WIRED 2026-12-01 (kanban t_d3715c95): `resolve_hold`'s approve decision calls `check_float` before
/// it writes anything, so this is the contract the ONE live payout arm honours — and the contract a
/// returning redemption path must call too. Never call it from a read path (it counts a breach);
/// `list_holds` uses the pure `judge_payout` instead. Never delete it to satisfy a dead-code census.
#[derive(Debug)]
pub enum FloatCheck {
    /// Every condition still holds after the payment. Pay it.
    Allowed { available: Decimal },
    /// The payment would leave a condition short. The caller records a hold.
    Breached {
        available: Decimal,
        /// How much more the float needs to pass EVERY condition (0 when only one is short and it is
        /// the binding one).
        shortfall: Decimal,
        /// Machine keys of the short conditions, e.g. `["coverage"]`.
        failed_rules: Vec<&'static str>,
        /// The short condition's human label, for the hold record.
        failed_label: String,
        /// One plain sentence naming the condition and the numbers.
        reason: String,
        behaviour: String,
    },
}

/// Judge a payout of `amount` against a LOADED position — the ONE verdict every payer and every
/// display shares. Pure (no query, no counter), so a read may call it per row and a write may refuse
/// before it touches anything.
///
/// The test is the position the payment would LEAVE BEHIND, not today's position: a payment that
/// clears today's floor but not tomorrow's is the one that runs the programme dry, so "the balance has
/// cleared" means all three conditions still hold AFTER the money leaves.
pub(crate) fn judge_payout(position: Option<&FloatPosition>, amount: Decimal) -> FloatCheck {
    // No treasury row = nothing is funding redemptions. Treat it as breached rather than as "no limit",
    // because the safe default is to stop paying out of a pot that does not exist.
    let Some(p) = position else {
        return FloatCheck::Breached {
            available: Decimal::ZERO,
            shortfall: amount.max(Decimal::ZERO),
            failed_rules: vec!["floor"],
            failed_label: "Floor".into(),
            reason: "There is no treasury row, so nothing is funding redemptions.".into(),
            behaviour: "hold".into(),
        };
    };

    let behaviour = effective_rule(&p.stored_behaviour).to_string();

    if amount <= Decimal::ZERO {
        return FloatCheck::Allowed {
            available: p.available,
        };
    }

    let verdict = float_rule::evaluate(
        p.available - amount,
        Some(p.outstanding_liability),
        Some(p.monthly_burn),
        &p.rule,
    );

    if verdict.safe {
        return FloatCheck::Allowed {
            available: p.available,
        };
    }

    FloatCheck::Breached {
        available: p.available,
        shortfall: verdict.shortfall(),
        failed_rules: verdict.failed_keys(),
        failed_label: verdict
            .failures()
            .first()
            .map(|o| o.label.to_string())
            .unwrap_or_else(|| "Float".into()),
        reason: format!(
            "Payout held until the balance clears — paying {} would leave the float short. {} Top up {} to release this payout.",
            float_rule::money(amount),
            verdict
                .failures()
                .first()
                .map(|o| o.sentence.clone())
                .unwrap_or_default(),
            float_rule::money(verdict.shortfall())
        ),
        behaviour,
    }
}

/// Judge a payout against BOTH halves of the rule: the money behind the balance must have CLEARED (no
/// pending or provider-held payment), and the float must still clear all three conditions after the
/// payment. The balance half is checked first because it is the more specific answer — "your payment has
/// not arrived" is a different problem from "your float is short", and the operator is told which one it
/// is and what clears it.
pub(crate) fn judge_payout_with_clearing(
    position: Option<&FloatPosition>,
    amount: Decimal,
    uncleared: &[UnclearedItem],
) -> FloatCheck {
    if !uncleared.is_empty() {
        let total: Decimal = uncleared.iter().map(|i| i.amount).sum();
        return FloatCheck::Breached {
            available: position.map(|p| p.available).unwrap_or(Decimal::ZERO),
            shortfall: total,
            failed_rules: vec!["uncleared"],
            failed_label: "Uncleared funds".into(),
            reason: uncleared_sentence(uncleared),
            behaviour: effective_rule(
                position
                    .map(|p| p.stored_behaviour.as_str())
                    .unwrap_or("hold"),
            )
            .to_string(),
        };
    }
    judge_payout(position, amount)
}

/// THE PAYOUT GATE. Every arm that pays money out of the treasury asks this first, and a `Breached`
/// verdict means HOLD — the payout rule at the top of this file (David, 2026-12-01): the balance behind
/// the payout must have CLEARED (no pending or provider-held payment for that business) AND the float must
/// still clear all three conditions with the payment leaving it.
///
/// The breach counter lives here rather than in `judge_payout` because a read must never move a
/// counter: this is called only by a payer, so `float_breaches` reads as "times we were asked to pay
/// out and could not".
pub async fn check_float(
    s: &AppState,
    amount: Decimal,
    business_id: Option<Uuid>,
    business_name: Option<&str>,
) -> Result<FloatCheck, AppError> {
    let position = load_position(s).await?;
    let all = uncleared_funds(s).await?;
    let behind = uncleared_for(&all, business_id, business_name);
    let verdict = judge_payout_with_clearing(position.as_ref(), amount, &behind);
    if matches!(&verdict, FloatCheck::Breached { .. }) {
        sqlx::query(
            "UPDATE point_treasury SET float_breaches = COALESCE(float_breaches,0) + 1,
                                       last_breach_at = now(), updated_at = now()",
        )
        .execute(&s.db)
        .await?;
    }
    Ok(verdict)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    /// A programme holding `available`, with a $100 floor and nothing outstanding or burning, so the
    /// floor is the condition that decides these cases.
    fn position(available: &str) -> FloatPosition {
        FloatPosition {
            available: dec(available),
            outstanding_liability: dec("0"),
            monthly_burn: dec("0"),
            rule: float_rule::rule_from_settings(Some("100"), Some("1"), dec("100")),
            stored_behaviour: "hold".into(),
        }
    }

    #[test]
    fn a_cleared_float_releases_the_payout() {
        let p = position("250");
        match judge_payout(Some(&p), dec("20")) {
            FloatCheck::Allowed { available } => assert_eq!(available, dec("250")),
            other => panic!("expected Allowed, got {other:?}"),
        }
    }

    #[test]
    fn a_short_float_holds_the_payout_and_names_the_condition() {
        let p = position("40");
        match judge_payout(Some(&p), dec("20")) {
            FloatCheck::Breached {
                shortfall,
                failed_rules,
                failed_label,
                reason,
                ..
            } => {
                assert_eq!(failed_rules, vec!["floor"]);
                assert_eq!(failed_label, "Floor");
                // holds 40, paying 20 leaves 20 against a 100 floor -> top up 80 to release it
                assert_eq!(shortfall, dec("80"));
                assert!(reason.contains("held until the balance clears"), "{reason}");
                assert!(reason.contains("$80"), "{reason}");
            }
            other => panic!("expected Breached, got {other:?}"),
        }
    }

    #[test]
    fn the_test_is_the_position_the_payment_leaves_behind() {
        // 150 clears the $100 floor TODAY, but paying 60 would leave 90 — so the payout is held.
        let p = position("150");
        assert!(matches!(
            judge_payout(Some(&p), dec("60")),
            FloatCheck::Breached { .. }
        ));
        // The same payment against a float that still clears after it is released.
        let p = position("160");
        assert!(matches!(
            judge_payout(Some(&p), dec("60")),
            FloatCheck::Allowed { .. }
        ));
    }

    #[test]
    fn no_treasury_row_holds_every_payout() {
        assert!(matches!(
            judge_payout(None, dec("5")),
            FloatCheck::Breached { .. }
        ));
        // Even a zero-amount request is refused: there is no pot to pay from.
        assert!(matches!(
            judge_payout(None, Decimal::ZERO),
            FloatCheck::Breached { .. }
        ));
    }

    #[test]
    fn a_zero_amount_payout_is_allowed_against_a_cleared_float() {
        let p = position("500");
        assert!(matches!(
            judge_payout(Some(&p), Decimal::ZERO),
            FloatCheck::Allowed { .. }
        ));
    }

    // ── MONEY IN HAS TO CLEAR (kanban t_8e014de6) ───────────────────────────────────────────────────

    fn uncleared_payment(status: &str, amount: &str, business: &str) -> UnclearedItem {
        UnclearedItem {
            id: Uuid::new_v4(),
            business_id: None,
            business_name: business.into(),
            amount: dec(amount),
            method: "bank_transfer".into(),
            reference: Some("ACH-77".into()),
            status: status.into(),
            received_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn a_pending_payment_holds_the_payout_and_names_what_is_pending() {
        // A float with plenty of headroom: the ONLY reason this payout is held is that the money behind
        // the balance has not arrived.
        let p = position("5000");
        let pending = vec![uncleared_payment(FUNDING_PENDING, "250", "Acme")];
        match judge_payout_with_clearing(Some(&p), dec("40"), &pending) {
            FloatCheck::Breached {
                failed_rules,
                reason,
                shortfall,
                ..
            } => {
                assert_eq!(failed_rules, vec!["uncleared"]);
                assert_eq!(shortfall, dec("250"));
                assert!(reason.contains("has not cleared"), "{reason}");
                assert!(reason.contains("$250"), "{reason}");
                assert!(reason.contains("ACH-77"), "{reason}");
                assert!(reason.contains("mark it cleared"), "{reason}");
            }
            other => panic!("expected Breached, got {other:?}"),
        }
    }

    #[test]
    fn once_the_same_payment_clears_the_same_payout_is_allowed() {
        let p = position("5000");
        assert!(matches!(
            judge_payout_with_clearing(Some(&p), dec("40"), &[]),
            FloatCheck::Allowed { .. }
        ));
    }

    #[test]
    fn money_on_hold_with_the_provider_also_holds_the_payout() {
        let p = position("5000");
        let held = vec![uncleared_payment(FUNDING_ON_HOLD, "90", "Acme")];
        match judge_payout_with_clearing(Some(&p), dec("10"), &held) {
            FloatCheck::Breached { reason, .. } => {
                assert!(reason.contains("on hold with the provider"), "{reason}");
                assert!(reason.contains("$90"), "{reason}");
            }
            other => panic!("expected Breached, got {other:?}"),
        }
    }

    #[test]
    fn uncleared_money_is_matched_to_its_own_business() {
        let all = vec![uncleared_payment(FUNDING_PENDING, "100", "Acme Ltd")];
        // Same business by name (case and spacing do not matter) — held.
        assert_eq!(uncleared_for(&all, None, Some("  acme ltd ")).len(), 1);
        // A different business is not frozen by Acme's unsettled ACH.
        assert!(uncleared_for(&all, None, Some("Beta Corp")).is_empty());
        // A payout with no business at all cannot be attributed, so it is held against every one.
        assert_eq!(uncleared_for(&all, None, None).len(), 1);
        assert_eq!(uncleared_for(&all, None, Some("   ")).len(), 1);
    }

    #[test]
    fn the_clearing_vocabulary_maps_and_refuses_instead_of_guessing() {
        assert_eq!(
            funding_status_from_clearing(None).unwrap(),
            FUNDING_RECEIVED
        );
        assert_eq!(
            funding_status_from_clearing(Some("cleared")).unwrap(),
            FUNDING_RECEIVED
        );
        assert_eq!(
            funding_status_from_clearing(Some("pending")).unwrap(),
            FUNDING_PENDING
        );
        assert_eq!(
            funding_status_from_clearing(Some("on_hold")).unwrap(),
            FUNDING_ON_HOLD
        );
        assert!(funding_status_from_clearing(Some("probably")).is_err());
        assert!(funding_is_uncleared(FUNDING_PENDING));
        assert!(funding_is_uncleared(FUNDING_ON_HOLD));
        assert!(!funding_is_uncleared(FUNDING_RECEIVED));
        assert!(!funding_is_uncleared(FUNDING_REFUNDED));
    }
}
