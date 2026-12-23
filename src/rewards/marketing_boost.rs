//! Marketing Boost reward delivery connector — the reward-bank arm.
//!
//! The connection is per ACCOUNT (not per workspace): `marketing_boost_config` holds the sender
//! (a constant `3822-4706`) and the account's Marketing Boost business number, while the
//! encrypted API key lives in the existing `provider_keys` store (`provider = 'marketing_boost'`,
//! at-rest encrypted, never echoed). The two product endpoints and their amount ladders are
//! fixed by the provider:
//!
//!   * Hotel Savings Card — POST /api/hotel_saving_api/send, amount 100|200|300|500
//!   * Dining Voucher      — POST /api/restaurants_api/send,    amount 25|50|100|200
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
}

/// Which Marketing Boost product a reward is, from its name. The standard names are fixed
/// ("Hotel Savings Card — $X", "Dining Voucher — $Y"); a name that names neither cannot be sent.
pub fn classify(name: &str) -> Option<CardType> {
    let n = name.to_ascii_lowercase();
    if n.contains("hotel") {
        Some(CardType::Hotel)
    } else if n.contains("dining") || n.contains("restaurant") {
        Some(CardType::Dining)
    } else {
        None
    }
}

/// Map a reward's value in cents to the provider's dollar amount. The two ladders are fixed by
/// the provider; a value on neither ladder is refused (None).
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
    }
}

/// The exact JSON request body the connector POSTs. Pure — unit-tested so the payload shape is
/// proved without a network call. `message` is optional and may be empty.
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
/// RedeemVacations hotel cards). Returns the `rendered` record written onto the win row:
/// `provider_outcome` is `"sent to Dining Advantage"` or `"sent to RedeemVacations"` — never "delivered".
pub async fn deliver(
    state: &AppState,
    account_id: Uuid,
    reward_name: &str,
    value_cents: i32,
    contact_id: Option<Uuid>,
    recipient_email: Option<&str>,
    campaign_id: Option<Uuid>,
) -> Result<Value, AppError> {
    let cfg = resolve_config(state, account_id).await?;
    if !cfg.key_set {
        return Err(AppError::BadRequest(NO_KEY_SENTENCE.to_string()));
    }

    let card = classify(reward_name).ok_or_else(|| {
        AppError::BadRequest(
            "This reward is not a hotel savings card (RedeemVacations) or a dining voucher (Dining Advantage).".to_string(),
        )
    })?;
    let amount = amount_for(card, value_cents).ok_or_else(|| {
        AppError::BadRequest(format!(
            "This reward's value ({}) is not one we can issue — pick one of the standard \
             hotel card ($100 / $200 / $300 / $500) or dining voucher ($25 / $50 / $100 / $200) amounts.",
            crate::rewards::money(value_cents)
        ))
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
            "No email address for this winner — the card is shown on the win screen instead."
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
    };
    let response = post(state, endpoint, &cfg.api_key, &body, brand).await?;

    Ok(json!({
        "delivery_kind": "marketing_boost",
        "reward_name": reward_name,
        "recipient": email,
        "provider": "marketing_boost",
        "card_type": match card { CardType::Hotel => "hotel", CardType::Dining => "dining" },
        "amount": amount,
        "sender": cfg.sender,
        "business_number": cfg.business_number,
        "endpoint": endpoint,
        "provider_outcome": match card {
            CardType::Hotel => "sent to RedeemVacations",
            CardType::Dining => "sent to Dining Advantage",
        },
        "provider_response": response,
    }))
}

/// Dry-run view of a Marketing Boost send: the endpoint and the exact JSON body the connector WOULD
/// POST, plus whether the account has a key. Never calls the provider (kanban t_dac169c6).
pub async fn preview(
    state: &AppState,
    account_id: Uuid,
    reward_name: &str,
    value_cents: i32,
    recipient_email: Option<&str>,
) -> Result<Value, AppError> {
    let cfg = resolve_config(state, account_id).await?;
    let card = classify(reward_name).ok_or_else(|| {
        AppError::BadRequest(
            "This reward is not a hotel savings card (RedeemVacations) or a dining voucher (Dining Advantage)."
                .to_string(),
        )
    })?;
    let amount = amount_for(card, value_cents).ok_or_else(|| {
        AppError::BadRequest(format!(
            "This reward's value ({}) is not one we can issue — pick one of the standard hotel card \
             ($100 / $200 / $300 / $500) or dining voucher ($25 / $50 / $100 / $200) amounts.",
            crate::rewards::money(value_cents)
        ))
    })?;
    let email = recipient_email.unwrap_or_default().trim().to_string();
    let body = build_request(&cfg.sender, &cfg.business_number, "", &email, amount, "");
    Ok(json!({
        "connected": cfg.key_set,
        "brand": match card { CardType::Hotel => "RedeemVacations", CardType::Dining => "Dining Advantage" },
        "endpoint": endpoint_for(card),
        "request": body,
    }))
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
        assert_eq!(classify("Travel Incentive"), None);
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
