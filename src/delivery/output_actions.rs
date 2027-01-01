// Output Action Engine — Executes configured actions on campaign entry
//
// Each campaign has an "output_actions" JSONB array in its config field.
// Each action has:
//   - action_type: "webhook" | "coreswift_contact" | "coreswift_list" | "coreswift_tag" | "email" | "sms"
//   - config: JSON object with type-specific fields
//   - enabled: bool
//   - name: string (for display)
//
// On every entry, the Output Engine iterates the list and dispatches each
// enabled action.

use crate::state::AppState;
use reqwest::Client;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::security::webhook_security::outbound_webhook_allowed;

/// Fire all output actions configured on a campaign for this entry.
/// Runs in background — does not block the entry response.
#[allow(clippy::too_many_arguments)]
pub async fn execute_output_actions(
    state: &AppState,
    campaign_id: &Uuid,
    campaign_name: &str,
    campaign_slug: &str,
    campaign_type: &str,
    campaign_config: &Value,
    contact_id: &Uuid,
    contact_first_name: &str,
    contact_last_name: &str,
    contact_email: &str,
    contact_phone: &str,
    contact_website: &str,
    contact_business_name: &str,
    account_id: &Uuid,
    outcome: &str,
    tags: &[String],
    score: Option<f64>,
    answers: Option<&Value>,
    utm_source: Option<&str>,
    utm_medium: Option<&str>,
    utm_campaign: Option<&str>,
    referrer_url: Option<&str>,
    page_url: Option<&str>,
) {
    // Read output_actions from campaign config
    let actions = campaign_config
        .get("output_actions")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    if actions.is_empty() {
        // Fall back to legacy config: check for entry_webhook_url
        let webhook_url = campaign_config
            .get("entry_webhook_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if !webhook_url.is_empty()
            && outbound_webhook_allowed(&state.db, account_id, webhook_url).await
        {
            let payload = build_entry_payload(
                campaign_name,
                campaign_slug,
                campaign_type,
                contact_first_name,
                contact_last_name,
                contact_email,
                contact_phone,
                contact_website,
                contact_business_name,
                outcome,
                tags,
                score,
                answers,
                utm_source,
                utm_medium,
                utm_campaign,
                referrer_url,
                page_url,
            );
            let _ = fire_webhook(&state.http_client, webhook_url, &payload).await;
        }

        // CoreSwift delivery is NOT fired here: every capture path already pushes the
        // lead through the shared helper in the capture handler (coreswift_external),
        // so this branch stays webhook-only instead of double-pushing.
        return;
    }

    // Execute each action
    for action in &actions {
        let enabled = action
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !enabled {
            continue;
        }

        let action_type = action
            .get("action_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let action_config = action
            .get("config")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        let action_config_val = action.get("config").cloned().unwrap_or_default();

        let payload = build_entry_payload(
            campaign_name,
            campaign_slug,
            campaign_type,
            contact_first_name,
            contact_last_name,
            contact_email,
            contact_phone,
            contact_website,
            contact_business_name,
            outcome,
            tags,
            score,
            answers,
            utm_source,
            utm_medium,
            utm_campaign,
            referrer_url,
            page_url,
        );

        match action_type {
            "webhook" => {
                let url = action_config
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !url.is_empty() && outbound_webhook_allowed(&state.db, account_id, url).await {
                    let method = action_config
                        .get("method")
                        .and_then(|v| v.as_str())
                        .unwrap_or("POST");
                    fire_webhook_with_method(&state.http_client, url, method, &payload).await;
                }
            }
            "coreswift_contact" => {
                // ONE CoreSwift path: the shared inbound helper -> hub
                // /api/external/contacts (list membership + tags ride in the payload).
                let list_id = action_config
                    .get("list_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let mut push_tags: Vec<String> = tags.to_vec();
                if let Some(t) = action_config.get("tag").and_then(|v| v.as_str()) {
                    if !t.is_empty() {
                        push_tags.push(t.to_string());
                    }
                }
                let _ = crate::delivery::coreswift_external::push_lead_to_coreswift(
                    state,
                    account_id,
                    contact_id,
                    &push_tags,
                    list_id,
                    json!({}),
                    "output_action:coreswift_contact",
                )
                .await;
            }
            "email" => {
                let subject = action_config
                    .get("subject")
                    .and_then(|v| v.as_str())
                    .unwrap_or("New campaign entry");
                let body = action_config
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or("A new entry was received.");
                let to = action_config
                    .get("to")
                    .and_then(|v| v.as_str())
                    .unwrap_or(contact_email);
                let from_name = action_config
                    .get("from_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("IncentiveSwift");

                // Render body with template variables
                let rendered_body = render_template(body, &payload);
                let rendered_subject = render_template(subject, &payload);
                // A `{{terms}}` / `{{legal}}` merge field resolves at render time through the ONE
                // legal resolver (account default -> pre-populated sample); no redeploy needed.
                let rt = payload
                    .get("prize")
                    .and_then(|p| p.get("label"))
                    .and_then(|v| v.as_str())
                    .and_then(crate::rewards::terms::reward_type_of);
                let rendered_body = crate::rewards::terms::resolve_legal_tokens(
                    &state.db,
                    Some(*account_id),
                    rt,
                    &rendered_body,
                )
                .await;
                let rendered_subject = crate::rewards::terms::resolve_legal_tokens(
                    &state.db,
                    Some(*account_id),
                    rt,
                    &rendered_subject,
                )
                .await;

                let consent = crate::consent_check::gate(
                    &state.db,
                    &crate::consent_check::CheckRequest {
                        account_id: *account_id,
                        channel: "email",
                        purpose: "contest_loyalty",
                        identifier_kind: "email",
                        identifier: to,
                        correlation_key: &format!(
                            "incentiveswift:output_action:email:send:{contact_id}"
                        ),
                        point: crate::consent_check::Point::Send,
                        template_type: Some("output_action_email"),
                        never_block: false,
                    },
                )
                .await;
                if let Some(reason) = consent {
                    tracing::info!(to = %to, reason = %reason, "output action email withheld by consent check");
                } else {
                    let _ = crate::delivery::sender::send_email(
                        &state.db,
                        *account_id,
                        to,
                        &rendered_subject,
                        &rendered_body,
                    )
                    .await;
                }
            }
            "sms" => {
                let message = action_config
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("You have a new campaign entry!");
                let phone = action_config
                    .get("to")
                    .and_then(|v| v.as_str())
                    .unwrap_or(contact_phone);
                if !phone.is_empty() {
                    let rendered = render_template(message, &payload);
                    // SMS legal line: `{{terms}}` / `{{legal}}` / `{{legal_line}}` resolves at
                    // render time through the one resolver (account default -> sample).
                    let rt = payload
                        .get("prize")
                        .and_then(|p| p.get("label"))
                        .and_then(|v| v.as_str())
                        .and_then(crate::rewards::terms::reward_type_of);
                    let rendered = crate::rewards::terms::resolve_legal_tokens(
                        &state.db,
                        Some(*account_id),
                        rt,
                        &rendered,
                    )
                    .await;
                    let _ = send_sms_via_telnyx(state, account_id, phone, &rendered).await;
                }
            }
            "n8n" => {
                let webhook_url = action_config
                    .get("webhook_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !webhook_url.is_empty()
                    && outbound_webhook_allowed(&state.db, account_id, webhook_url).await
                {
                    let mut req = state.http_client.post(webhook_url).json(&payload);
                    if let Some(api_key) = action_config
                        .get("n8n_api_key")
                        .and_then(|v| v.as_str())
                        .filter(|k| !k.is_empty())
                    {
                        req = req.header("X-API-Key", api_key);
                    }
                    let _ = req
                        .header("User-Agent", "IncentiveSwift-n8nOutputAction/1.0")
                        .timeout(std::time::Duration::from_secs(15))
                        .send()
                        .await;
                }
            }
            _ => {
                tracing::warn!("Unknown output action type: {}", action_type);
            }
        }
    }
}

/// Build the entry payload dict for use in templates
fn build_entry_payload<'a>(
    campaign_name: &'a str,
    campaign_slug: &'a str,
    campaign_type: &'a str,
    contact_first_name: &'a str,
    contact_last_name: &'a str,
    contact_email: &'a str,
    contact_phone: &'a str,
    contact_website: &'a str,
    contact_business_name: &'a str,
    outcome: &'a str,
    tags: &'a [String],
    score: Option<f64>,
    answers: Option<&'a Value>,
    utm_source: Option<&'a str>,
    utm_medium: Option<&'a str>,
    utm_campaign: Option<&'a str>,
    referrer_url: Option<&'a str>,
    page_url: Option<&'a str>,
) -> Value {
    json!({
        "campaign": {
            "name": campaign_name,
            "slug": campaign_slug,
            "type": campaign_type,
        },
        "contact": {
            "first_name": contact_first_name,
            "last_name": contact_last_name,
            "email": contact_email,
            "phone": contact_phone,
            "website": contact_website,
            "business_name": contact_business_name,
        },
        "outcome": outcome,
        "tags": tags,
        "score": score,
        "answers": answers,
        "source": {
            "utm_source": utm_source,
            "utm_medium": utm_medium,
            "utm_campaign": utm_campaign,
            "referrer_url": referrer_url,
            "page_url": page_url,
        },
        "timestamp": chrono::Utc::now().to_rfc3339(),
    })
}

/// Simple template rendering: replace {{key}} with values from payload
///
/// Double braces ONLY (the advertised vocabulary, `GET /api/v1/email-templates/merge-fields`);
/// `{{#if key}}…{{/if}}` sections are resolved first so a row can carry an optional clause
/// (kanban t_cdc24339). A leftover placeholder is logged by name instead of going out as copy —
/// kanban t_e43521d2.
fn render_template(template: &str, payload: &Value) -> String {
    let mut result = crate::template_render::resolve_sections(template, payload);

    // Flatten the payload for easy access: {{ campaign.name }}, {{ contact.email }}, etc.
    let flat = flatten_json(payload, "");

    for (key, val) in &flat {
        let placeholder = format!("{{{{{}}}}}", key);
        result = result.replace(&placeholder, val);
    }

    crate::template_render::warn_unsubstituted(&result, "campaign output action template");
    result
}

/// Flatten JSON to dot-notation key:value pairs
fn flatten_json(value: &Value, prefix: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{}.{}", prefix, k)
                };
                result.extend(flatten_json(v, &key));
            }
        }
        Value::String(s) => {
            result.push((prefix.to_string(), s.clone()));
        }
        Value::Number(n) => {
            result.push((prefix.to_string(), n.to_string()));
        }
        Value::Bool(b) => {
            result.push((prefix.to_string(), b.to_string()));
        }
        Value::Array(arr) => {
            let items: Vec<String> = arr
                .iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect();
            result.push((prefix.to_string(), items.join(", ")));
        }
        Value::Null => {
            result.push((prefix.to_string(), String::new()));
        }
    }
    result
}

/// Fire a simple POST webhook with entry payload
async fn fire_webhook(client: &Client, url: &str, payload: &Value) -> Result<(), String> {
    let resp = client
        .post(url)
        .json(payload)
        .timeout(std::time::Duration::from_secs(15))
        .header("User-Agent", "IncentiveSwift-OutputAction/1.0")
        .send()
        .await
        .map_err(|e| format!("Webhook request failed: {}", e))?;

    let status = resp.status().as_u16();
    tracing::debug!("Webhook {} returned status {}", url, status);
    Ok(())
}

/// Fire webhook with configurable method
async fn fire_webhook_with_method(client: &Client, url: &str, method: &str, payload: &Value) {
    let req = match method {
        "GET" => client.get(url),
        _ => client.post(url).json(payload),
    };

    let resp = req
        .timeout(std::time::Duration::from_secs(15))
        .header("User-Agent", "IncentiveSwift-OutputAction/1.0")
        .send()
        .await;

    match resp {
        Ok(r) => tracing::debug!("Webhook {} returned {}", url, r.status()),
        Err(e) => tracing::warn!("Webhook {} failed: {}", url, e),
    }
}

/// Send a campaign SMS through the ONE send path (`crate::sms_wallet::send_text`): the
/// workspace's own Telnyx key when it chose one, otherwise one IncentiveSwift credit per text,
/// refused with a plain sentence when the wallet is empty (kanban t_3695b751).
async fn send_sms_via_telnyx(state: &AppState, account_id: &Uuid, to: &str, message: &str) {
    match crate::sms_wallet::send_text(
        state,
        Some(*account_id),
        to,
        message,
        false,
        "contest_loyalty",
    )
    .await
    {
        Ok(receipt) => {
            if let Some(reason) = receipt.withheld {
                tracing::info!(to = %to, reason = %reason, "campaign SMS withheld before any provider call");
            }
        }
        Err(e) => {
            // A refusal (empty wallet, no key, provider refused) is reported, never claimed as sent.
            tracing::warn!(to = %to, error = %e, "campaign SMS not sent");
        }
    }
}
