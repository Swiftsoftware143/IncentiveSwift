//! SMS/WhatsApp → Chat Funnel Bridge
//!
//! Routes inbound Telnyx messages into running chat funnel campaigns.
//!
//! Flow:
//!   1. User texts a keyword (e.g. "PLAY", "WIN", "QUIZ") to your Telnyx number
//!   2. This handler stores the message, then checks if any active `chat` campaign
//!      has a matching `chat_keyword` in its config
//!   3. If match: starts a chat session (tracks step, collected_data)
//!   4. Bot replies via Telnyx API with the next chat script step (or AI response)
//!   5. Subsequent messages from the same number route to the existing session
//!   6. When all steps complete or user submits their info, creates an entry
//!      and fires output actions (CoreSwift sync, email, webhook, n8n, etc.)

use crate::security::telnyx_signature;
use crate::state::AppState;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{extract::State, Json};
use reqwest::Client;
use serde_json::{json, Value};
use uuid::Uuid;

/// Read the RECEIVING number out of a raw Telnyx delivery — best effort, ONLY to order the
/// candidate signing keys (the owning workspace's own key first) and to name the specific
/// configuration gap when an own_key workspace has no key saved. Nothing is written or acted on
/// from this read; the payload is only used after a candidate key authenticates the raw bytes.
fn receiving_number_from_raw_body(raw_body: &[u8]) -> Option<String> {
    let body: Value = serde_json::from_slice(raw_body).ok()?;
    let to = body
        .pointer("/data/payload/to/0/phone_number")
        .or_else(|| body.pointer("/data/payload/to"))
        .and_then(|v| v.as_str())?
        .trim();
    let digits: String = to.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        Some(digits)
    }
}

/// POST /api/v1/channels/inbound — Telnyx inbound webhook with chat funnel routing.
///
/// ANONYMOUS BY NECESSITY (Telnyx holds no session of ours), so the credential is the Ed25519
/// signature Telnyx puts over `telnyx-timestamp|body` (`telnyx-signature-ed25519` +
/// `telnyx-timestamp`), verified BEFORE a single effect is applied (kanban t_6c4eed85). Order:
/// config → presence → authenticity → freshness → replay. The raw bytes are what was signed, so
/// the body comes in as `Bytes`, never `Json<Value>`. Fail closed: no key available = 503 for every
/// caller; a missing/forged/stale/replayed delivery = 401. Neither writes anything.
///
/// CANDIDATE KEYS (kanban t_09bcb6fd): a workspace in `own_key` mode sends from its OWN Telnyx
/// account, whose deliveries Telnyx signs with that account's Ed25519 key — never the
/// deployment's. So the candidates are the deployment key PLUS every `own_key` workspace's saved
/// account public key (`provider_keys.metadata.public_key`), the owning workspace's key first
/// (resolved from the receiving number in the raw body). A delivery signed by any candidate is
/// accepted. An `own_key` workspace with NO public key saved fails closed with a named 503
/// (`telnyx_byok_public_key_missing`) and one log line per workspace, not a generic 401.
pub async fn channel_inbound_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    raw_body: Bytes,
) -> Response {
    let now = telnyx_signature::now_unix();
    let tolerance = state.config.telnyx_signature_tolerance_secs;
    let deployment_key = telnyx_signature::signing_key(&state.db).await;
    let byok_keys = crate::sms_byok::own_key_candidates(&state.db).await;

    // Best effort: whose number is this? Used only to order the candidate keys and to identify a
    // BYOK workspace that has no signing key saved. No effect is applied from this read.
    let receiving = receiving_number_from_raw_body(&raw_body);
    let owner = match receiving.as_deref() {
        Some(n) => crate::sms_wallet::account_for_number(&state.db, n)
            .await
            .ok()
            .flatten(),
        None => None,
    };

    let mut keys: Vec<&str> = Vec::new();
    if let Some(account_id) = owner {
        if let Some(c) = byok_keys.iter().find(|c| c.account_id == account_id) {
            keys.push(c.public_key.as_str());
        }
    }
    if let Some(k) = deployment_key.as_deref() {
        keys.push(k);
    }
    for c in &byok_keys {
        if Some(c.account_id) != owner {
            keys.push(c.public_key.as_str());
        }
    }

    let delivery = match telnyx_signature::verify_with_keys(
        &keys, &headers, &raw_body, now, tolerance,
    ) {
        Ok(delivery) => delivery,
        Err(rejection) => {
            // An own_key workspace with no saved Telnyx public key cannot have its deliveries
            // verified: fail closed with the cause named (one log line per workspace, not per
            // Telnyx retry) instead of the generic authentication refusal.
            let unverified = matches!(
                rejection.reason,
                "telnyx_signature_verification_failed"
                    | "telnyx_verification_not_configured"
                    | "telnyx_public_key_invalid"
            );
            if unverified {
                if let Some(account_id) = owner {
                    if crate::sms_byok::own_key_missing_public_key(&state.db, account_id)
                        .await
                        .unwrap_or(false)
                    {
                        crate::sms_byok::log_missing_public_key_once(account_id);
                        return crate::sms_byok::missing_key_rejection().into_response();
                    }
                }
            }
            if rejection.is_configuration() {
                tracing::error!(reason = rejection.reason, detail = %rejection.detail,
                        "Telnyx inbound webhook refused: this deployment is not configured to verify deliveries");
            } else {
                tracing::warn!(reason = rejection.reason, detail = %rejection.detail,
                        "Telnyx inbound webhook refused: delivery did not authenticate");
            }
            return rejection.into_response();
        }
    };

    if telnyx_signature::replay_guard().is_replayed(&delivery.signature, now, tolerance) {
        let rejection = telnyx_signature::replayed_rejection();
        tracing::warn!(
            reason = rejection.reason,
            "Telnyx inbound webhook refused: replay"
        );
        return rejection.into_response();
    }

    let body: Value = match serde_json::from_slice(&raw_body) {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "success": false,
                    "error": "invalid_json",
                    "message": format!("Body is not valid JSON: {e}")
                })),
            )
                .into_response();
        }
    };

    let response = handle_verified_inbound(state, body).await;
    // The effect has landed; remember this signature so the same signed request cannot be applied a
    // second time inside the freshness window.
    telnyx_signature::replay_guard().ack(&delivery.signature, now, tolerance);
    response.into_response()
}

/// The chat-funnel arm — run ONLY on a delivery that passed the signature verification in
/// [`channel_inbound_webhook`].
async fn handle_verified_inbound(
    state: AppState,
    body: serde_json::Value,
) -> Json<serde_json::Value> {
    let pool = &state.db;

    // Parse Telnyx webhook payload
    let event_type = body
        .pointer("/data/event_type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");

    let message_id = body
        .pointer("/data/payload/id")
        .or_else(|| body.pointer("/data/id"))
        .and_then(|v| v.as_str());

    let from = body
        .pointer("/data/payload/from/phone_number")
        .or_else(|| body.pointer("/data/payload/from"))
        .and_then(|v| v.as_str());

    let to = body
        .pointer("/data/payload/to/0/phone_number")
        .or_else(|| body.pointer("/data/payload/to"))
        .and_then(|v| v.as_str());

    let text = body
        .pointer("/data/payload/text")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let direction = if event_type.contains("whatsapp") {
        "inbound_whatsapp"
    } else {
        "inbound"
    };

    if from.is_none() || to.is_none() {
        return Json(json!({"success": false, "error": "Missing from/to number"}));
    }

    let from_num = from.unwrap();
    let to_num = to.unwrap();
    let from_clean = from_num.trim_start_matches('+').to_string();
    let to_clean = to_num.trim_start_matches('+').to_string();
    let text_upper = text.to_uppercase().trim().to_string();

    // Number pass-over (kanban t_3695b751): which workspace owns the RECEIVING number? Looked up by
    // the number, never the key — several workspaces share the installation's Telnyx key, so a key
    // cannot say whose number a message came in on. This account receives the reply.
    let owner_account = match crate::sms_wallet::account_for_number(pool, &to_clean).await {
        Ok(Some(a)) => Some(a),
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(error = %e, "sms_number lookup failed for inbound message");
            None
        }
    };

    // 1. Store inbound message
    if let Some(mid) = message_id {
        sqlx::query(
            "INSERT INTO inbound_messages (message_id, from_number, to_number, body, direction, account_id)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (message_id) DO NOTHING",
        )
        .bind(mid)
        .bind(&from_clean)
        .bind(&to_clean)
        .bind(text)
        .bind(direction)
        .bind(owner_account)
        .execute(pool)
        .await
        .ok();
    }

    // 1b. Carrier-mandated keyword handling (kanban t_2953aded). STOP / STOPALL / UNSUBSCRIBE /
    // CANCEL / END / QUIT suppress the number for good; START / UNSTOP lifts it; HELP / INFO is
    // answered with the program wording. This runs BEFORE the chat-session and campaign-keyword
    // arms on purpose: an opt-out must never start a funnel, write an entry or fire an output
    // action, and a STOP from a number mid-conversation must end the texts rather than be
    // treated as an answer.
    if let Some(keyword) = crate::sms_opt_out::classify(text) {
        let outcome = crate::sms_opt_out::handle_keyword(pool, from_num, text, keyword).await;
        // The confirmation is the ONE message a suppressed number still receives, so this send
        // bypasses the do-not-text gate it just set (TCPA: one final confirmation message).
        // Route by the RECEIVING number: the reply goes from the workspace that owns it, never
        // charged (a carrier keyword is never billed).
        let reply =
            send_telnyx_sms_inner(&state, owner_account, from_num, &outcome.reply, true).await;
        let reply_error = reply.as_ref().err().cloned();
        let reply_sent = reply.is_ok();
        if let Some(e) = &reply_error {
            tracing::warn!(phone = %from_clean, error = %e,
                "SMS opt-out: the {} reply could not be sent", keyword.as_str());
        }
        return Json(json!({
            "success": true,
            "compliance": keyword.as_str(),
            "suppressed": outcome.suppressed,
            "reply_sent": reply_sent,
            "reply": outcome.reply,
            "reply_error": reply_error,
        }));
    }

    // 2. Check if there's an active chat session for this phone number
    let existing_session =
        sqlx::query_as::<_, (Uuid, String, String, i32, Option<Value>, Option<Uuid>)>(
            r#"SELECT id, phone, campaign_slug, step, collected_data, campaign_id
           FROM chat_sessions
           WHERE phone = $1 AND status = 'active'
           ORDER BY updated_at DESC
           LIMIT 1"#,
        )
        .bind(&from_clean)
        .fetch_optional(pool)
        .await;

    match existing_session {
        Ok(Some((session_id, _, campaign_slug, step, collected_data, campaign_id_opt))) => {
            // We have an active session — route this message to the chat
            let cid = campaign_id_opt.unwrap_or(Uuid::nil());
            crate::db::spawn_service({
                let state = state.clone();
                let sid = session_id;
                let slug = campaign_slug.clone();
                let cd = collected_data.clone();
                let msg = text.to_string();
                let phone = from_clean.clone();
                async move {
                    route_to_chat_session(&state, &sid, &cid, &slug, step, &cd, &msg, &phone).await;
                }
            });

            Json(json!({
                "success": true,
                "session": "active",
                "event_type": event_type,
            }))
        }
        _ => {
            // No active session — check if this is a keyword match
            if text_upper.is_empty() {
                return Json(json!({
                    "success": true,
                    "event_type": event_type,
                    "session": "none",
                    "note": "No keyword detected"
                }));
            }

            // Find a campaign where config->>'chat_keyword' matches (case-insensitive)
            let campaign = sqlx::query_as::<_, (Uuid, Uuid, String, String, Option<Value>)>(
                r#"SELECT id, account_id, slug, name, config
                   FROM campaigns
                   WHERE type = 'chat'
                     AND status = 'active'
                     AND config->>'chat_keyword' ILIKE $1
                   LIMIT 1"#,
            )
            .bind(&text_upper)
            .fetch_optional(pool)
            .await;

            match campaign {
                Ok(Some((campaign_id, account_id, slug, name, config))) => {
                    let cfg = config.clone().unwrap_or_default();

                    // Create a new chat session
                    let session_id = Uuid::new_v4();
                    let step = 0;

                    sqlx::query(
                        "INSERT INTO chat_sessions (id, phone, campaign_slug, campaign_id, account_id, step, collected_data, status)
                         VALUES ($1, $2, $3, $4, $5, $6, '{}'::jsonb, 'active')"
                    )
                    .bind(session_id)
                    .bind(&from_clean)
                    .bind(&slug)
                    .bind(campaign_id)
                    .bind(account_id)
                    .bind(step)
                    .execute(pool)
                    .await
                    .ok();

                    // Update the inbound message with campaign info
                    if let Some(mid) = message_id {
                        sqlx::query(
                            "UPDATE inbound_messages SET campaign_slug = $1, account_id = $2, processed = true WHERE message_id = $3"
                        )
                        .bind(&slug)
                        .bind(account_id)
                        .bind(mid)
                        .execute(pool)
                        .await
                        .ok();
                    }

                    // Send first bot reply
                    let slug_spawn = slug.clone();
                    let slug_json = slug.clone();
                    crate::db::spawn_service({
                        let state = state.clone();
                        let phone = from_clean.clone();
                        let cfg = cfg.clone();
                        let cid = campaign_id;
                        let sname = name.clone();
                        async move {
                            send_bot_reply(
                                &state,
                                &phone,
                                &cid,
                                &slug_spawn,
                                step,
                                &cfg,
                                &[],
                                &sname,
                            )
                            .await;
                        }
                    });

                    Json(json!({
                        "success": true,
                        "session": "new",
                        "campaign_slug": slug_json,
                        "campaign_name": name,
                        "event_type": event_type,
                    }))
                }
                _ => {
                    // No matching campaign — just acknowledge
                    Json(json!({
                        "success": true,
                        "event_type": event_type,
                        "session": "none",
                        "note": "No matching campaign found for keyword"
                    }))
                }
            }
        }
    }
}

/// Route an inbound message to an existing chat session
async fn route_to_chat_session(
    state: &AppState,
    session_id: &Uuid,
    campaign_id: &Uuid,
    campaign_slug: &str,
    step: i32,
    collected_data: &Option<Value>,
    message: &str,
    phone: &str,
) {
    let pool = &state.db;

    // Get campaign details
    let campaign = sqlx::query_as::<_, (String, Option<Value>)>(
        "SELECT name, config FROM campaigns WHERE id = $1",
    )
    .bind(campaign_id)
    .fetch_optional(pool)
    .await;

    let Ok(Some((campaign_name, config))) = campaign else {
        // Campaign deleted — end session
        let _ = sqlx::query("UPDATE chat_sessions SET status = 'ended' WHERE id = $1")
            .bind(session_id)
            .execute(pool)
            .await;
        return;
    };

    let cfg = config.unwrap_or_default();
    let chat_ai = cfg
        .get("chat_ai")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let chat_script = cfg
        .get("chat_script")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let collect_name = cfg
        .get("chat_collect_name")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let collect_email = cfg
        .get("chat_collect_email")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let collect_phone = cfg
        .get("chat_collect_phone")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // Extract existing collected data
    let mut collected = collected_data.clone().unwrap_or_else(|| json!({}));

    // Try to extract info from the user's message
    if collect_name
        && !collected
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
    {
        collected["name"] = json!(message);
    } else if collect_email
        && !collected
            .get("email")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
    {
        if message.contains('@') && message.contains('.') {
            collected["email"] = json!(message);
        }
    } else if collect_phone
        && !collected
            .get("phone")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
        && collect_email
    {
        // After email, phone is the next piece
        collected["phone"] = json!(message);
    }

    let new_step = step + 1;
    let mut convo_complete = false;

    // Check if we've collected enough to complete the funnel
    let has_essential = if collect_name && collect_email {
        collected
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
            && collected
                .get("email")
                .and_then(|v| v.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false)
    } else if collect_name {
        collected
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
    } else if collect_email {
        collected
            .get("email")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
    } else {
        true
    };

    // Complete once we have essential data — send thank you + create entry
    if has_essential {
        convo_complete = true;
    }

    // Update session
    let status = if convo_complete {
        "completed"
    } else {
        "active"
    };
    let _ = sqlx::query(
        "UPDATE chat_sessions SET step = $1, collected_data = $2::jsonb, status = $3 WHERE id = $4",
    )
    .bind(new_step)
    .bind(json!(&collected).to_string())
    .bind(status)
    .bind(session_id)
    .execute(pool)
    .await;

    if convo_complete {
        // Funnel complete — create entry and fire output actions
        complete_chat_funnel(
            state,
            campaign_id,
            &campaign_name,
            &cfg,
            &collected,
            phone,
            campaign_slug,
        )
        .await;
    } else {
        // Send the next bot message
        send_bot_reply(
            state,
            phone,
            campaign_id,
            campaign_slug,
            new_step,
            &cfg,
            &[],
            &campaign_name,
        )
        .await;
    }
}

/// Send the next bot message in the chat funnel via Telnyx SMS
async fn send_bot_reply(
    state: &AppState,
    phone: &str,
    campaign_id: &Uuid,
    campaign_slug: &str,
    step: i32,
    config: &Value,
    _tags: &[String],
    campaign_name: &str,
) {
    let chat_ai = config
        .get("chat_ai")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let chat_script = config
        .get("chat_script")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let chat_provider = config
        .get("chat_provider")
        .and_then(|v| v.as_str())
        .unwrap_or("openai");
    let chat_prompt = config
        .get("chat_prompt")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let message = if chat_ai {
        // Generate AI response (simplified — uses provider key)
        generate_ai_reply(state, campaign_id, chat_provider, chat_prompt, "")
            .await
            .unwrap_or_else(|| "Thanks for chatting! Can you tell me your name?".to_string())
    } else {
        // Use scripted messages
        let idx = step as usize;
        if idx < chat_script.len() {
            chat_script[idx].as_str().unwrap_or("Thanks!").to_string()
        } else {
            // Script exhausted — last message
            "Thanks for participating! You'll receive a confirmation shortly.".to_string()
        }
    };

    // Whose text is this? The campaign's workspace pays for the reply — its own Telnyx key when it
    // chose that, otherwise one IncentiveSwift credit (kanban t_3695b751).
    let account_id: Option<Uuid> =
        sqlx::query_scalar::<_, Uuid>("SELECT account_id FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();

    // Send via the one send path.
    let _ = send_telnyx_sms(state, account_id, phone, &message).await;
}

/// Generate an AI reply using configured provider
async fn generate_ai_reply(
    state: &AppState,
    account_id: &Uuid,
    provider: &str,
    system_prompt: &str,
    user_message: &str,
) -> Option<String> {
    // Get provider API key
    let key = sqlx::query_as::<_, (String,)>(
        // Fixed: query_as for single column
        r#"SELECT api_key FROM provider_keys
           WHERE provider = $1 AND account_id = $2 AND is_active = true
           LIMIT 1"#,
    )
    .bind(provider)
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .and_then(|r| r)
    .map(|(k,)| k)?;

    // Stored as ciphertext at rest: unwind before the key is used as a credential.
    let key = crate::security::provider_key_crypto::decrypt_from_storage(&state.db, key.trim())
        .await
        .ok()?;

    if key.is_empty() {
        return None;
    }

    let url = match provider {
        "anthropic" => "https://api.anthropic.com/v1/messages",
        "deepseek" => "https://api.deepseek.com/v1/chat/completions",
        _ => "https://api.openai.com/v1/chat/completions",
    };

    let messages = json!([
        {"role": "system", "content": system_prompt},
        {"role": "user", "content": user_message}
    ]);

    let body = json!({
        "model": if provider == "anthropic" { "claude-3-haiku-20240307" } else if provider == "deepseek" { "deepseek-chat" } else { "gpt-4o-mini" },
        "messages": messages,
        "max_tokens": 200,
    });

    let client = Client::new();
    let resp = client
        .post(url)
        .header(
            "Authorization",
            if provider == "anthropic" {
                format!("Bearer {}", key)
            } else {
                format!("Bearer {}", key)
            },
        )
        .header("Content-Type", "application/json")
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?;

    let result: Value = resp.json().await.ok()?;

    if provider == "anthropic" {
        result
            .pointer("/content/0/text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    } else {
        result
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }
}

/// Send an SMS through the ONE send path (`crate::sms_wallet::send_text`): the workspace's own
/// Telnyx key when it has chosen one, otherwise IncentiveSwift credits charged one per text.
/// `account_id = None` is the carrier-required STOP/HELP/START confirmation: the installation's
/// credential, never charged. Gates (fiction numbers, the do-not-text list, the wallet) all live
/// in `sms_wallet::send_text` so the chat funnel and the campaign action cannot drift apart.
async fn send_telnyx_sms(
    state: &AppState,
    account_id: Option<Uuid>,
    to: &str,
    message: &str,
) -> Result<(), String> {
    crate::sms_wallet::send_text(state, account_id, to, message, false, "service")
        .await
        .map(|_| ())
}

/// `compliance_reply` is true ONLY for the STOP/HELP/START confirmation, which is allowed (and
/// required) to reach a number that is on the do-not-text list (kanban t_3695b751).
async fn send_telnyx_sms_inner(
    state: &AppState,
    account_id: Option<Uuid>,
    to: &str,
    message: &str,
    compliance_reply: bool,
) -> Result<(), String> {
    let purpose = if compliance_reply {
        "transactional"
    } else {
        "service"
    };
    crate::sms_wallet::send_text(state, account_id, to, message, compliance_reply, purpose)
        .await
        .map(|_| ())
}

/// Complete the chat funnel — create entry + fire output actions
async fn complete_chat_funnel(
    state: &AppState,
    campaign_id: &Uuid,
    campaign_name: &str,
    config: &Value,
    collected_data: &Value,
    phone: &str,
    campaign_slug: &str,
) {
    let pool = &state.db;

    // Whose lead is this? The campaign the inbound SMS belongs to (contact_tenants, kanban
    // t_369cb159). The contact is linked to that account below so its owner sees the lead.
    let campaign_account: Option<Uuid> =
        sqlx::query_scalar("SELECT account_id FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();

    let name = collected_data
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("SMS Lead");
    let email = collected_data
        .get("email")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let phone_val = collected_data
        .get("phone")
        .and_then(|v| v.as_str())
        .unwrap_or(phone);

    // Find or create contact
    let contact_id = if !email.is_empty() {
        let existing =
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM contacts WHERE email = $1 LIMIT 1")
                .bind(email)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten();

        match existing {
            Some(eid) => {
                // Update existing contact
                let _ = sqlx::query(
                    "UPDATE contacts SET first_name = COALESCE(NULLIF($1, ''), first_name), phone = COALESCE(NULLIF($2, ''), phone), last_seen_at = NOW(), total_entries = total_entries + 1 WHERE id = $3"
                )
                .bind(name)
                .bind(phone_val)
                .bind(eid)
                .execute(pool)
                .await;
                eid
            }
            None => {
                // Insert new contact
                let new_id = Uuid::new_v4();
                let _ = sqlx::query(
                    "INSERT INTO contacts (id, first_name, email, phone, first_seen_at, last_seen_at, total_entries) VALUES ($1, $2, $3, $4, NOW(), NOW(), 1) ON CONFLICT (id) DO NOTHING"
                )
                .bind(new_id)
                .bind(name)
                .bind(email)
                .bind(phone_val)
                .execute(pool)
                .await;
                new_id
            }
        }
    } else {
        let new_id = Uuid::new_v4();
        let _ = sqlx::query(
            "INSERT INTO contacts (id, first_name, email, phone, first_seen_at, last_seen_at, total_entries) VALUES ($1, $2, $3, $4, NOW(), NOW(), 1) ON CONFLICT (id) DO NOTHING"
        )
        .bind(new_id)
        .bind(name)
        .bind(email)
        .bind(phone_val)
        .execute(pool)
        .await;
        new_id
    };

    // Link the lead to the campaign's account, so the owner's Contacts screen shows it. Best
    // effort: the inbound SMS has already been answered, and a link failure must not turn a
    // captured lead into an error — but it is logged, never silent.
    if let Some(account) = campaign_account {
        if let Err(e) =
            crate::db::contacts::link_contact(pool, &contact_id, &account, "sms_chat").await
        {
            tracing::warn!(
                contact_id = %contact_id,
                campaign_id = %campaign_id,
                "chat funnel lead could not be linked to the campaign account: {e}"
            );
        }
    }

    // Create entry
    // Lead allowance: the campaign owner has to be under its plan's cap (kanban t_8dfcd0a2). This
    // funnel completes from an inbound SMS, so there is no HTTP caller to hand a verdict to: a
    // refused completion is logged at warn! and no entry (that is, no lead) is written.
    if let Err(e) = crate::features::enforce_lead_limit_for_campaign(pool, *campaign_id).await {
        tracing::warn!(
            campaign_id = %campaign_id,
            phone = %phone_val,
            "chat funnel completed but the lead allowance refused the entry: {e}"
        );
        return;
    }
    let entry_id = Uuid::new_v4();
    // This entry was created by an INBOUND TEXT, so the SMS consent wording that governs the
    // funnel is recorded WITH the entry (kanban t_2953aded): the campaign's own line when it
    // texts, else the app-wide line.
    let sms_consent_text = match crate::sms_opt_out::campaign_consent_text(pool, campaign_id).await
    {
        Some(line) => line,
        None => crate::sms_opt_out::wording(pool).await.consent_line,
    };
    let _ = sqlx::query(
        "INSERT INTO entries (id, contact_id, campaign_id, outcome, answers, tags_applied, created_at, sms_consent_text, sms_consent_at) VALUES ($1, $2, $3, 'completed', $4::jsonb, '{chat_funnel}', NOW(), $5, NOW()) ON CONFLICT (id) DO NOTHING"
    )
    .bind(entry_id)
    .bind(contact_id)
    .bind(campaign_id)
    .bind(json!(collected_data).to_string())
    .bind(&sms_consent_text)
    .execute(pool)
    .await;

    // Update session
    let _ = sqlx::query(
        "UPDATE chat_sessions SET status = 'completed', entry_id = $1 WHERE campaign_id = $2 AND phone = $3 AND status = 'completed'"
    )
    .bind(entry_id)
    .bind(campaign_id)
    .bind(phone.trim_start_matches('+'))
    .execute(pool)
    .await;

    // Find the account_id for output actions
    let account_info =
        sqlx::query_as::<_, (Uuid,)>("SELECT account_id FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(pool)
            .await;

    let account_id = match account_info {
        Ok(Some((aid,))) => aid,
        _ => Uuid::nil(),
    };

    // CoreSwift lead sync (kanban t_4b20c221): the SMS chat funnel is a customer-capture door.
    // The interest tag is the campaign name verbatim (the thing the customer responded to) plus
    // the entry's own `chat_funnel` tag; the collected answers ride in `fields`.
    if account_id != Uuid::nil() {
        crate::delivery::coreswift_external::spawn_contact_sync(
            state.clone(),
            account_id,
            contact_id,
            vec![campaign_name.to_string(), "chat_funnel".to_string()],
            None,
            collected_data.clone(),
            "sms",
        );
    }

    // Fire output actions
    let fn1_owned = name.to_string();
    let campaign_slug_owned = campaign_slug.to_string();
    let cname_owned = campaign_name.to_string();
    let cfg_owned = config.clone();
    let cd_owned = collected_data.clone();
    let email_owned = email.to_string();
    let phone_owned = phone_val.to_string();
    let campaign_id_owned = *campaign_id;

    crate::db::spawn_service({
        let state = state.clone();
        async move {
            crate::delivery::output_actions::execute_output_actions(
                &state,
                &campaign_id_owned,
                &cname_owned,
                &campaign_slug_owned,
                "chat",
                &cfg_owned,
                &contact_id,
                &fn1_owned,
                "",
                &email_owned,
                &phone_owned,
                "",
                "",
                &account_id,
                "completed",
                &[],
                None,
                Some(&cd_owned),
                None,
                None,
                None,
                None,
                None,
            )
            .await;
        }
    });
}
