//! Marketing Boost reward delivery connector — the reward-bank arm.
//!
//! The connection is per ACCOUNT (not per workspace): `marketing_boost_config` holds the sender
//! (a constant `3822-4706`) and the account's Marketing Boost business number, while the
//! encrypted API key lives in the existing `provider_keys` store (`provider = 'marketing_boost'`,
//! at-rest encrypted, never echoed). The three product endpoints are fixed by the provider:
//!
//!   * Hotel Savings Card  — POST /api/hotel_saving_api/send,   amount 100|200|300|500
//!   * Dining Voucher       — POST /api/restaurants_api/send,   amount 25|50|100|200
//!   * Vacation / Travel    — POST /api/vacation-incentives/send, `destination` id, `name`
//!     (note: `name`, not `full_name`), `email`, optional `countrycode`/`phone`/`message`.
//!     The destination id is the CUSTOMER's choice — one destination per voucher — so a travel
//!     reward carries its own curated subset of the ~148-destination catalogue
//!     (GET /api/all-destination-list/3822), refreshed into `travel_destinations` at runtime.
//!
//! The provider answers only `{status, message}` — no claim link, no delivery receipt — so a
//! successful send is recorded as `sent to Marketing Boost`, never "delivered".

use crate::error::AppError;
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

/// Sender id — the SAME account-level string for every company.
pub const SENDER: &str = "3822-4706";
/// Offer Palace — the business number used unless the account's config row names another.
pub const DEFAULT_BUSINESS_NUMBER: &str = "6111";

const HOTEL_ENDPOINT: &str = "https://members.marketingboost.com/api/hotel_saving_api/send";
const DINING_ENDPOINT: &str = "https://members.marketingboost.com/api/restaurants_api/send";
/// Vacation / Travel Incentive — one destination per voucher (the customer's pick).
pub const VACATION_ENDPOINT: &str =
    "https://members.marketingboost.com/api/vacation-incentives/send";
/// The destination catalogue, keyed by the account's X-Api-Key (401 without it).
pub const DESTINATION_LIST_ENDPOINT: &str =
    "https://members.marketingboost.com/api/all-destination-list/3822";

/// The plain sentence a customer reads when the account has no Marketing Boost key yet. A send
/// is refused with this and the win row is left queued for a retry — nothing is lost and a retry
/// cannot double-send (the outbox claim is atomic).
pub const NO_KEY_SENTENCE: &str =
    "Reward delivery is not connected yet — add your Dining Advantage / RedeemVacations \
     API key in Integration Center before a card can be sent.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardType {
    Hotel,
    Dining,
    Travel,
}

/// Which Marketing Boost product a reward is, from its name. The standard names are fixed
/// ("Hotel Savings Card — $X", "Dining Voucher — $Y"); a travel reward names a destination
/// ("Travel Incentive — Las Vegas, NV"). A name that names none of the three cannot be sent.
pub fn classify(name: &str) -> Option<CardType> {
    let n = name.to_ascii_lowercase();
    if n.contains("travel") || n.contains("vacation") || n.contains("trip") {
        Some(CardType::Travel)
    } else if n.contains("hotel") {
        Some(CardType::Hotel)
    } else if n.contains("dining") || n.contains("restaurant") {
        Some(CardType::Dining)
    } else {
        None
    }
}

/// Map a reward's value in cents to the provider's dollar amount. The two card ladders are fixed
/// by the provider; a value on neither ladder is refused (None). Travel has no dollar amount —
/// the value is the stay itself, so `value_cents` is always 0 and never sent.
pub fn amount_for(card: CardType, cents: i32) -> Option<u32> {
    match (card, cents) {
        (CardType::Hotel, 10_000) => Some(100),
        (CardType::Hotel, 20_000) => Some(200),
        (CardType::Hotel, 30_000) => Some(300),
        (CardType::Hotel, 50_000) => Some(500),
        (CardType::Dining, 2_500) => Some(25),
        (CardType::Dining, 5_000) => Some(50),
        (CardType::Dining, 10_000) => Some(100),
        (CardType::Dining, 20_000) => Some(200),
        _ => None,
    }
}

/// The provider endpoint a card type posts to.
pub fn endpoint_for(card: CardType) -> &'static str {
    match card {
        CardType::Hotel => HOTEL_ENDPOINT,
        CardType::Dining => DINING_ENDPOINT,
        CardType::Travel => VACATION_ENDPOINT,
    }
}

/// The exact JSON request body the connector POSTs for a hotel/dining card. Pure — unit-tested so
/// the payload shape is proved without a network call. `message` is optional and may be empty.
pub fn build_request(
    sender: &str,
    business: &str,
    full_name: &str,
    email: &str,
    amount: u32,
    message: &str,
) -> Value {
    json!({
        "sender": sender,
        "full_name": full_name,
        "email": email,
        "amount": amount,
        "business": business,
        "message": message,
    })
}

/// The exact JSON request body the connector POSTs for a vacation incentive. Field names differ
/// from the card APIs: `name` (not `full_name`) and `destination` (the chosen id), no `amount`.
/// `message` is optional and may be empty.
pub fn build_travel_request(
    sender: &str,
    business: &str,
    destination: &str,
    name: &str,
    email: &str,
    message: &str,
) -> Value {
    json!({
        "sender": sender,
        "business": business,
        "destination": destination,
        "name": name,
        "email": email,
        "message": message,
    })
}

/// The account's Marketing Boost connection, resolved from the config row + provider_keys.
pub struct Config {
    pub sender: String,
    pub business_number: String,
    /// Decrypted API key. Empty means "no key configured".
    pub api_key: String,
    pub key_set: bool,
}

pub async fn resolve_config(state: &AppState, account_id: Uuid) -> Result<Config, AppError> {
    let row = sqlx::query(
        "SELECT sender, business_number FROM marketing_boost_config WHERE account_id = $1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?;
    let (sender, business_number) = match row {
        Some(r) => (
            r.get::<String, _>("sender"),
            r.get::<String, _>("business_number"),
        ),
        None => (SENDER.to_string(), DEFAULT_BUSINESS_NUMBER.to_string()),
    };

    let stored: Option<String> = sqlx::query_scalar(
        "SELECT api_key FROM provider_keys \
         WHERE account_id = $1 AND provider = 'marketing_boost' AND is_active = true LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await?;

    let api_key = match stored {
        Some(ciphertext) if !ciphertext.trim().is_empty() => {
            // provider_keys.api_key is ciphertext at rest; the value handed to the vendor is the
            // DECRYPTED one. A row that cannot be decrypted reads as "no key", so the caller
            // reports "not connected" instead of a 500.
            crate::security::provider_key_crypto::decrypt_from_storage(&state.db, ciphertext.trim())
                .await
                .unwrap_or_default()
        }
        _ => String::new(),
    };

    Ok(Config {
        sender,
        business_number,
        key_set: !api_key.trim().is_empty(),
        api_key,
    })
}

/// Deliver one reward win through the consumer brands (Dining Advantage dining vouchers /
/// RedeemVacations hotel cards and vacation incentives). Returns the `rendered` record written onto
/// the win row: `provider_outcome` is `"sent to Dining Advantage"` or `"sent to RedeemVacations"`
/// — never "delivered". A travel reward REQUIRES the winner's chosen `destination_id` (one
/// destination per voucher).
pub async fn deliver(
    state: &AppState,
    account_id: Uuid,
    reward_name: &str,
    value_cents: i32,
    contact_id: Option<Uuid>,
    recipient_email: Option<&str>,
    campaign_id: Option<Uuid>,
    destination_id: Option<&str>,
) -> Result<Value, AppError> {
    let cfg = resolve_config(state, account_id).await?;
    if !cfg.key_set {
        return Err(AppError::BadRequest(NO_KEY_SENTENCE.to_string()));
    }

    let card = classify(reward_name).ok_or_else(|| {
        AppError::BadRequest(
            "This reward is not a hotel savings card (RedeemVacations), a dining voucher (Dining Advantage), or a travel incentive.".to_string(),
        )
    })?;

    let (first, last, contact_email) = match contact_id {
        Some(cid) => {
            let c = sqlx::query("SELECT first_name, last_name, email FROM contacts WHERE id = $1")
                .bind(cid)
                .fetch_optional(&state.db)
                .await?;
            match c {
                Some(c) => (
                    c.get::<Option<String>, _>("first_name").unwrap_or_default(),
                    c.get::<Option<String>, _>("last_name").unwrap_or_default(),
                    c.get::<Option<String>, _>("email").unwrap_or_default(),
                ),
                None => (String::new(), String::new(), String::new()),
            }
        }
        None => (String::new(), String::new(), String::new()),
    };
    let email = if contact_email.trim().is_empty() {
        recipient_email.unwrap_or_default().trim().to_string()
    } else {
        contact_email.trim().to_string()
    };
    if email.is_empty() {
        return Err(AppError::BadRequest(
            "No email address for this winner — the incentive is shown on the win screen instead."
                .to_string(),
        ));
    }
    let full_name = [first.as_str(), last.as_str()]
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    let message: String = match campaign_id {
        Some(cid) => sqlx::query_scalar("SELECT name FROM campaigns WHERE id = $1")
            .bind(cid)
            .fetch_optional(&state.db)
            .await?
            .unwrap_or_default(),
        None => String::new(),
    };

    // Travel: the destination is the winner's own choice, recorded on the delivery row. One
    // destination per voucher — a second destination is a second reward, never one call with two ids.
    if card == CardType::Travel {
        let destination = destination_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest(
                    "Pick a destination for this travel incentive before it can be sent."
                        .to_string(),
                )
            })?;
        let body = build_travel_request(
            &cfg.sender,
            &cfg.business_number,
            destination,
            &full_name,
            &email,
            &message,
        );
        let response = post(
            state,
            VACATION_ENDPOINT,
            &cfg.api_key,
            &body,
            "RedeemVacations",
        )
        .await?;
        return Ok(json!({
            "delivery_kind": "marketing_boost",
            "reward_name": reward_name,
            "recipient": email,
            "provider": "marketing_boost",
            "card_type": "travel",
            "destination": destination,
            "sender": cfg.sender,
            "business_number": cfg.business_number,
            "endpoint": VACATION_ENDPOINT,
            "provider_outcome": "sent to RedeemVacations",
            "provider_response": response,
        }));
    }

    let amount = amount_for(card, value_cents).ok_or_else(|| {
        AppError::BadRequest(format!(
            "This reward's value ({}) is not one we can issue — pick one of the standard \
             hotel card ($100 / $200 / $300 / $500) or dining voucher ($25 / $50 / $100 / $200) amounts.",
            crate::rewards::money(value_cents)
        ))
    })?;

    let endpoint = endpoint_for(card);
    let body = build_request(
        &cfg.sender,
        &cfg.business_number,
        &full_name,
        &email,
        amount,
        &message,
    );

    let brand = match card {
        CardType::Hotel => "RedeemVacations",
        CardType::Dining => "Dining Advantage",
        CardType::Travel => unreachable!("handled above"),
    };
    let response = post(state, endpoint, &cfg.api_key, &body, brand).await?;

    Ok(json!({
        "delivery_kind": "marketing_boost",
        "reward_name": reward_name,
        "recipient": email,
        "provider": "marketing_boost",
        "card_type": match card { CardType::Hotel => "hotel", CardType::Dining => "dining", CardType::Travel => "travel" },
        "amount": amount,
        "sender": cfg.sender,
        "business_number": cfg.business_number,
        "endpoint": endpoint,
        "provider_outcome": match card {
            CardType::Hotel => "sent to RedeemVacations",
            CardType::Dining => "sent to Dining Advantage",
            CardType::Travel => "sent to RedeemVacations",
        },
        "provider_response": response,
    }))
}

/// Dry-run view of a Marketing Boost send: the endpoint and the exact JSON body the connector WOULD
/// POST, plus whether the account has a key. Never calls the provider (kanban t_dac169c6). A travel
/// preview names the destination id (or a placeholder when none is chosen yet).
pub async fn preview(
    state: &AppState,
    account_id: Uuid,
    reward_name: &str,
    value_cents: i32,
    recipient_email: Option<&str>,
    destination_id: Option<&str>,
) -> Result<Value, AppError> {
    let cfg = resolve_config(state, account_id).await?;
    let card = classify(reward_name).ok_or_else(|| {
        AppError::BadRequest(
            "This reward is not a hotel savings card (RedeemVacations), a dining voucher (Dining Advantage), or a travel incentive."
                .to_string(),
        )
    })?;
    let email = recipient_email.unwrap_or_default().trim().to_string();
    if card == CardType::Travel {
        let destination = destination_id.map(str::trim).filter(|s| !s.is_empty());
        let body = build_travel_request(
            &cfg.sender,
            &cfg.business_number,
            destination.unwrap_or("<destination id>"),
            "",
            &email,
            "",
        );
        return Ok(json!({
            "connected": cfg.key_set,
            "brand": "RedeemVacations",
            "endpoint": VACATION_ENDPOINT,
            "card_type": "travel",
            "destination": destination,
            "request": body,
        }));
    }
    let amount = amount_for(card, value_cents).ok_or_else(|| {
        AppError::BadRequest(format!(
            "This reward's value ({}) is not one we can issue — pick one of the standard hotel card \
             ($100 / $200 / $300 / $500) or dining voucher ($25 / $50 / $100 / $200) amounts.",
            crate::rewards::money(value_cents)
        ))
    })?;
    let body = build_request(&cfg.sender, &cfg.business_number, "", &email, amount, "");
    Ok(json!({
        "connected": cfg.key_set,
        "brand": match card { CardType::Hotel => "RedeemVacations", CardType::Dining => "Dining Advantage", CardType::Travel => "RedeemVacations" },
        "endpoint": endpoint_for(card),
        "request": body,
    }))
}

/// Refresh the `travel_destinations` catalogue from the provider. Reads the account's own
/// Marketing Boost key (decrypted in memory, never echoed) and upserts every destination the
/// provider returns. Returns the number of destinations stored.
pub async fn refresh_destinations(state: &AppState, account_id: Uuid) -> Result<usize, AppError> {
    let cfg = resolve_config(state, account_id).await?;
    if !cfg.key_set {
        return Err(AppError::BadRequest(NO_KEY_SENTENCE.to_string()));
    }
    let resp = state
        .http_client
        .get(DESTINATION_LIST_ENDPOINT)
        .header("X-Api-Key", &cfg.api_key)
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("destination list request failed: {e}")))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(AppError::Internal(format!(
            "destination list returned {status}: {}",
            text.chars().take(300).collect::<String>()
        )));
    }
    // The provider's shape is a JSON object keyed by destination id (a string): each value is
    // { destination_name, country_name, status, package_name, nights, days, nightly_fee, total_fee }.
    let map: serde_json::Map<String, Value> = serde_json::from_str(&text)
        .map_err(|e| AppError::Internal(format!("destination list is not a JSON object: {e}")))?;
    let mut stored = 0usize;
    for (id, value) in &map {
        let Some(obj) = value.as_object() else {
            continue;
        };
        let name = obj
            .get("destination_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let country = obj
            .get("country_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name.is_empty() || country.is_empty() {
            continue;
        }
        let dest_status = obj
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("Active");
        let package = obj.get("package_name").and_then(Value::as_str);
        let nights = obj.get("nights").and_then(Value::as_str);
        let days = obj.get("days").and_then(Value::as_i64).map(|d| d as i32);
        let nightly_fee = obj.get("nightly_fee").and_then(Value::as_f64);
        let total_fee = obj.get("total_fee").and_then(Value::as_f64);
        sqlx::query(
            "INSERT INTO travel_destinations \
                (destination_id, destination_name, country_name, status, package_name, nights, days, nightly_fee, total_fee, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now()) \
             ON CONFLICT (destination_id) DO UPDATE SET \
                destination_name = EXCLUDED.destination_name, country_name = EXCLUDED.country_name, \
                status = EXCLUDED.status, package_name = EXCLUDED.package_name, nights = EXCLUDED.nights, \
                days = EXCLUDED.days, nightly_fee = EXCLUDED.nightly_fee, total_fee = EXCLUDED.total_fee, \
                updated_at = now()",
        )
        .bind(id)
        .bind(name)
        .bind(country)
        .bind(dest_status)
        .bind(package)
        .bind(nights)
        .bind(days)
        .bind(nightly_fee)
        .bind(total_fee)
        .execute(&state.db)
        .await?;
        stored += 1;
    }
    Ok(stored)
}

/// POST the reward to the provider. A 2xx with `status:false` in the body is a refusal (the
/// provider's `message`), and so is any non-2xx. A 2xx with `status:true` is the success shape.
async fn post(
    state: &AppState,
    endpoint: &str,
    api_key: &str,
    body: &Value,
    brand: &str,
) -> Result<Value, AppError> {
    let resp = state
        .http_client
        .post(endpoint)
        .header("X-Api-Key", api_key)
        .json(body)
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("{brand} request failed: {e}")))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(AppError::Internal(format!(
            "{brand} returned {status}: {}",
            text.chars().take(300).collect::<String>()
        )));
    }
    let answer: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    // The provider returns only {status, message}. A business-level refusal (status:false) is a
    // failure whose message is recorded on the win row; status:true is "sent", never "delivered".
    let ok = answer
        .get("status")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !ok {
        let fallback = format!("{brand} refused the send");
        let msg = answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or(fallback.as_str());
        return Err(AppError::BadRequest(msg.to_string()));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_hotel_and_dining_by_name() {
        assert_eq!(classify("Hotel Savings Card — $100"), Some(CardType::Hotel));
        assert_eq!(classify("Dining Voucher — $25"), Some(CardType::Dining));
        assert_eq!(
            classify("Travel Incentive — Las Vegas, NV"),
            Some(CardType::Travel)
        );
        assert_eq!(
            classify("Vacation Incentive — Cancún, Mexico"),
            Some(CardType::Travel)
        );
        assert_eq!(classify("Loyalty Bonus"), None);
    }

    #[test]
    fn travel_payload_uses_name_and_destination() {
        // One travel incentive on Offer Palace (business 6111, the default); the sender is the
        // constant 3822-4706, and the field is `name` (not `full_name`) with a `destination` id.
        let body = build_travel_request(
            SENDER,
            "6111",
            "41",
            "Jane Doe",
            "jane@example.com",
            "Summer Trip",
        );
        assert_eq!(
            body,
            serde_json::json!({
                "sender": "3822-4706",
                "business": "6111",
                "destination": "41",
                "name": "Jane Doe",
                "email": "jane@example.com",
                "message": "Summer Trip"
            })
        );
        // A missing message is still a valid body (optional field).
        let body = build_travel_request(SENDER, "6108", "10", "John Smith", "john@example.com", "");
        assert_eq!(
            body,
            serde_json::json!({
                "sender": "3822-4706",
                "business": "6108",
                "destination": "10",
                "name": "John Smith",
                "email": "john@example.com",
                "message": ""
            })
        );
    }

    #[test]
    fn maps_the_two_amount_ladders() {
        assert_eq!(amount_for(CardType::Hotel, 10_000), Some(100));
        assert_eq!(amount_for(CardType::Hotel, 20_000), Some(200));
        assert_eq!(amount_for(CardType::Hotel, 30_000), Some(300));
        assert_eq!(amount_for(CardType::Hotel, 50_000), Some(500));
        assert_eq!(amount_for(CardType::Dining, 2_500), Some(25));
        assert_eq!(amount_for(CardType::Dining, 5_000), Some(50));
        assert_eq!(amount_for(CardType::Dining, 10_000), Some(100));
        assert_eq!(amount_for(CardType::Dining, 20_000), Some(200));
        // A value on the wrong ladder is refused.
        assert_eq!(amount_for(CardType::Hotel, 2_500), None);
        assert_eq!(amount_for(CardType::Dining, 50_000), None);
        assert_eq!(amount_for(CardType::Hotel, 7_777), None);
    }

    #[test]
    fn hotel_payload_swiftimpact_business_6108() {
        // One hotel reward on SwiftImpact (business 6108); the sender is the constant 3822-4706.
        let body = build_request(
            SENDER,
            "6108",
            "Jane Doe",
            "jane@example.com",
            100,
            "Summer Launch",
        );
        assert_eq!(
            body,
            serde_json::json!({
                "sender": "3822-4706",
                "full_name": "Jane Doe",
                "email": "jane@example.com",
                "amount": 100,
                "business": "6108",
                "message": "Summer Launch"
            })
        );
    }

    #[test]
    fn hotel_payload_bv_premiere_business_6112() {
        // One hotel reward on BV Premiere (business 6112); the message is optional and may be empty.
        let body = build_request(SENDER, "6112", "John Smith", "john@example.com", 500, "");
        assert_eq!(
            body,
            serde_json::json!({
                "sender": "3822-4706",
                "full_name": "John Smith",
                "email": "john@example.com",
                "amount": 500,
                "business": "6112",
                "message": ""
            })
        );
    }
}
