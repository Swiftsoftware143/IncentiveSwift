//! Spin wheel API handlers for IncentiveSwift prize pool draws.
//!
//! Includes prize delivery (email/redirect) and integration hub firing.

use crate::db::campaigns;
use crate::db::contacts;
use crate::error::AppError;
use crate::handlers::campaign_integrations;
use crate::handlers::campaigns::campaign_for_caller;
use crate::mechanics::prize_draw;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Available providers for prize delivery delivery_templates.
const DELIVERY_PROVIDERS: &[&str] = &[
    "mailgun",
    "sendgrid",
    "sendiio",
    "letterman",
    "nexweave",
    "sam_gov",
];

/// Generate a short random hex string for redemption codes.
fn generate_redemption_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let hex_bytes: String = (0..4).map(|_| format!("{:02x}", rng.gen::<u8>())).collect();
    format!("REDEEM-{}", hex_bytes.to_uppercase())
}

// ---------------------------------------------------------------------------
// Request / Response types
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct SpinRequestBody {
    /// Existing contact UUID, or omit to create an anonymous contact
    pub contact_id: Option<Uuid>,
    /// When creating an anonymous contact, optionally provide email/phone
    pub email: Option<String>,
    pub phone: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub website: Option<String>,
    pub answers: Option<Value>,
    /// Source tracking fields
    pub utm_source: Option<String>,
    pub utm_medium: Option<String>,
    pub utm_campaign: Option<String>,
    pub referrer_url: Option<String>,
    pub page_url: Option<String>,
    /// The referral code this visitor arrived with (`?ref=` on a shared campaign link). The served
    /// play page forwards it so the referrer is credited on the SPIN — the same two directions
    /// `POST /api/v1/entries` wires (kanban t_ad98b6ab); before t_6723eb30 a spin_wheel participant
    /// got no share link and a friend arriving through one was never credited.
    #[serde(rename = "ref", default)]
    pub referral_code: Option<String>,
}

#[derive(Deserialize)]
pub struct SpinStatusQuery {
    pub contact_id: Option<Uuid>,
    pub email: Option<String>,
    pub phone: Option<String>,
}

#[derive(Deserialize)]
pub struct WinsQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub redeemed_only: Option<bool>,
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub struct CampaignWinRow {
    pub id: Uuid,
    pub entry_id: Option<Uuid>,
    pub contact_id: Uuid,
    pub campaign_id: Uuid,
    pub prize_id: String,
    pub prize_label: String,
    pub prize_type: String,
    pub streak_when_won: i32,
    pub was_pity: bool,
    pub redeemed: bool,
    pub redeemed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub redemption_code: Option<String>,
    /// WHO won, alongside the code (cron 2026-10-18). The stored row carries only `contact_id`,
    /// which is useless to an operator holding a voucher at the counter: honouring a code means
    /// knowing whose code it is. Joined in here so the Wins screen does not need N+1 reads.
    pub contact_email: Option<String>,
    pub contact_name: Option<String>,
}

#[derive(Deserialize)]
pub struct RedeemBody {
    pub contact_id: Option<Uuid>,
}

// ---------------------------------------------------------------------------
// Helper: resolve contact by id, email, or phone
// ---------------------------------------------------------------------------

/// Resolve (or create) the spinner's contact and link it to the campaign's account
/// (`contact_tenants`, kanban t_369cb159): a caller-supplied `contact_id` is only accepted when the
/// campaign owner may ALREADY see it, so a stranger's id cannot be adopted by naming it.
async fn resolve_contact(
    state: &AppState,
    body: &SpinRequestBody,
    account_id: &Uuid,
) -> Result<Uuid, AppError> {
    if let Some(cid) = body.contact_id {
        // Verify the campaign owner may already see this contact
        contacts::get_contact(&state.db, account_id, &cid).await?;
        return Ok(cid);
    }

    let email = body.email.as_deref();
    let phone = body.phone.as_deref();

    if email.is_none() && phone.is_none() {
        return Err(AppError::BadRequest(
            "Either contact_id, email, or phone is required".to_string(),
        ));
    }

    // Create or find contact via upsert
    let input = contacts::ContactInput {
        first_name: body.first_name.clone(),
        last_name: body.last_name.clone(),
        email: body.email.clone(),
        phone: body.phone.clone(),
        website: body.website.clone(),
        business_name: None,
    };

    let contact_id = contacts::upsert_contact(&state.db, &input, Some(*account_id), "spin").await?;
    Ok(contact_id)
}

// ---------------------------------------------------------------------------
// Delivery config parsing
// ---------------------------------------------------------------------------

/// Prize delivery config stored in each prize's section of campaign config.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct PrizeDeliveryConfig {
    #[serde(default)]
    pub method: String, // "none", "email", "redirect"
    pub subject: Option<String>,
    pub body: Option<String>,
    pub redirect_url: Option<String>,
}

/// Extract delivery config from a prize's config, or return default.
fn get_prize_delivery(prize_json: &serde_json::Value) -> PrizeDeliveryConfig {
    prize_json
        .get("delivery")
        .and_then(|d| serde_json::from_value(d.clone()).ok())
        .unwrap_or(PrizeDeliveryConfig {
            method: "none".to_string(),
            subject: None,
            body: None,
            redirect_url: None,
        })
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// POST /api/v1/campaigns/{slug}/spin
/// Execute a spin for a contact on a campaign. Creates an anonymous contact if
/// no contact_id is provided (must have email or phone).
/// After a win, generates a redemption code, handles delivery (email/redirect),
/// and fires campaign integrations.
pub async fn spin(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<SpinRequestBody>,
) -> Result<Json<Value>, AppError> {
    // The visitor's own IP at the door, for the referral abuse rules (kanban t_9fb638ee).
    let (_ua, visitor_ip) = crate::handlers::mechanic_common::extract_source(&headers);

    // Resolve campaign by slug
    let campaign = campaigns::get_campaign_by_slug(&state.db, &slug).await?;

    if campaign.status != "active" {
        return Err(AppError::Forbidden("Campaign is not active".to_string()));
    }

    if campaign.r#type != "spin_wheel" {
        return Err(AppError::BadRequest(format!(
            "Campaign '{}' is type '{}', not 'spin_wheel'",
            campaign.slug, campaign.r#type
        )));
    }

    // Play-time gate: enforce the campaign owner's plan tier includes this mechanic.
    // Free/subtracted tiers get 402 (UpgradeRequired) before any prize draw.
    crate::access::feature_gate::enforce_mechanic_feature(
        &state,
        &campaign.account_id.to_string(),
        &campaign.r#type,
    )
    .await?;

    let contact_id = {
        // REFUSE BEFORE ANY ROW IS MINTED (2026-11-08). The prize-pool check lives in the draw,
        // which runs after `resolve_contact` — so a spin on a campaign that cannot pay still wrote
        // a contact, and the operator's audience filled with people who never had a chance to win
        // anything. Measured on live before this guard: one refused spin, one new contact.
        if crate::mechanics::prize_draw::pool_prize_count(&campaign.config) == 0 {
            tracing::error!(
                campaign = %campaign.id,
                "spin refused before contact resolution: the prize pool has no prizes"
            );
            return Err(AppError::Conflict(
                "This campaign isn't ready to play yet — please check back soon.".to_string(),
            ));
        }
        resolve_contact(&state, &body, &campaign.account_id).await?
    };

    // Campaign referral loop (kanban t_6723eb30) — placed right after the contact is
    // resolved/created, before the win arm's `crate::db::spawn_service(async move ...)` takes `state` and part
    // of `campaign` by value.
    //
    // `POST /api/v1/entries` wires both directions (t_ad98b6ab); a spin_wheel campaign is the
    // majority of the served player surface, so its participants must not be the ones who get no
    // share link. Same two directions, same helpers:
    //   * a spin that arrived with `?ref=<code>` credits the referrer of that code;
    //   * every spinner also gets their OWN code + share link for this campaign, which the play
    //     page renders as the share box from the response below.
    // Both are best-effort: the referral is a reward on top of the spin, so a referral write must
    // never turn a completed spin into a 500. A failure is logged, never swallowed silently.
    if let Some(ref_code) = body.referral_code.as_deref().filter(|c| !c.is_empty()) {
        if let Err(e) = crate::handlers::viral_handler::handle_referral_credit(
            &state,
            &campaign.id,
            Some(ref_code),
            &contact_id,
            "spin",
            visitor_ip.as_deref(),
            body.email.as_deref(),
        )
        .await
        {
            tracing::warn!(
                "spin campaign {}: referral credit for code {ref_code:?} failed: {e}",
                campaign.slug
            );
        }
    }
    let (referral_code, referral_link, referral_clicks, referral_signups, referral_qualified) =
        match crate::db::viral::ensure_campaign_referral(
            &state.db,
            &campaign.id,
            &contact_id,
            "participant",
        )
        .await
        {
            Ok(r) => {
                let code = r.referral_code.clone();
                match crate::db::viral::referral_share_payload(&state.db, &campaign, &r).await {
                    Ok((link, counts)) => (
                        Some(code),
                        Some(link),
                        counts.clicks,
                        counts.signups,
                        counts.qualified,
                    ),
                    Err(e) => {
                        tracing::warn!(
                            "spin campaign {}: could not build referral share payload: {e}",
                            campaign.slug
                        );
                        (
                            Some(code),
                            Some(format!(
                                "{}/c/{}?ref={}",
                                crate::email::APP_URL,
                                campaign.slug,
                                r.referral_code
                            )),
                            0,
                            0,
                            0,
                        )
                    }
                }
            }
            Err(e) => {
                tracing::warn!(
                    "spin campaign {}: could not mint a campaign referral code: {e}",
                    campaign.slug
                );
                (None, None, 0, 0, 0)
            }
        };

    // Extract source tracking from headers
    let user_agent = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let ip_address = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .or_else(|| headers.get("x-real-ip").and_then(|v| v.to_str().ok()))
        .map(|s| s.to_string());

    // Clone source tracking fields before move into apply_prize_draw
    let utm_source = body.utm_source.clone();
    let utm_medium = body.utm_medium.clone();
    let utm_campaign = body.utm_campaign.clone();
    let referrer_url = body.referrer_url.clone();
    let page_url = body.page_url.clone();

    // Get contact info for delivery
    let contact = contacts::get_contact(&state.db, &campaign.account_id, &contact_id).await?;

    // Build contact JSON for entry webhook (used after prize draw)
    let contact_val = json!({
        "first_name": contact.first_name,
        "last_name": contact.last_name,
        "email": contact.email,
        "phone": contact.phone,
        "website": contact.website,
        "business_name": contact.business_name,
    });

    // Execute the prize draw
    let result = prize_draw::apply_prize_draw(
        &state.db,
        &campaign.id,
        &contact_id,
        &campaign.config,
        utm_source,
        utm_medium,
        utm_campaign,
        referrer_url,
        page_url,
        user_agent,
        ip_address,
    )
    .await?;

    tracing::info!(
        "Spin: contact={} campaign={} prize={} won={} pity={} streak={} total={}",
        contact_id,
        campaign.slug,
        result.prize_label,
        result.won,
        result.was_pity,
        result.streak,
        result.total_spins
    );

    // Logic-based completion redirects (kanban t_0e525c6f): loaded HERE, while `state` is still
    // ours — the win arm below moves it into a spawned integration task, and the response is built
    // after that. Resolved later, at the response, so it runs after the prize is stored.
    let redirect_rules = crate::campaign_redirects::load(&state.db, &campaign.id)
        .await
        .unwrap_or_default();
    let campaign_slug_for_redirect = campaign.slug.clone();
    let campaign_page_path = crate::campaign_paths::public_path(&campaign.r#type, &campaign.path);

    // CoreSwift lead sync (kanban t_4b20c221): the spin/prize-draw mechanic is a customer-capture
    // door. The interest tag is the campaign name verbatim (the thing the customer responded to);
    // the draw outcome rides in `fields`, and the operator's own entry-form answers (answers._custom,
    // kanban t_36f7c34f) fold in beside it so `field:<key>` rules read them exactly like quiz/IQS.
    let mut spin_fields =
        crate::delivery::coreswift_external::entry_form_fields(body.answers.as_ref());
    spin_fields.insert(
        "outcome".into(),
        json!(if result.won { "winner" } else { "loss" }),
    );
    crate::delivery::coreswift_external::spawn_contact_sync(
        state.clone(),
        campaign.account_id,
        contact_id,
        vec![campaign.name.clone()],
        None,
        Value::Object(spin_fields),
        "spin",
    );

    // If won, handle delivery + redemption code + integrations
    let mut redemption_code: Option<String> = None;
    let mut redirect_url: Option<String> = None;
    let mut delivery_info: Option<Value> = None;

    // If custom field answers were provided, store them on the entry
    if let Some(ref answers) = body.answers {
        // Update the most recent entry for this contact+campaign with custom answers
        let _ = sqlx::query(
            r#"UPDATE entries SET answers = answers || $1::jsonb
               WHERE id = (
                   SELECT id FROM entries
                   WHERE contact_id = $2 AND campaign_id = $3
                   ORDER BY created_at DESC LIMIT 1
               )"#,
        )
        .bind(answers)
        .bind(contact_id)
        .bind(campaign.id)
        .execute(&state.db)
        .await;
    }

    // Execute all configured output actions (webhooks, CoreSwift sync, emails, SMS, etc.)
    let outcome = if result.won { "winner" } else { "loss" };
    let campaign_config = campaign.config.clone();
    let campaign_name = campaign.name.clone();
    let campaign_slug = campaign.slug.clone();
    let campaign_type = campaign.r#type.clone();

    let fn1 = contact.first_name.as_deref().unwrap_or("").to_string();
    let ln1 = contact.last_name.as_deref().unwrap_or("").to_string();
    let em1 = contact.email.as_deref().unwrap_or("").to_string();
    let ph1 = contact.phone.as_deref().unwrap_or("").to_string();
    let ws1 = contact.website.as_deref().unwrap_or("").to_string();
    let bn1 = contact.business_name.as_deref().unwrap_or("").to_string();
    let outcome_str = outcome.to_string();

    crate::db::spawn_service({
        let state = state.clone();
        let campaign_id = campaign.id;
        let contact_id = contact_id;
        let account_id = campaign.account_id;
        let answers = body.answers.clone();
        let utm_source = body.utm_source.clone();
        let utm_medium = body.utm_medium.clone();
        let utm_campaign = body.utm_campaign.clone();
        let referrer_url = body.referrer_url.clone();
        let page_url = body.page_url.clone();
        async move {
            crate::delivery::output_actions::execute_output_actions(
                &state,
                &campaign_id,
                &campaign_name,
                &campaign_slug,
                &campaign_type,
                &campaign_config,
                &contact_id,
                &fn1,
                &ln1,
                &em1,
                &ph1,
                &ws1,
                &bn1,
                &account_id,
                &outcome_str,
                &[],
                None,
                answers.as_ref(),
                utm_source.as_deref(),
                utm_medium.as_deref(),
                utm_campaign.as_deref(),
                referrer_url.as_deref(),
                page_url.as_deref(),
            )
            .await;
        }
    });

    if result.won {
        // Generate redemption code
        let code = generate_redemption_code();
        redemption_code = Some(code.clone());

        // Update the win record with the redemption code
        let _ = prize_draw::set_redemption_code(
            &state.db,
            &campaign.id,
            &contact_id,
            &result.prize_id,
            &code,
        )
        .await;

        // Check prize delivery config from campaign config
        if let Some(prize_pool) = campaign.config.get("prize_pool") {
            if let Some(prizes) = prize_pool.get("prizes").and_then(|p| p.as_array()) {
                if let Some(prize_json) = prizes
                    .iter()
                    .find(|p| p.get("id").and_then(|id| id.as_str()) == Some(&result.prize_id))
                {
                    let delivery = get_prize_delivery(prize_json);

                    match delivery.method.as_str() {
                        "email" => {
                            // Fire email delivery via webhook to configured email provider
                            let subject = delivery
                                .subject
                                .unwrap_or_else(|| format!("You won: {}!", result.prize_label));
                            let body_template = delivery.body
                                .unwrap_or_else(|| "Congratulations! You won {prize_label}. Use code {code} to redeem.".to_string());

                            // Substitute placeholders
                            let body = body_template
                                .replace("{code}", &code)
                                .replace("{prize_label}", &result.prize_label)
                                .replace(
                                    "{contact_name}",
                                    contact.first_name.as_deref().unwrap_or("there"),
                                )
                                .replace("{prize_type}", &result.prize_type);

                            let subject_final = subject
                                .replace("{prize_label}", &result.prize_label)
                                .replace("{code}", &code)
                                .replace(
                                    "{contact_name}",
                                    contact.first_name.as_deref().unwrap_or("there"),
                                );

                            delivery_info = Some(json!({
                                "method": "email",
                                "subject": subject_final,
                                "body": body,
                                "redemption_code": code,
                            }));

                            // Fire integrations for delivery
                            // In a full implementation, this would use a provider key to send email
                            tracing::info!(
                                "Prize email delivery: contact={} slug={} prize={} code={}",
                                contact_id,
                                slug,
                                result.prize_label,
                                code
                            );
                        }
                        "redirect" => {
                            redirect_url = delivery.redirect_url.clone();
                            if let Some(ref url) = redirect_url {
                                // Substitute placeholders in URL
                                let url_with_code = url
                                    .replace("{code}", &code)
                                    .replace("{prize_label}", &result.prize_label)
                                    .replace("{contact_id}", &contact_id.to_string());

                                delivery_info = Some(json!({
                                    "method": "redirect",
                                    "redirect_url": url_with_code,
                                    "redemption_code": code,
                                }));
                            }
                        }
                        _ => {
                            // No delivery method configured — just include redemption code
                            delivery_info = Some(json!({
                                "method": "none",
                                "redemption_code": code,
                            }));
                        }
                    }
                } else {
                    delivery_info = Some(json!({
                        "method": "none",
                        "redemption_code": code,
                    }));
                }
            } else {
                delivery_info = Some(json!({
                    "method": "none",
                    "redemption_code": code,
                }));
            }
        } else {
            delivery_info = Some(json!({
                "method": "none",
                "redemption_code": code,
            }));
        }

        // Fire campaign integrations on win event
        let contact_email = contact.email.clone();
        let contact_phone = contact.phone.clone();
        let first_name = contact.first_name.clone();
        let last_name = contact.last_name.clone();
        let contact_email_for_mb = contact.email.clone();
        let contact_phone_for_mb = contact.phone.clone();
        let first_name_for_mb = contact.first_name.clone();
        let last_name_for_mb = contact.last_name.clone();

        let prize_info = campaign_integrations::PrizeInfo {
            id: result.prize_id.clone(),
            label: result.prize_label.clone(),
            prize_type: result.prize_type.clone(),
            redemption_code: redemption_code.clone(),
        };

        let contact_info = campaign_integrations::ContactInfo {
            email: contact_email,
            phone: contact_phone,
            first_name,
            last_name,
        };

        // Look up prize-level marketing_boost from campaign_prize_inventory
        let prize_marketing_boost: Option<serde_json::Value> = sqlx::query_scalar(
            r#"SELECT marketing_boost FROM campaign_prize_inventory
               WHERE campaign_id = $1 AND prize_id = $2"#,
        )
        .bind(campaign.id)
        .bind(&result.prize_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();

        // Fire asynchronously so we don't block the response
        let state_for_mb = state.clone();
        let campaign_id_for_mb = campaign.id;
        let campaign_name_for_mb = campaign.name.clone();
        let mb_override = prize_marketing_boost.clone();
        // The entry this win just recorded (prize_draw::apply_prize_draw). It is the
        // only correct owner of the delivery_log row and of the entry_id the
        // integration payload carries — the hub used to invent one.
        let win_entry_id = result.entry_id;
        crate::db::spawn_service(async move {
            if let Some(entry_id) = win_entry_id {
                campaign_integrations::fire_campaign_integrations(
                    &state_for_mb,
                    &campaign.slug,
                    &campaign.name,
                    &campaign.r#type,
                    &campaign.id,
                    &entry_id,
                    "on_win",
                    contact_info,
                    prize_info,
                    result.was_pity,
                    result.streak,
                    result.total_spins,
                    &campaign.account_id,
                )
                .await;
            } else {
                tracing::error!(
                    "spin win for campaign {} recorded no entry id; campaign integrations not fired                      (a delivery_log row may not name an entry that does not exist)",
                    campaign.slug
                );
            }

            // Also fire Marketing Boost direct API send if configured
            // Per-prize marketing_boost takes priority over campaign-level config
            let mb_payload = json!({
                "first_name": first_name_for_mb,
                "last_name": last_name_for_mb,
                "email": contact_email_for_mb,
                "phone": contact_phone_for_mb,
                "campaign_name": campaign_name_for_mb,
                "event": "on_win",
            });
            campaign_integrations::fire_marketing_boost_with_override(
                &state_for_mb,
                &campaign_id_for_mb,
                "on_win",
                &mb_payload,
                mb_override.as_ref(),
            )
            .await;
        });
    }

    // Logic-based completion redirect (kanban t_0e525c6f). Runs for a LOSS as well as a win — a
    // losing segment can carry its own destination — and AFTER the prize draw, the redemption code,
    // the entry and the delivery above, so a redirect can never cost a prize or a lead. A matching
    // rule beats the delivery redirect; with no rule the delivery redirect (if any) stands, exactly
    // as before. `{code}`, `{prize_label}` and `{contact_id}` are filled the same way the delivery
    // arm fills them, so a rule URL can carry the redemption code to the next page.
    {
        let rules = &redirect_rules;
        let completion = crate::campaign_redirects::Completion {
            answers: Vec::new(),
            score_percent: 0.0,
            outcome: if result.won { "won" } else { "lost" }.to_string(),
            segment_id: Some(result.prize_id.clone()),
            total_spins: result.total_spins,
        };
        let host = headers
            .get("host")
            .and_then(|h| h.to_str().ok())
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_string();
        let path = campaign_page_path.clone();
        if let Some((url, rule_id)) =
            crate::campaign_redirects::resolve_destination(rules, &completion, &host, &path)
        {
            let filled = url
                .replace("{code}", redemption_code.as_deref().unwrap_or(""))
                .replace("{prize_label}", &result.prize_label)
                .replace("{contact_id}", &contact_id.to_string());
            tracing::info!(
                "spin campaign={} contact={} segment={} rule={} -> {}",
                campaign_slug_for_redirect,
                contact_id,
                result.prize_id,
                rule_id,
                filled
            );
            redirect_url = Some(filled);
        }
    }

    // ── Reward bank (kanban t_bdb1eb18) ─────────────────────────────────────────────────────────
    // When the winning segment carries a bank `reward_id`, the ONE reward config delivers it — the
    // campaign itself carries no delivery code. A segment with no reward_id is untouched.
    if result.won {
        let bank_reward: Option<Uuid> = campaign
            .config
            .get("prize_pool")
            .and_then(|p| p.get("prizes"))
            .and_then(|p| p.as_array())
            .and_then(|prizes| {
                prizes.iter().find(|p| {
                    p.get("id").and_then(|id| id.as_str()) == Some(result.prize_id.as_str())
                })
            })
            .and_then(|p| p.get("reward_id"))
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s.trim()).ok());
        if let (Some(reward_id), Some(workspace_id)) = (bank_reward, campaign.workspace_id) {
            match crate::rewards::delivery::issue(
                &state,
                campaign.account_id,
                workspace_id,
                reward_id,
                Some(campaign.id),
                Some(contact_id),
                None,
            )
            .await
            {
                Ok(v) => {
                    if let Some(c) = v.get("code").and_then(|c| c.as_str()) {
                        redemption_code = Some(c.to_string());
                    }
                    let mut info = delivery_info.take().unwrap_or_else(|| json!({}));
                    info["reward_bank"] = v.clone();
                    delivery_info = Some(info);
                }
                Err(e) => tracing::warn!(error = %e, "reward bank: issue failed"),
            }
        }
    }

    // Build response
    //
    // `referral_code` / `referral_link` are this participant's own campaign share link
    // (`{origin}/c/{slug}?ref={code}`), null only if minting failed — the play page renders them as
    // the "share this campaign" affordance (kanban t_6723eb30). They are minted above, before the
    // win arm's spawn moves things.
    let mut response = json!({
        "result": result,
        "contact_id": contact_id,
        "campaign_id": campaign.id,
        "referral_code": referral_code,
        "referral_link": referral_link,
        "referral_clicks": referral_clicks,
        "referral_signups": referral_signups,
        "referral_qualified": referral_qualified,
    });

    if let Some(code) = redemption_code {
        response["redemption_code"] = json!(code);
    }

    if let Some(url) = redirect_url {
        response["redirect_url"] = json!(url);
    }

    if let Some(info) = delivery_info {
        response["delivery"] = info;
    }

    Ok(Json(response))
}

/// GET /api/v1/campaigns/{slug}/spin-status
/// Check current spin status for a contact (streak, remaining spins, etc.).
/// Uses query parameters for GET request.
pub async fn spin_status(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    query: axum::extract::Query<SpinStatusQuery>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaigns::get_campaign_by_slug(&state.db, &slug).await?;

    let contact_id = if let Some(cid) = query.contact_id {
        contacts::get_contact(&state.db, &campaign.account_id, &cid).await?;
        cid
    } else if let Some(ref email) = query.email {
        let input = contacts::ContactInput {
            first_name: None,
            last_name: None,
            email: Some(email.clone()),
            phone: None,
            website: None,
            business_name: None,
        };
        contacts::upsert_contact(&state.db, &input, Some(campaign.account_id), "spin_status")
            .await?
    } else if let Some(ref phone) = query.phone {
        let input = contacts::ContactInput {
            first_name: None,
            last_name: None,
            email: None,
            phone: Some(phone.clone()),
            website: None,
            business_name: None,
        };
        contacts::upsert_contact(&state.db, &input, Some(campaign.account_id), "spin_status")
            .await?
    } else {
        return Err(AppError::BadRequest(
            "Either contact_id, email, or phone query parameter is required".to_string(),
        ));
    };

    let status =
        prize_draw::get_spin_status(&state.db, &campaign.id, &contact_id, &campaign.config).await?;

    // A WINNER MUST BE ABLE TO SEE WHAT THEY WON AGAIN (2026-11-01). The play page renders the
    // prize label and the redemption code straight out of the SPIN response and stores neither, so
    // a player who reloads the page — or comes back later — had no way to retrieve a code they had
    // already been awarded. The only other copy is the win EMAIL, which does not exist for a player
    // who gave no address. `campaign_wins` has carried the label and the code since `record_win`
    // shipped; nothing ever surfaced them back to the player whose win it is.
    //
    // ADDITIVE on purpose: `status` keeps its existing shape (this endpoint answers "how many spins
    // are left", and its `won`/`prize_*` fields are placeholders for that query, so they are left
    // exactly as they were). The player's own most recent win on THIS campaign is reported beside
    // it, looked up through the contact this call already resolved from the caller's own id, email
    // or phone — there is no parameter that could name somebody else's win.
    let last_win = sqlx::query(
        r#"SELECT prize_label, redemption_code, redeemed, created_at
             FROM campaign_wins
            WHERE campaign_id = $1 AND contact_id = $2
            ORDER BY created_at DESC
            LIMIT 1"#,
    )
    .bind(campaign.id)
    .bind(contact_id)
    .fetch_optional(&state.db)
    .await?
    .map(|row| {
        let label: Option<String> = row.try_get("prize_label").ok();
        let code: Option<String> = row.try_get("redemption_code").ok();
        let redeemed: bool = row.try_get("redeemed").unwrap_or(false);
        let at: Option<chrono::DateTime<chrono::Utc>> = row.try_get("created_at").ok();
        json!({
            "prize_label": label,
            "redemption_code": code,
            "redeemed": redeemed,
            "won_at": at.map(|t| t.to_rfc3339()),
        })
    });

    Ok(Json(json!({
        "status": status,
        "contact_id": contact_id,
        "campaign_id": campaign.id,
        "last_win": last_win,
    })))
}

/// GET /api/v1/campaigns/{slug}/wins
/// List all wins for a campaign (admin).
pub async fn list_wins(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path(slug): Path<String>,
    query: axum::extract::Query<WinsQuery>,
) -> Result<Json<Value>, AppError> {
    // Scoped (kanban t_734f1f94): this authoring read used to hand any caller every win of any
    // campaign, redemption codes included.
    let campaign = campaign_for_caller(&state, &slug, &user).await?;

    let limit = query.limit.unwrap_or(50).min(200);
    let offset = query.offset.unwrap_or(0);

    let wins: Vec<CampaignWinRow> = if query.redeemed_only.unwrap_or(false) {
        sqlx::query_as::<_, CampaignWinRow>(
            r#"SELECT w.id, w.entry_id, w.contact_id, w.campaign_id, w.prize_id, w.prize_label,
                      w.prize_type, w.streak_when_won, w.was_pity, w.redeemed, w.redeemed_at,
                      w.created_at, w.redemption_code,
                      c.email AS contact_email,
                      NULLIF(TRIM(CONCAT_WS(' ', c.first_name, c.last_name)), '') AS contact_name
               FROM campaign_wins w
               LEFT JOIN contacts c ON c.id = w.contact_id
               WHERE w.campaign_id = $1 AND w.redeemed = true
               ORDER BY w.created_at DESC
               LIMIT $2 OFFSET $3"#,
        )
        .bind(campaign.id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query_as::<_, CampaignWinRow>(
            r#"SELECT w.id, w.entry_id, w.contact_id, w.campaign_id, w.prize_id, w.prize_label,
                      w.prize_type, w.streak_when_won, w.was_pity, w.redeemed, w.redeemed_at,
                      w.created_at, w.redemption_code,
                      c.email AS contact_email,
                      NULLIF(TRIM(CONCAT_WS(' ', c.first_name, c.last_name)), '') AS contact_name
               FROM campaign_wins w
               LEFT JOIN contacts c ON c.id = w.contact_id
               WHERE w.campaign_id = $1
               ORDER BY w.created_at DESC
               LIMIT $2 OFFSET $3"#,
        )
        .bind(campaign.id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&state.db)
        .await?
    };

    let total_count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM campaign_wins WHERE campaign_id = $1"#)
            .bind(campaign.id)
            .fetch_one(&state.db)
            .await?;

    Ok(Json(json!({
        "wins": wins,
        "total": total_count,
        "limit": limit,
        "offset": offset,
    })))
}

/// POST /api/v1/campaigns/{slug}/wins/{win_id}/redeem
/// Mark a win as redeemed.
pub async fn redeem_win(
    State(state): State<AppState>,
    user: crate::security::auth::AuthenticatedUser,
    Path((slug, win_id)): Path<(String, String)>,
    Json(_body): Json<RedeemBody>,
) -> Result<Json<Value>, AppError> {
    // Scoped (kanban t_734f1f94): this route had no authenticated caller at all, so anyone could
    // mark another tenant's win redeemed.
    let campaign = campaign_for_caller(&state, &slug, &user).await?;
    let win_uuid = Uuid::parse_str(&win_id)
        .map_err(|_| AppError::BadRequest("Invalid win ID format".to_string()))?;

    let result = sqlx::query(
        r#"UPDATE campaign_wins
           SET redeemed = true, redeemed_at = now()
           WHERE id = $1 AND campaign_id = $2 AND redeemed = false"#,
    )
    .bind(win_uuid)
    .bind(campaign.id)
    .execute(&state.db)
    .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(
            "Win not found or already redeemed".to_string(),
        ));
    }

    Ok(Json(json!({ "status": "redeemed" })))
}
