//! `referral_vesting` — WHEN a referral becomes money (David, 2026-12-07: **verified purchase**).
//!
//! # The decision this module implements
//!
//! A referral SIGNUP alone earns ZERO. The row is parked as `pending` — with the signup timestamp the
//! door already recorded — and it pays only when the PAYMENT PATH records a verified purchase for
//! that friend. The trigger is per campaign (`campaigns.config.referral_vesting_trigger`):
//!
//!   * `verified_purchase` (default, recommended) — the row above.
//!   * `signup` — the pre-2026-12-07 behaviour (pay on arrival), but routed through the same ledger so
//!     a second arrival for the same friend cannot pay twice.
//!
//! # Where a verified purchase comes from (never a client claim)
//!
//! Two doors only, both server-side:
//!   1. a SIGNED provider delivery accepted on `POST /api/payment-webhooks/{stripe,nmi,epi}`
//!      (`payment_processors::webhooks` calls `record` after `slots::record_event` accepted it), or
//!   2. an authenticated OWNER recording a manual sale (`POST …/referral-credits/manual-sale`).
//!
//! `classify` reads the provider's own words. Anything that is not money — a booking, an opt-in, a
//! trial start, a created-but-unpaid intent — is `None`, so it cannot vest anything.
//!
//! # Idempotency and history
//!
//! `referral_credits` is the ledger: a `credit` row is money paid, a `pending` row is worth 0, and a
//! `debit` row is a reversal (negative points) — never an edit of history. The unique indexes in
//! `20261211_referral_verified_purchase_vesting.sql` are the guarantee: one vested credit per friend,
//! one credit per purchase id (even after a reversal), one debit per side per credit.
//!
//! The ladder itself (points, caps, milestones, abuse rules) is untouched — this module only decides
//! WHEN `referral_engine::settle` is allowed to pay it.

use crate::error::AppError;
use crate::referral_engine::{self, CampaignRef, Ladder};
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

pub const TRIGGER_PURCHASE: &str = "verified_purchase";
pub const TRIGGER_SIGNUP: &str = "signup";

/// The sentence an operator reads for a trigger. The console and the API both render THIS.
pub fn trigger_label(trigger: &str) -> &'static str {
    match trigger {
        TRIGGER_SIGNUP => "Credited as soon as they sign up",
        _ => "Credit after a verified purchase",
    }
}

/// The pending / vested / reversed / total counts for one campaign's referral-credit ledger.
/// The ONE server function both the REST list (`referral_credits_handler::get_credits`) and the
/// MCP door (`incentiveswift_referral_credit_counts`) call, so the two surfaces can never disagree.
pub async fn credit_counts(
    pool: &sqlx::PgPool,
    campaign_id: Uuid,
) -> Result<(i64, i64, i64, i64), AppError> {
    let row = sqlx::query(
        "SELECT count(*) FILTER (WHERE status = 'pending'), \
                count(*) FILTER (WHERE status = 'vested'), \
                count(*) FILTER (WHERE status = 'reversed'), \
                count(*) \
         FROM referral_credits WHERE campaign_id = $1",
    )
    .bind(campaign_id)
    .fetch_one(pool)
    .await?;
    Ok((row.get(0), row.get(1), row.get(2), row.get(3)))
}

/// One purchase/refund fact, as read off a provider delivery or an operator form.
pub struct Purchase<'a> {
    pub account_id: Uuid,
    /// `stripe` | `nmi` | `epi` | `operator`
    pub source: &'a str,
    /// `purchase` | `refund`
    pub kind: &'a str,
    pub purchase_id: &'a str,
    pub buyer_email: &'a str,
    pub amount_cents: Option<i64>,
    pub currency: &'a str,
    pub detail: &'a str,
}

/// A classified delivery. `kind` is a `&'static str` so a caller cannot invent a third kind.
pub struct Event {
    pub kind: &'static str,
    pub purchase_id: String,
    pub buyer_email: String,
    pub amount_cents: Option<i64>,
    pub currency: String,
}

/// The friend key a credit is keyed on: the address when a door gave us one, else the contact id.
/// Stored in `referral_credits.referred_email` — the unique indexes read it, so it must be stable.
pub fn friend_key(email: Option<&str>, contact: Uuid) -> String {
    match email.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => e.to_lowercase(),
        None => format!("contact:{contact}"),
    }
}

/// A friend's address from the contacts row, when the door did not carry one.
async fn email_of(pool: &sqlx::PgPool, contact_id: Uuid) -> Option<String> {
    let row = sqlx::query("SELECT email FROM contacts WHERE id = $1")
        .bind(contact_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()?;
    row.get::<Option<String>, _>("email")
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty())
}

/// Resolve the friend key for a signup: the address the door carried, else the contact's own.
async fn resolve_friend_key(pool: &sqlx::PgPool, email: Option<&str>, contact: Uuid) -> String {
    let direct = friend_key(email, contact);
    if direct.starts_with("contact:") {
        if let Some(found) = email_of(pool, contact).await {
            return found;
        }
    }
    direct
}

/// Is this friend ALREADY paid in this campaign? (a vest that survives a reversal must not be
/// re-parked as pending — the same payment cannot mint a second credit anyway.)
async fn already_vested(
    pool: &sqlx::PgPool,
    account_id: Uuid,
    campaign_id: Uuid,
    referrer: Uuid,
    key: &str,
) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM referral_credits \
         WHERE account_id = $1 AND campaign_id = $2 AND kind = 'credit' AND status = 'vested' \
           AND referrer_contact_id = $3 AND lower(referred_email) = lower($4)",
    )
    .bind(account_id)
    .bind(campaign_id)
    .bind(referrer)
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap_or(0)
        > 0
}

// ── The signup side ─────────────────────────────────────────────────────────────────────────────

/// Park a referral as PENDING: worth zero, waiting for the payment path. Idempotent — a friend who
/// submits twice waits once (`referral_credits_one_pending`).
pub async fn park_pending(
    state: &AppState,
    camp: &CampaignRef,
    referral_id: Uuid,
    referrer: Uuid,
    earning_contact_id: Uuid,
    referee_email: Option<&str>,
    already_converted: bool,
    action_type: &str,
) -> Result<(), AppError> {
    let key = resolve_friend_key(&state.db, referee_email, earning_contact_id).await;

    // A referral already vested (or converted) adds nothing on a second arrival.
    if already_converted
        || already_vested(&state.db, camp.account_id, camp.id, referrer, &key).await
    {
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO referral_credits \
         (account_id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, \
          referred_email, trigger, kind, side, status, points, detail) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'credit', 'referrer', 'pending', 0, $8) \
         ON CONFLICT DO NOTHING",
    )
    .bind(camp.account_id)
    .bind(camp.id)
    .bind(referral_id)
    .bind(referrer)
    .bind(earning_contact_id)
    .bind(&key)
    .bind(referral_engine::vesting_trigger(&camp.config))
    .bind(format!(
        "signed up via {action_type}; waiting for a verified purchase"
    ))
    .execute(&state.db)
    .await?;

    // Keep the door's own record complete: the friend's address, when it arrived with this event.
    sqlx::query(
        "UPDATE campaign_referrals SET referee_email = COALESCE(referee_email, $2) WHERE id = $1",
    )
    .bind(referral_id)
    .bind(referee_email.map(str::trim).filter(|e| !e.is_empty()))
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Claim the signup-trigger vest for this friend. `Ok(false)` means the friend was already paid —
/// the database's unique index said so, and paying twice would be a double-pay.
#[allow(clippy::too_many_arguments)]
pub async fn claim_signup(
    state: &AppState,
    camp: &CampaignRef,
    referral_id: Uuid,
    referrer: Uuid,
    earning_contact_id: Uuid,
    referee_email: Option<&str>,
    action_type: &str,
    ladder: &Ladder,
) -> Result<Option<Uuid>, AppError> {
    let key = resolve_friend_key(&state.db, referee_email, earning_contact_id).await;
    let row = sqlx::query(
        "INSERT INTO referral_credits \
         (account_id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, \
          referred_email, trigger, kind, side, status, points, referee_points, detail, vested_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'signup', 'credit', 'referrer', 'vested', $7, $8, $9, now()) \
         ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(camp.account_id)
    .bind(camp.id)
    .bind(referral_id)
    .bind(referrer)
    .bind(earning_contact_id)
    .bind(&key)
    .bind(ladder.referrer_points)
    .bind(ladder.referee_points)
    .bind(format!("credited on signup via {action_type}"))
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(|r| r.get::<Uuid, _>("id")))
}

/// What the ladder actually paid, written back onto the claim row so the console quotes the truth.
pub async fn stamp_points(
    pool: &sqlx::PgPool,
    credit_id: Uuid,
    referrer_points: i32,
    referee_points: i32,
    detail: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE referral_credits SET points = $2, referee_points = $3, detail = $4 WHERE id = $1",
    )
    .bind(credit_id)
    .bind(referrer_points)
    .bind(referee_points)
    .bind(detail)
    .execute(pool)
    .await?;
    Ok(())
}

// ── The payment side ────────────────────────────────────────────────────────────────────────────

/// Record one payment fact and act on it. The insert into `verified_purchases` is the replay gate:
/// `Ok(recorded=false)` means this exact event was already seen and nothing changed twice.
pub async fn record(state: &AppState, p: Purchase<'_>) -> Result<Value, AppError> {
    if p.purchase_id.trim().is_empty() {
        return Ok(json!({
            "recorded": false,
            "reason": "the event carried no purchase id, so it cannot be keyed and nothing changed",
        }));
    }
    let inserted = sqlx::query(
        "INSERT INTO verified_purchases \
         (account_id, source, kind, purchase_id, buyer_email, amount_cents, currency, detail) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(p.account_id)
    .bind(p.source)
    .bind(p.kind)
    .bind(p.purchase_id.trim())
    .bind(p.buyer_email.trim().to_lowercase())
    .bind(p.amount_cents)
    .bind(p.currency)
    .bind(p.detail)
    .fetch_optional(&state.db)
    .await?;

    if inserted.is_none() {
        return Ok(json!({
            "recorded": false,
            "reason": "this exact purchase event was already recorded; nothing changed twice",
            "purchase_id": p.purchase_id,
        }));
    }

    if p.kind == "refund" {
        return reverse(state, p.account_id, p.purchase_id).await;
    }
    vest(state, &p).await
}

/// Vest every PENDING referral waiting on this friend. One credit per friend, keyed on the purchase.
async fn vest(state: &AppState, p: &Purchase<'_>) -> Result<Value, AppError> {
    let email = p.buyer_email.trim().to_lowercase();
    if email.is_empty() {
        return Ok(json!({
            "recorded": true,
            "vested": 0,
            "reason": "the event carried no buyer address, so no referral could be matched",
        }));
    }

    // The friend may have signed up without an address: match their contact-keyed pending rows too.
    let contact_keys: Vec<String> =
        sqlx::query_scalar("SELECT 'contact:' || id::text FROM contacts WHERE account_id = $1 AND lower(trim(email)) = $2")
            .bind(p.account_id)
            .bind(&email)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();

    let rows = sqlx::query(
        "SELECT id, campaign_id, referral_id, referrer_contact_id, referred_contact_id \
         FROM referral_credits \
         WHERE account_id = $1 AND kind = 'credit' AND status = 'pending' \
           AND (lower(referred_email) = $2 OR referred_email = ANY($3)) \
         ORDER BY created_at",
    )
    .bind(p.account_id)
    .bind(&email)
    .bind(&contact_keys)
    .fetch_all(&state.db)
    .await?;

    let mut vested: Vec<Value> = Vec::new();
    for r in rows {
        let credit_id: Uuid = r.get("id");
        let campaign_id: Uuid = r.get("campaign_id");
        let referral_id: Uuid = r.get("referral_id");
        let referrer: Uuid = r.get("referrer_contact_id");
        let referred: Option<Uuid> = r.get("referred_contact_id");

        let camp = referral_engine::load_campaign(&state.db, campaign_id).await?;
        let ladder = referral_engine::load_ladder(&state.db, &camp).await;

        // Claim: only a row that is still pending can become vested. A concurrent delivery that
        // already claimed it returns no row here and is skipped.
        let claimed = sqlx::query(
            "UPDATE referral_credits SET status = 'vested', vested_at = now(), purchase_id = $2, \
                    purchase_source = $3, amount_cents = $4, currency = $5, points = $6, \
                    referee_points = $7, detail = $8 \
             WHERE id = $1 AND status = 'pending' RETURNING id",
        )
        .bind(credit_id)
        .bind(p.purchase_id.trim())
        .bind(p.source)
        .bind(p.amount_cents)
        .bind(p.currency)
        .bind(ladder.referrer_points)
        .bind(ladder.referee_points)
        .bind(format!(
            "credited on a verified purchase {} ({})",
            p.purchase_id.trim(),
            p.source
        ))
        .fetch_optional(&state.db)
        .await?;
        if claimed.is_none() {
            continue;
        }

        let (paid_referrer, paid_referee, _milestone) = referral_engine::settle(
            state,
            &camp,
            referral_id,
            referrer,
            referred,
            &ladder,
            "verified_purchase",
        )
        .await?;

        stamp_points(
            &state.db,
            credit_id,
            paid_referrer,
            paid_referee,
            &format!(
                "credited on a verified purchase {} ({})",
                p.purchase_id.trim(),
                p.source
            ),
        )
        .await?;

        vested.push(json!({
            "credit_id": credit_id,
            "campaign_slug": camp.slug,
            "referrer_points": paid_referrer,
            "referee_points": paid_referee,
        }));
    }

    Ok(json!({
        "recorded": true,
        "vested": vested.len(),
        "credits": vested,
        "reason": if vested.is_empty() {
            "no referral was waiting on a verified purchase for this buyer"
        } else {
            "a verified purchase vested the referral"
        },
    }))
}

/// Reverse what a refunded/voided purchase paid: a DEBIT row (never an edit), the points taken back,
/// and the referral back to `pending` — unless the referrer already spent the points, in which case
/// the debt is recorded in the row instead of the balance going silently negative.
async fn reverse(state: &AppState, account_id: Uuid, purchase_id: &str) -> Result<Value, AppError> {
    let rows = sqlx::query(
        "SELECT id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, points, \
                referee_points \
         FROM referral_credits \
         WHERE account_id = $1 AND purchase_id = $2 AND kind = 'credit' AND status = 'vested'",
    )
    .bind(account_id)
    .bind(purchase_id.trim())
    .fetch_all(&state.db)
    .await?;

    let mut reversed: Vec<Value> = Vec::new();
    for r in rows {
        let credit_id: Uuid = r.get("id");
        let campaign_id: Uuid = r.get("campaign_id");
        let referral_id: Uuid = r.get("referral_id");
        let referrer: Uuid = r.get("referrer_contact_id");
        let referred: Option<Uuid> = r.get("referred_contact_id");
        let points: i32 = r.get("points");
        let referee_points: i32 = r.get("referee_points");

        // The debit row is the reversal. The unique index (reversal_of, side) refuses a second one.
        let debit = sqlx::query(
            "INSERT INTO referral_credits \
             (account_id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, \
              referred_email, trigger, kind, side, status, purchase_id, purchase_source, points, \
              detail, reversal_of) \
             SELECT account_id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, \
                    referred_email, trigger, 'debit', 'referrer', 'posted', purchase_id, \
                    purchase_source, -points, 'the purchase was refunded or voided', id \
             FROM referral_credits WHERE id = $1 \
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(credit_id)
        .fetch_optional(&state.db)
        .await?;
        if debit.is_none() {
            continue; // already reversed
        }

        if points > 0 {
            crate::db::viral::upsert_campaign_points(&state.db, &campaign_id, &referrer, -points)
                .await?;
        }
        if referee_points > 0 {
            if let Some(friend) = referred {
                let _ = sqlx::query(
                    "INSERT INTO referral_credits \
                     (account_id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, \
                      referred_email, trigger, kind, side, status, purchase_id, purchase_source, \
                      points, detail, reversal_of) \
                     SELECT account_id, campaign_id, referral_id, referrer_contact_id, \
                            referred_contact_id, referred_email, trigger, 'debit', 'referee', \
                            'posted', purchase_id, purchase_source, -referee_points, \
                            'the purchase was refunded or voided', id \
                     FROM referral_credits WHERE id = $1 ON CONFLICT DO NOTHING",
                )
                .bind(credit_id)
                .execute(&state.db)
                .await;
                crate::db::viral::upsert_campaign_points(
                    &state.db,
                    &campaign_id,
                    &friend,
                    -referee_points,
                )
                .await?;
            }
        }

        sqlx::query(
            "UPDATE referral_credits SET status = 'reversed', reversed_at = now() WHERE id = $1",
        )
        .bind(credit_id)
        .execute(&state.db)
        .await?;

        let balance = crate::db::viral::get_campaign_points(&state.db, &campaign_id, &referrer)
            .await
            .unwrap_or(0);

        if balance < 0 {
            // The referrer already spent it. Record the debt in words; the balance is what the
            // ledger says, and it is not silently zeroed.
            sqlx::query(
                "UPDATE referral_credits SET detail = detail || ' — the referrer had already spent \
                 the credit, so a debt of ' || $2::text || ' points is recorded' WHERE id = $1",
            )
            .bind(credit_id)
            .bind(-balance)
            .execute(&state.db)
            .await?;
        } else {
            // Back to pending: the friend waits for a (new) verified purchase.
            sqlx::query(
                "INSERT INTO referral_credits \
                 (account_id, campaign_id, referral_id, referrer_contact_id, referred_contact_id, \
                  referred_email, trigger, kind, side, status, points, detail) \
                 SELECT account_id, campaign_id, referral_id, referrer_contact_id, \
                        referred_contact_id, referred_email, trigger, 'credit', 'referrer', \
                        'pending', 0, 'the payment was refunded; waiting for a verified purchase' \
                 FROM referral_credits WHERE id = $1 ON CONFLICT DO NOTHING",
            )
            .bind(credit_id)
            .execute(&state.db)
            .await?;
            sqlx::query(
                "UPDATE campaign_referrals SET converted = false, converted_at = NULL WHERE id = $1",
            )
            .bind(referral_id)
            .execute(&state.db)
            .await?;
        }

        reversed.push(json!({
            "credit_id": credit_id,
            "points_taken_back": points,
            "balance_after": balance,
            "referral_status": if balance < 0 { "reversed" } else { "pending" },
        }));
    }

    Ok(json!({
        "recorded": true,
        "reversed": reversed.len(),
        "credits": reversed,
        "reason": if reversed.is_empty() {
            "no vested credit was paid for this purchase"
        } else {
            "a refund reversed the credit"
        },
    }))
}

// ── Reading a provider's own words ──────────────────────────────────────────────────────────────

/// Words that mean MONEY ARRIVED. A type must carry one of these to vest anything.
const PAID_WORDS: [&str; 8] = [
    "succeeded",
    "success",
    "paid",
    "completed",
    "captured",
    "settled",
    "approved",
    ".sale",
];

/// Words that mean IT WAS GIVEN BACK.
const REFUND_WORDS: [&str; 6] = [
    "refund",
    "void",
    "chargeback",
    "reversal",
    "dispute",
    "reversed",
];

/// Things that are NOT a purchase of anything — a trial start, an opt-in, a booking. Checked FIRST,
/// so `subscription.trial_started` can never be read as a sale even if a word appears later.
const NOT_A_PURCHASE: [&str; 7] = [
    "trial",
    "opt_in",
    "optin",
    "booking",
    "customer.created",
    "payment_method.attached",
    "_created",
];

fn find_string(v: &Value, keys: &[&str], depth: u8) -> Option<String> {
    if depth > 6 {
        return None;
    }
    match v {
        Value::Object(map) => {
            for k in keys {
                if let Some(s) = map.get(*k).and_then(Value::as_str) {
                    if !s.trim().is_empty() {
                        return Some(s.trim().to_string());
                    }
                }
            }
            for child in map.values() {
                if let Some(found) = find_string(child, keys, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(|i| find_string(i, keys, depth + 1)),
        _ => None,
    }
}

fn find_amount(v: &Value, keys: &[&str], depth: u8) -> Option<i64> {
    if depth > 6 {
        return None;
    }
    match v {
        Value::Object(map) => {
            for k in keys {
                if let Some(n) = map.get(*k).and_then(Value::as_i64) {
                    return Some(n);
                }
            }
            for child in map.values() {
                if let Some(found) = find_amount(child, keys, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(|i| find_amount(i, keys, depth + 1)),
        _ => None,
    }
}

/// Read one provider delivery. `None` = this event is not a purchase or a refund, so it must not
/// touch a referral.
pub fn classify(provider: &str, payload: &Value) -> Option<Event> {
    let event_type = payload
        .get("type")
        .or_else(|| payload.get("event"))
        .or_else(|| payload.get("event_type"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();

    let is_refund = REFUND_WORDS.iter().any(|w| event_type.contains(w));
    if !is_refund && NOT_A_PURCHASE.iter().any(|w| event_type.contains(w)) {
        return None;
    }
    let is_purchase = PAID_WORDS.iter().any(|w| event_type.contains(w));
    if !is_refund && !is_purchase {
        return None;
    }

    let purchase_id = find_string(
        payload,
        &[
            "transaction_id",
            "payment_id",
            "payment_intent",
            "charge_id",
            "reference",
        ],
        0,
    )
    .or_else(|| {
        // A provider object's own id lives at data.object.id.
        payload
            .get("data")
            .and_then(|d| d.get("object"))
            .and_then(|o| o.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
    })
    .or_else(|| {
        payload
            .get("id")
            .or_else(|| payload.get("event_id"))
            .and_then(Value::as_str)
            .map(str::to_string)
    })?
    .trim()
    .to_string();

    let buyer_email = find_string(
        payload,
        &[
            "receipt_email",
            "customer_email",
            "billing_email",
            "buyer_email",
            "email",
        ],
        0,
    )
    .unwrap_or_default();

    let amount_cents = find_amount(
        payload,
        &[
            "amount_received",
            "amount_total",
            "amount_cents",
            "amount",
            "total",
        ],
        0,
    );
    let currency = find_string(payload, &["currency"], 0).unwrap_or_default();

    Some(Event {
        kind: if is_refund { "refund" } else { "purchase" },
        purchase_id: format!("{provider}:{purchase_id}"),
        buyer_email,
        amount_cents,
        currency,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trial_or_a_booking_never_vests_anything() {
        assert!(classify(
            "stripe",
            &json!({"type": "customer.subscription.trial_will_end"})
        )
        .is_none());
        assert!(classify("stripe", &json!({"type": "booking.confirmed"})).is_none());
        assert!(classify("epi", &json!({"type": "opt_in.created", "id": "x"})).is_none());
        assert!(classify(
            "stripe",
            &json!({"type": "payment_intent.created", "id": "x"})
        )
        .is_none());
    }

    #[test]
    fn a_paid_delivery_carries_the_buyer_and_the_purchase() {
        let ev = classify(
            "stripe",
            &json!({
                "id": "evt_1",
                "type": "payment_intent.succeeded",
                "data": {"object": {
                    "id": "pi_123",
                    "receipt_email": "Friend@Example.com ",
                    "amount_received": 4900,
                    "currency": "usd"
                }}
            }),
        )
        .expect("a succeeded payment is a purchase");
        assert_eq!(ev.kind, "purchase");
        assert_eq!(ev.purchase_id, "stripe:pi_123");
        assert_eq!(ev.buyer_email, "Friend@Example.com");
        assert_eq!(ev.amount_cents, Some(4900));
        assert_eq!(ev.currency, "usd");
    }

    #[test]
    fn a_refund_is_its_own_fact_not_a_purchase() {
        let ev = classify(
            "nmi",
            &json!({"event": "transaction.refund", "transaction_id": "t_9", "email": "f@x.com"}),
        )
        .expect("a refund is a fact we must record");
        assert_eq!(ev.kind, "refund");
    }

    #[test]
    fn the_friend_key_is_the_address_or_the_contact() {
        let id = Uuid::nil();
        assert_eq!(friend_key(Some(" A@B.com "), id), "a@b.com");
        assert_eq!(friend_key(None, id), format!("contact:{id}"));
    }
}
