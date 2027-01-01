//! Entry handler — the core capture endpoint.

use crate::db::{campaigns, contacts, entries};
use crate::delivery::{payload::ContactPayload, payload::DeliveryPayload, webhook};
use crate::error::AppError;
use crate::handlers::campaigns::campaign_for_caller;
use crate::security::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// Request body for creating an entry.
#[derive(Deserialize)]
pub struct CreateEntryBody {
    pub contact: ContactBody,
    pub campaign_slug: String,
    pub answers: Option<Value>,
    pub score: Option<i32>,
    pub utm_source: Option<String>,
    pub utm_medium: Option<String>,
    pub utm_campaign: Option<String>,
    pub referrer_url: Option<String>,
    pub page_url: Option<String>,
    /// The referral code this visitor arrived with (`?ref=` on a shared campaign link). The served
    /// `/play/{slug}` page forwards it from the URL so the referrer is credited on the ENTRY — the
    /// conversion that matters — and not only on an earn-link click (kanban t_ad98b6ab). Absent for
    /// an organic visit, and a code that matches nothing credits nobody (and logs why).
    #[serde(rename = "ref", default)]
    pub referral_code: Option<String>,
    /// Consent choices from the entry form (kanban t_b88ec374): marketing and newsletter are
    /// separate boxes, unticked by default, and are NOT covered by entering the contest.
    /// Absent = neither box was ticked.
    #[serde(default)]
    pub consent: Option<ConsentChoice>,
}

/// Which optional consent boxes the visitor ticked. Anything other than `Some(true)` means
/// "not ticked"; `form_id` names the form that showed the wording (server default:
/// `play:<campaign slug>`).
#[derive(Deserialize, Default)]
pub struct ConsentChoice {
    #[serde(default)]
    pub marketing: Option<bool>,
    #[serde(default)]
    pub newsletter: Option<bool>,
    #[serde(default)]
    pub form_id: Option<String>,
}

#[derive(Deserialize)]
pub struct ContactBody {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
    pub business_name: Option<String>,
}

/// POST /api/v1/entries — create entry (public). Bounded by the campaign's daily entry cap
/// (`check_daily_limit` below) and, at the edge, by nginx's per-visitor `limit_req` on `/api/`.
/// Flow: find campaign -> upsert contact -> check daily limit -> apply pity timer -> create entry -> build payload -> trigger delivery -> return.
/// Extract user agent and IP from request headers.
fn extract_source_headers(headers: &HeaderMap) -> (Option<String>, Option<String>) {
    let user_agent = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let ip_address = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .or_else(|| headers.get("x-real-ip").and_then(|v| v.to_str().ok()))
        .map(|s| s.to_string());
    (user_agent, ip_address)
}

pub async fn create_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateEntryBody>,
) -> Result<Json<Value>, AppError> {
    // 1. Find the campaign FIRST: the contact captured here belongs to the campaign's owner, and
    //    the `contact_tenants` link the upsert writes below is what makes the lead visible to
    //    that owner (kanban t_369cb159). A bad slug therefore no longer side-effects the pool.
    let campaign = campaigns::get_campaign_by_slug(&state.db, &body.campaign_slug).await?;

    // A PAUSED or DRAFT campaign accepts nothing (cron 2026-11-16). `campaigns.status` now has a
    // writer — the console's Pause / Publish control — and the play READ has always refused a
    // non-active campaign, but THIS door still accepted an entry for a paused one (measured live:
    // the paused campaign answered 200 and minted an entry plus its contact). An embed or a cached
    // play page can POST here minutes after an operator pauses, so the refusal belongs at the door
    // — and BEFORE the contact upsert below, so a paused campaign leaves no lead behind either.
    if campaign.status != "active" {
        return Err(AppError::Forbidden(
            "This campaign is not accepting entries right now.".to_string(),
        ));
    }

    // 2. Upsert contact (shared identity row) and link it to the campaign's account.
    let contact_input = contacts::ContactInput {
        first_name: body.contact.first_name.clone(),
        last_name: body.contact.last_name.clone(),
        email: body.contact.email.clone(),
        phone: body.contact.phone.clone(),
        website: body.contact.website.clone(),
        business_name: body.contact.business_name.clone(),
    };
    // Copied here, before it is moved into the entry payload: the referral fraud rules judge the
    // FRIEND'S address, and must still see what the visitor actually sent. (`ip_address` does not
    // exist yet at this point — it is captured below, right after the header extract.)
    let fraud_email = body.contact.email.clone();
    let contact_id = contacts::upsert_contact(
        &state.db,
        &contact_input,
        Some(campaign.account_id),
        "entry",
    )
    .await?;

    // Play-time gate for the mechanics that have no handler of their own. Calculator derives its
    // score from the campaign's own formula (step 4); personality derives its result from the
    // answers the visitor gives (step 4b). Both play through this generic entry-capture endpoint,
    // so both gate on the campaign owner's tier here.
    if campaign.r#type == "calculator" || campaign.r#type == "personality" {
        crate::access::feature_gate::enforce_mechanic_feature(
            &state,
            &campaign.account_id.to_string(),
            &campaign.r#type,
        )
        .await?;
    }

    // 3. Check daily spin limit (before creating entry)
    crate::mechanics::pity_timer::check_daily_limit(
        &state.db,
        &campaign.id,
        &contact_id,
        &campaign.config,
    )
    .await?;

    // 4. The entry's score, then its outcome + tags.
    //
    // The caller's own number wins when it sends one. A `calculator` campaign also derives its
    // score from ITS formula over the answers the customer posted — the same "explicit override,
    // else derive from answers" idiom `score_reveal_handler` already uses — because the served
    // calculator page posts the customer's inputs, not a score. The formula is the tenant's own
    // `campaigns.config.formula`; nothing is invented, so a campaign whose formula is empty (or
    // whose inputs do not satisfy it) leaves the score unset: `entries.score` stays NULL, the
    // placeholder survives, and `template_render::warn_unsubstituted` names it LOUDLY instead of
    // the mail carrying a number nobody computed (kanban t_0e99038b).
    let formula = campaign
        .config
        .get("formula")
        .and_then(|f| f.as_str())
        .unwrap_or("");
    let mut score = body.score;
    if score.is_none() && campaign.r#type == "calculator" {
        score = body
            .answers
            .as_ref()
            .and_then(|a| crate::mechanics::calculator::score_from_answers(formula, a));
        if score.is_none() {
            tracing::warn!(
                "calculator campaign {} produced no score (formula {:?}) — this entry's mail keeps \
                 its {{user_score}} placeholder and the unsubstituted-placeholder warn will name \
                 it. Configure the campaign's formula to give the result a value.",
                campaign.slug,
                formula
            );
        }
    }
    // 4b. A `personality` campaign's result is the TYPE its answers sort the visitor into. This is
    // the arm the mechanic never had (kanban t_3292150a): the console offered "Personality Quiz",
    // the campaign published, and every visitor fell through to this door where `score` stayed NULL
    // and the outcome was "entrant" — so the page told them "Better luck next time" for a quiz that
    // has no losing outcome. `mechanics::scoring::calculate_personality` existed and nothing called
    // it; this is that caller.
    //
    // The result LABELS are the owner's own (`config.outcomes`, index-ordered — see
    // `scoring::personality_outcome`), and a campaign that names none keeps the engine's four, so
    // the mechanic works out of the box. Answers are required: a quiz with no answers has no type,
    // and inventing one ("Balanced") would be a result the visitor never gave.
    let mut personality: Option<(String, String)> = None;
    if campaign.r#type == "personality" && score.is_none() {
        let answered = body
            .answers
            .as_ref()
            .filter(|a| a.as_object().map(|o| !o.is_empty()).unwrap_or(false));
        let Some(answers) = answered else {
            return Err(AppError::BadRequest(
                "Answer at least one question so we can work out your result.".to_string(),
            ));
        };
        let index = crate::mechanics::scoring::calculate_personality(answers);
        let (label, description) =
            crate::mechanics::scoring::personality_outcome(index, &campaign.config);
        score = Some(index);
        personality = Some((label, description));
    }

    let (mut outcome, mut tags) = determine_outcome(&campaign, score);

    // 5. Apply pity timer — may override outcome to force a win
    let (pity_triggered, pity_outcome, pity_tags) = crate::mechanics::pity_timer::apply_pity_timer(
        &state.db,
        &campaign.id,
        &contact_id,
        &campaign.config,
        &campaign.tag_namespace,
        &outcome,
        &tags,
    )
    .await?;
    if pity_triggered {
        outcome = pity_outcome;
        tags = pity_tags;
    }

    // A personality result IS the entry's outcome (and its tag): the visitor is not a winner or a
    // loser, they are one of four types. Applied after the pity timer on purpose — a personality
    // campaign can never be turned into "winner" by a stray pity config, because the label shown to
    // the visitor must be the label stored on the row and carried by the webhook.
    if let Some((label, _)) = personality.as_ref() {
        outcome = label.clone();
        tags = vec![format!("{}_{}", campaign.tag_namespace, label)];
    }

    // 5.5. Loyalty campaigns: tags are driven by campaign config (tag_namespace),
    // NOT hardcoded business-specific assumptions (no forced "Newsletter" tag).

    let tags_applied = tags.clone();

    // 6. Create entry
    let (user_agent, ip_address) = extract_source_headers(&headers);
    let fraud_ip = ip_address.clone();

    let answers_json = match (&personality, body.answers.clone()) {
        // The row (and therefore every webhook / CRM push built from it) carries the result the
        // visitor was shown, beside the answers it was derived from.
        (Some((label, description)), Some(raw)) => json!({
            "personality": label,
            "description": description,
            "type_index": score,
            "answers": raw,
        }),
        _ => body.answers.clone().unwrap_or_else(|| json!({})),
    };
    let entry_input = entries::CreateEntryInput {
        contact_id,
        campaign_id: campaign.id,
        answers: answers_json,
        score,
        outcome: Some(outcome.clone()),
        tags_applied: Some(tags_applied.clone()),
        utm_source: body.utm_source.clone(),
        utm_medium: body.utm_medium.clone(),
        utm_campaign: body.utm_campaign.clone(),
        referrer_url: body.referrer_url.clone(),
        page_url: body.page_url.clone(),
        user_agent,
        ip_address,
    };
    let entry_id = entries::create_entry(&state.db, &entry_input).await?;

    // Consent capture (kanban t_b88ec374; docs/04-integrations.md -> IncentiveSwift): entering a
    // contest is a `contest_loyalty` grant with the contest's exact wording. Marketing and a
    // newsletter are NOT covered by it — each is a separate, unticked-by-default box and its own
    // grant, and no box ticked means no event. Best-effort and off the request path.
    {
        let campaign_slug_for_consent = campaign.slug.clone();
        let st = state.clone();
        let email = body.contact.email.clone();
        let phone = body.contact.phone.clone();
        let page_url = body.page_url.clone();
        let boxes = crate::consent_capture::Boxes {
            marketing: body.consent.as_ref().and_then(|c| c.marketing) == Some(true),
            newsletter: body.consent.as_ref().and_then(|c| c.newsletter) == Some(true),
        };
        let form_id = body
            .consent
            .as_ref()
            .and_then(|c| c.form_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("play:{campaign_slug_for_consent}"));
        let account_id = campaign.account_id;
        let campaign_id = campaign.id;
        crate::db::spawn_service(async move {
            if let Err(e) = crate::consent_capture::record_entry_grants(
                &st,
                entry_id,
                account_id,
                campaign_id,
                email.as_deref(),
                phone.as_deref(),
                page_url.as_deref(),
                &form_id,
                boxes,
            )
            .await
            {
                tracing::warn!(error = %e, "consent capture for an entry failed");
            }
        });
    }

    // 7. Record daily spin count
    crate::mechanics::pity_timer::record_daily_spin(&state.db, &campaign.id, &contact_id).await?;

    // 7.5. Loyalty bridge — auto-enroll and award points if campaign is linked to a loyalty program
    if campaign.auto_enroll_loyalty {
        if let Some(program_id) = campaign.loyalty_program_id {
            let points = campaign.loyalty_points_per_play;
            // Use the loyalty checkin mechanics to process the loyalty enrollment
            let _ = crate::mechanics::loyalty_checkin::process_checkin_from_entry(
                &state,
                &program_id.to_string(),
                &contact_id.to_string(),
                &entry_id.to_string(),
                &body.campaign_slug,
                points,
            )
            .await;
            // Best-effort: don't fail the entry if loyalty checkin fails
        }
    }

    // 7.6. Lifecycle email trigger (stage 1 immediate + stage 3 scheduled 24h).
    // Industry-standard dedupe: once per campaign per email. Best-effort, non-blocking.
    if let Some(ref email) = body.contact.email {
        if !email.trim().is_empty() {
            let already = crate::lifecycle_emails::already_emailed(
                &state.db,
                campaign.account_id,
                email.trim(),
                &campaign.r#type,
            )
            .await;
            if !already {
                let state_clone = state.clone();
                let campaign_clone = campaign.clone();
                let answers_clone = body.answers.clone();
                let em = email.trim().to_string();
                let fname = body.contact.first_name.clone();
                let lname = body.contact.last_name.clone();
                let cid = contact_id;
                crate::db::spawn_service(async move {
                    // Both stages (immediate + the 24h row queued below) render from THIS
                    // var set, built from what the platform can actually answer for the
                    // entry — kanban t_375c8c40.
                    let vars = crate::lifecycle_emails::entry_email_vars(
                        &state_clone,
                        &campaign_clone,
                        cid,
                        entry_id,
                        score,
                        answers_clone.as_ref(),
                        fname.as_deref(),
                        lname.as_deref(),
                        &em,
                    )
                    .await;
                    crate::lifecycle_emails::trigger_entry_lifecycle(
                        &state_clone,
                        campaign_clone.account_id,
                        &em,
                        &campaign_clone.r#type,
                        &vars,
                    )
                    .await;
                });
            }
        }
    }

    // 7.8. CoreSwift external push (per-user connection + per-campaign list + field mapping).
    //      Best-effort: fire-and-forget — never fails the entry.
    {
        let state_clone = state.clone();
        let push_contact_id = contact_id;
        let push_campaign_id = campaign.id;
        let push_entry_id = entry_id;
        let push_tags: Vec<String> = tags_applied.iter().map(|t| t.to_string()).collect();
        crate::db::spawn_service(async move {
            crate::delivery::coreswift_external::push_entry_to_coreswift(
                &state_clone,
                &push_contact_id,
                &push_campaign_id,
                &push_entry_id,
                &push_tags,
            )
            .await;
        });
    }

    // 8. If winning outcome and auto-email configured, trigger prize email via n8n
    //    Do this BEFORE consuming contact fields in the delivery payload.
    let is_win = outcome == "winner" || outcome == "grand_prize";
    if is_win
        && campaign
            .config
            .get("email_prize")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    {
        let to_email = body.contact.email.as_deref().unwrap_or("");
        if !to_email.is_empty() {
            // Per-account SMTP + DB template (fallback template_type = winner)
            let template_type = format!("{}_winner", campaign.r#type);
            let vars = json!({
                "first_name": body.contact.first_name.as_deref().unwrap_or(""),
                "last_name": body.contact.last_name.as_deref().unwrap_or(""),
                "email": to_email,
                "phone": body.contact.phone.as_deref().unwrap_or(""),
                "campaign_name": campaign.name,
                "campaign_type": campaign.r#type,
                "prize_name": campaign.config.get("prize_name").and_then(|v| v.as_str()).unwrap_or(""),
                "entry_id": entry_id.to_string(),
            });
            let consent = crate::consent_check::gate(
                &state.db,
                &crate::consent_check::CheckRequest {
                    account_id: campaign.account_id,
                    channel: "email",
                    purpose: crate::consent_check::purpose_for_template(&template_type),
                    identifier_kind: "email",
                    identifier: to_email,
                    correlation_key: &format!("incentiveswift:entry:{entry_id}:prize:send"),
                    point: crate::consent_check::Point::Send,
                    template_type: Some(&template_type),
                    never_block: false,
                },
            )
            .await;
            if let Some(reason) = consent {
                tracing::info!("Prize email skipped: consent check withheld this send: {reason}");
            } else {
                // Try per-type template first, then generic "winner"
                let mut res = crate::delivery::sender::send_template_by_type(
                    &state.db,
                    campaign.account_id,
                    to_email,
                    &template_type,
                    &vars,
                )
                .await;
                if res.is_err() {
                    res = crate::delivery::sender::send_template_by_type(
                        &state.db,
                        campaign.account_id,
                        to_email,
                        "winner",
                        &vars,
                    )
                    .await;
                }
                if let Err(e) = res {
                    tracing::warn!("Prize email send failed: {e}");
                }
                // Best-effort: don't fail the entry if email fails
            }
        }
    }

    // 8.5. (removed) The legacy X-Internal-Key/tag-sync push lived here. There is now
    //      exactly ONE CoreSwift path: step 7.8 above (coreswift_external, per-tenant
    //      BYOK key -> hub /api/external/contacts), which already carries tags_applied.

    // 8.6. Execute output actions (webhook, CoreSwift sync, email, SMS)
    let oa_tags: Vec<String> = tags_applied.iter().map(|t| t.to_string()).collect();
    let oa_answers = body.answers.clone();
    let oa_utm_source = body.utm_source.clone();
    let oa_utm_medium = body.utm_medium.clone();
    let oa_utm_campaign = body.utm_campaign.clone();
    let oa_referrer_url = body.referrer_url.clone();
    let oa_page_url = body.page_url.clone();
    let first_name = body.contact.first_name.as_deref().unwrap_or("");
    let last_name = body.contact.last_name.as_deref().unwrap_or("");
    let email = body.contact.email.as_deref().unwrap_or("");
    let phone = body.contact.phone.as_deref().unwrap_or("");
    let website = body.contact.website.as_deref().unwrap_or("");
    let business_name = body.contact.business_name.as_deref().unwrap_or("");

    crate::db::spawn_service({
        let state = state.clone();
        let campaign_id = campaign.id;
        let campaign_name = campaign.name.clone();
        let campaign_slug = campaign.slug.clone();
        let campaign_type = campaign.r#type.clone();
        let campaign_config = campaign.config.clone();
        let contact_id = contact_id;
        let account_id = campaign.account_id;
        let outcome = outcome.clone();
        let tags = oa_tags.clone();
        let answers = oa_answers.clone();
        let utm_source = oa_utm_source.clone();
        let utm_medium = oa_utm_medium.clone();
        let utm_campaign = oa_utm_campaign.clone();
        let referrer_url = oa_referrer_url.clone();
        let page_url = oa_page_url.clone();
        let fn1 = first_name.to_string();
        let ln1 = last_name.to_string();
        let em1 = email.to_string();
        let ph1 = phone.to_string();
        let ws1 = website.to_string();
        let bn1 = business_name.to_string();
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
                &outcome,
                &tags,
                score.map(|s| s as f64),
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

    // 9. Build delivery payload from normalized Q&A
    let qa_pairs = if let Some(ref answers) = body.answers {
        extract_qa_from_jsonb(answers, &[])
    } else {
        vec![]
    };

    let payload = DeliveryPayload::build(
        ContactPayload {
            first_name: body.contact.first_name,
            last_name: body.contact.last_name,
            email: body.contact.email,
            phone: body.contact.phone,
            website: body.contact.website,
            business_name: body.contact.business_name,
        },
        crate::delivery::payload::CampaignPayload {
            name: campaign.name.clone(),
            campaign_type: campaign.r#type.clone(),
            tag_namespace: campaign.tag_namespace.clone(),
        },
        outcome.clone(),
        tags_applied,
        score,
        qa_pairs,
        entry_id.to_string(),
    );

    // 10. Execute DIRECT campaign integrations (webhook/Mailchimp/HubSpot/etc)
    //
    // BEST-EFFORT, which is the rule every step around this one already follows: the loyalty
    // checkin (7.5), the CoreSwift push (7.8) and the output actions (8.6) are fire-and-forget and
    // the referrals (11) log their own failure — all of them say the same thing in their comments,
    // that a step running AFTER the capture must never turn a valid entry into a 500. This one did
    // not: `entries::create_entry` returns at step 6, the row is COMMITTED, and the fatal `?` here
    // then answered the visitor `{"code":500,"error":"Internal server error"}` for a capture that
    // had already been written — while the quiz writer (handlers::quiz_handler), calling this same
    // function, has always logged a warning and returned the capture. So one broken integration
    // behaved differently by campaign type for identical configuration, and on the play page it
    // told the participant their submission failed when it had not.
    //
    // Measured live 2026-10-18 (before this change): a campaign whose `integrations` carried a
    // HubSpot key the provider rejects produced `ENTRY HTTP 500` with `ENTRY_ROWS_IN_DB 1`, and the
    // container logged `HubSpot API returned 401` then `classification=Status code: 500`.
    //
    // A failure is logged, never swallowed: the operator keeps the same visibility the quiz path
    // gives, and a webhook target still gets its own delivery_log row from `push_to_webhook`.
    if let Err(e) = dispatch_integrations(
        &state.http_client,
        &campaign.delivery_config,
        &payload,
        &state.db,
        &entry_id,
        &campaign.account_id,
    )
    .await
    {
        tracing::warn!("entry {entry_id}: direct campaign integrations failed: {e}");
    }

    // 11. Referrals (kanban t_ad98b6ab).
    //
    // This handler is the PRODUCER `campaign_referrals` never had, and the served play page is why
    // it is reachable — both directions land here:
    //   * a visitor who arrived with `?ref=<code>` credits the referrer of that code (the same
    //     crediting the earn link performs; a miss credits nobody and logs why);
    //   * every participant gets their OWN code and share link for this campaign, which the play
    //     page renders so the next participant can be brought in through it.
    //
    // Both are best-effort: the referral is a reward on top of the capture, so a referral write must
    // never turn a valid entry into a 500. A failure is logged, never swallowed silently.
    if let Some(ref_code) = body.referral_code.as_deref().filter(|c| !c.is_empty()) {
        if let Err(e) = crate::handlers::viral_handler::handle_referral_credit(
            &state,
            &campaign.id,
            Some(ref_code),
            &contact_id,
            "entry",
            // The friend's own IP + address: the fraud rules judge THESE, not the referrer's.
            // Cloned for the call only: both values were moved into the entry/delivery payload
            // above, and the fraud rules must still see what the visitor actually sent.
            fraud_ip.as_deref(),
            fraud_email.as_deref(),
        )
        .await
        {
            tracing::warn!("entry {entry_id}: referral credit for code {ref_code:?} failed: {e}");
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
                            "entry {entry_id}: could not build referral share payload for campaign {}: {e}",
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
                    "entry {entry_id}: could not mint a campaign referral code for campaign {}: {e}",
                    campaign.slug
                );
                (None, None, 0, 0, 0)
            }
        };

    // 12. Return result
    //
    // `score` is included (additively) because it is the RESULT of a formula-driven mechanic: the
    // served calculator page renders it as "your result", and it is the same number the lifecycle
    // mail carries, so the customer and the mail can never disagree (kanban t_0e99038b). It is
    // `null` when the campaign produced none.
    //
    // `referral_code` / `referral_link` are this participant's own campaign referral share link
    // (`{origin}/c/{slug}?ref={code}`), null only if minting failed — the play page renders them as
    // the "share this campaign" affordance (kanban t_ad98b6ab).
    Ok(Json(json!({
        "entry_id": entry_id,
        "contact_id": contact_id,
        "outcome": payload.outcome,
        "tags_applied": payload.tags_applied,
        "score": score,
        // The personality result, additively: the type the visitor was sorted into and the owner's
        // description of it. Both are null for every other campaign type, so no existing response
        // shape moves (kanban t_3292150a).
        "personality": personality.as_ref().map(|(label, _)| label.clone()),
        "personality_description": personality.as_ref().map(|(_, description)| description.clone()),
        "referral_code": referral_code,
        "referral_link": referral_link,
        // This participant's own three numbers (links opened / friends who joined / confirmed
        // referrals) for the play page's share box, in the same order the share box renders them.
        "referral_clicks": referral_clicks,
        "referral_signups": referral_signups,
        "referral_qualified": referral_qualified,
    })))
}

/// Dispatch to all DIRECT integrations configured in a campaign's delivery_config
/// (webhook, Mailchimp, HubSpot, ActiveCampaign, GoHighLevel, n8n). CoreSwift's
/// per-user/per-campaign push is handled separately in `create_entry` step 7.8.
///
/// NOTE: IncentiveSwift never routes outbound data through WorkflowSwift here —
/// WorkflowSwift only receives data that originates within WorkflowSwift itself.
pub(crate) async fn dispatch_integrations(
    client: &reqwest::Client,
    delivery_config: &serde_json::Value,
    payload: &DeliveryPayload,
    db: &sqlx::PgPool,
    entry_id: &Uuid,
    account_id: &Uuid,
) -> Result<(), AppError> {
    // LEGACY: also do any direct integrations specified in the campaign config
    // These are kept for backwards compat with existing campaigns
    if let Some(integrations) = delivery_config
        .get("integrations")
        .and_then(|v| v.as_array())
    {
        for integration in integrations {
            let int_type = integration
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let int_config = integration
                .get("config")
                .cloned()
                .unwrap_or_else(|| json!({}));

            match int_type {
                "core_swift" => {
                    // Handled by the per-user CoreSwift push in create_entry step 7.8
                    // (provider_keys + delivery_config.coreswift.list_id + field mapping).
                }
                "mailchimp" => {
                    let api_key = int_config
                        .get("api_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let server_prefix = int_config.get("server_prefix").and_then(|v| v.as_str());
                    let list_id = int_config
                        .get("list_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    crate::delivery::direct_api::mailchimp::push_to_mailchimp(
                        client,
                        db,
                        entry_id,
                        api_key,
                        server_prefix,
                        list_id,
                        payload,
                    )
                    .await?;
                }
                "webhook" => {
                    let url = int_config.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    if !url.is_empty() {
                        webhook::push_to_webhook(client, url, payload, db, entry_id, account_id)
                            .await?;
                    }
                }
                "hubspot" => {
                    let api_key = int_config
                        .get("api_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    crate::delivery::direct_api::hubspot::push_to_hubspot(client, api_key, payload)
                        .await?;
                }
                "activecampaign" => {
                    let api_key = int_config
                        .get("api_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    crate::delivery::direct_api::activecampaign::push_to_activecampaign(
                        client, api_key, payload,
                    )
                    .await?;
                }
                "gohighlevel" => {
                    let api_key = int_config
                        .get("api_key")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    crate::delivery::direct_api::gohighlevel::push_to_gohighlevel(
                        client, api_key, payload,
                    )
                    .await?;
                }
                "n8n" => {
                    let url = int_config.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    if !url.is_empty() {
                        webhook::push_to_webhook(client, url, payload, db, entry_id, account_id)
                            .await?;
                    }
                }
                _ => {
                    tracing::warn!("Unknown integration type: {}", int_type);
                }
            }
        }
    }

    // Fallback: legacy flat delivery_config pattern
    let delivery_method = delivery_config
        .get("_method")
        .and_then(|v| v.as_str())
        .unwrap_or("webhook");

    match delivery_method {
        "direct_api" => {
            let api_type = delivery_config
                .get("api_type")
                .and_then(|v| v.as_str())
                .unwrap_or("webhook");
            let api_key = delivery_config
                .get("api_key")
                .and_then(|v| v.as_str())
                .unwrap_or("");

            match api_type {
                "hubspot" => {
                    crate::delivery::direct_api::hubspot::push_to_hubspot(client, api_key, payload)
                        .await?;
                }
                "activecampaign" => {
                    crate::delivery::direct_api::activecampaign::push_to_activecampaign(
                        client, api_key, payload,
                    )
                    .await?;
                }
                "gohighlevel" => {
                    crate::delivery::direct_api::gohighlevel::push_to_gohighlevel(
                        client, api_key, payload,
                    )
                    .await?;
                }
                "mailchimp" => {
                    let server_prefix = delivery_config
                        .get("server_prefix")
                        .and_then(|v| v.as_str());
                    let list_id = delivery_config
                        .get("list_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    crate::delivery::direct_api::mailchimp::push_to_mailchimp(
                        client,
                        db,
                        entry_id,
                        api_key,
                        server_prefix,
                        list_id,
                        payload,
                    )
                    .await?;
                }
                _ => {
                    let url = delivery_config
                        .get("webhook_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if !url.is_empty() {
                        webhook::push_to_webhook(client, url, payload, db, entry_id, account_id)
                            .await?;
                    }
                }
            }
        }
        _ => {
            let url = delivery_config
                .get("webhook_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !url.is_empty() {
                webhook::push_to_webhook(client, url, payload, db, entry_id, account_id).await?;
            }
        }
    }

    Ok(())
}

/// Determine outcome and tags based on campaign config and score.
fn determine_outcome(
    campaign: &crate::db::campaigns::Campaign,
    score: Option<i32>,
) -> (String, Vec<String>) {
    let default_outcome = "entrant".to_string();
    let default_tags = vec![format!("{}_entrant", campaign.tag_namespace)];

    // If no score, return default
    let score = match score {
        Some(s) => s,
        None => return (default_outcome, default_tags),
    };

    // Try to get outcome tags from campaign config
    let tag_namespace = &campaign.tag_namespace;
    let outcome_tags = &campaign.outcome_tags;

    // Check for winner outcome
    if let Some(threshold) = outcome_tags
        .get("winner_threshold")
        .and_then(|v| v.as_i64())
    {
        if score >= threshold as i32 {
            let tag = outcome_tags
                .get("winner")
                .and_then(|v| v.as_str())
                .unwrap_or(&format!("{}_winner", tag_namespace))
                .to_string();
            return ("winner".to_string(), vec![tag]);
        }
    }

    if let Some(threshold) = outcome_tags
        .get("runner_up_threshold")
        .and_then(|v| v.as_i64())
    {
        if score >= threshold as i32 {
            let tag = outcome_tags
                .get("runner_up")
                .and_then(|v| v.as_str())
                .unwrap_or(&format!("{}_runner_up", tag_namespace))
                .to_string();
            return ("runner_up".to_string(), vec![tag]);
        }
    }

    // Default entrant
    (default_outcome, default_tags)
}

/// Extract Q&A pairs from JSONB answers for the delivery payload.
fn extract_qa_from_jsonb(
    answers: &Value,
    _questions: &[crate::db::questions_answers::QuestionAnswerPair],
) -> Vec<crate::delivery::payload::QuestionAnswerPair> {
    let mut pairs = vec![];

    if let Some(obj) = answers.as_object() {
        for (key, value) in obj {
            let question_text = key.clone();
            let answer_text = match value {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                Value::Array(arr) => arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => value.to_string(),
            };
            pairs.push(crate::delivery::payload::QuestionAnswerPair {
                question: question_text,
                answer: answer_text,
            });
        }
    }

    pairs
}

/// POST /api/v1/campaigns/test-webhook — fire a sample entry payload at the CALLER'S OWN campaign
/// webhook and report the delivery status.
///
/// SECURITY (kanban t_016c839c). This route used to be ANONYMOUS, POSTed to a CALLER-SUPPLIED URL
/// and returned up to 500 bytes of the target's response body — an outbound-request + read
/// primitive any unauthenticated caller could aim at 169.254.169.254, `127.0.0.1:8083` itself, the
/// docker network, n8n or the postgres port. It now:
///   * requires `AuthenticatedUser` (anon is 401),
///   * takes only a `campaign_id` and sends to that campaign's OWN `config.entry_webhook_url` —
///     the same field `delivery::entry_webhook::fire_entry_webhook` reads in production — resolved
///     from a campaign the caller's account owns (another tenant's campaign answers 404),
///   * passes the platform's outbound-webhook gate (`security::webhook_security`), which refuses
///     loopback/link-local/private addresses after DNS resolution and enforces the matching
///     integration target's domain allowlist and daily cap,
///   * follows no redirects (a validated host that 302s to 169.254.169.254 is not a delivery),
///   * returns the STATUS only, never the target's body.
pub async fn test_entry_webhook(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AppError> {
    let account_id = Uuid::parse_str(&user.account_id)
        .map_err(|_| AppError::Unauthorized("Authenticated account is not a uuid".to_string()))?;

    let campaign_id = body
        .get("campaign_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::BadRequest("campaign_id is required".to_string()))?;
    let campaign_id = Uuid::parse_str(campaign_id)
        .map_err(|_| AppError::BadRequest("campaign_id must be a uuid".to_string()))?;

    // Tenant scope: the caller may only test a campaign its own account owns, so another tenant's
    // campaign id is a 404 (never a delivery) and the destination can never be attacker-chosen.
    let campaign: Option<(String, String, Value)> = sqlx::query_as(
        "SELECT name, slug, COALESCE(config, '{}'::jsonb) FROM campaigns \
         WHERE id = $1 AND account_id = $2",
    )
    .bind(campaign_id)
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let Some((name, slug, config)) = campaign else {
        return Err(AppError::NotFound("Campaign not found".to_string()));
    };

    let webhook_url = config
        .get("entry_webhook_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::BadRequest(
                "This campaign has no entry_webhook_url in its config — set one in the campaign \
                 editor before testing"
                    .to_string(),
            )
        })?;

    // The platform's outbound-webhook gate: every delivery must pass it, and this route was the
    // one place that skipped it (kanban t_016c839c). A matching integration target also brings its
    // own allowlist and daily cap along — the shared helper does exactly that resolution, so the
    // production delivery paths and this route cannot drift apart (kanban t_52b93eb7).
    crate::security::webhook_security::gate_outbound_webhook(&state.db, &account_id, webhook_url)
        .await?;

    let contact = body.get("contact").cloned().unwrap_or_else(
        || json!({"first_name":"Test","last_name":"User","email":"test@example.com"}),
    );

    // No entry exists for a test, so `entry_id` is the nil UUID built at run time (it names no
    // row). The campaign block carries the REAL campaign being tested.
    let sample_id = Uuid::nil().to_string();
    let payload = json!({
        "event": "entry.created",
        "test": true,
        "entry_id": sample_id,
        "campaign": {
            "id": campaign_id.to_string(),
            "name": name,
            "slug": slug,
        },
        "contact": contact,
        "outcome": "winner",
        "tags": ["test"],
        "score": null,
        "answers": {"test_question": "test_answer"},
        "source": {
            "utm_source": "test",
            "utm_medium": null,
            "utm_campaign": null,
            "referrer_url": "https://test.com",
            "page_url": "https://test.com/campaign",
        },
        "timestamp": chrono::Utc::now().to_rfc3339(),
    });

    // Redirects are NOT followed: the gate validated this host, and a 30x would otherwise be a
    // free hop to an address the gate exists to refuse.
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("IncentiveSwift-EntryWebhook/1.0")
        .build()
        .map_err(|e| AppError::Internal(format!("http client: {}", e)))?;

    let result = client.post(webhook_url).json(&payload).send().await;

    match result {
        Ok(resp) => {
            let status = resp.status().as_u16();
            // The status only. The target's body is NOT echoed back to the caller.
            Ok(Json(json!({
                "success": (200..300).contains(&status),
                "status": status,
            })))
        }
        Err(e) => Ok(Json(json!({
            "success": false,
            "error": e.to_string().chars().take(200).collect::<String>(),
        }))),
    }
}

/// Query for the campaign entries read.
#[derive(Deserialize)]
pub struct CampaignEntriesQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// GET /api/v1/campaigns/{slug}/entries — the operator's reader for the entries their campaign
/// captured, entry-form answers included (kanban t_7cb597c4).
///
/// WHY THIS EXISTS. The card's gap: operators define per-campaign entry-form questions
/// (Campaigns -> Fields -> `campaign_custom_fields`), the public `/play/<slug>` renders them and the
/// answers land in `entries.answers._custom` — and nothing read them back. The only entries reader in
/// the app was `get_entries_for_contact`, a participant's own history, so the person who wrote the
/// question could not see a single answer to it. A write with no reader is a defect, not a feature.
///
/// SCOPING. `campaign_for_caller` resolves the slug against the CALLER's own account (operators may
/// read any campaign; a tenant reads only its own), so a slug that belongs to another account answers
/// 404 exactly like a slug that does not exist. The returned rows are that campaign's entries only —
/// the query is keyed on the resolved `campaign.id`, never on a caller-supplied id.
///
/// SHAPE. `entries[]` carries the participant's name/address/phone/business (the entry stores
/// `contact_id` alone), the whole `answers` document, score/outcome, delivery state and the UTM
/// source. `fields[]` carries the field definitions IN FORM ORDER, so the screen can label the values
/// (`{"key":"company_size","label":"Company size","type":"select"}`) instead of showing raw keys.
/// `answered` counts the entries that actually carry an `_custom` document — the operator's real
/// question ("did people answer the question I added?") answers with two numbers.
pub async fn list_campaign_entries(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(slug): Path<String>,
    Query(query): Query<CampaignEntriesQuery>,
) -> Result<Json<Value>, AppError> {
    let campaign = campaign_for_caller(&state, &slug, &user).await?;

    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let offset = query.offset.unwrap_or(0).max(0);

    let rows = entries::list_entries_for_campaign(&state.db, &campaign.id, limit, offset).await?;
    let fields = entries::list_entry_fields_for_campaign(&state.db, &campaign.id).await?;
    let total = entries::count_entries_for_campaign(&state.db, &campaign.id).await?;
    let answered = entries::count_entries_with_custom_answers(&state.db, &campaign.id).await?;

    Ok(Json(json!({
        "campaign": { "id": campaign.id, "slug": campaign.slug, "name": campaign.name },
        "fields": fields,
        "entries": rows,
        "total": total,
        "answered": answered,
        "limit": limit,
        "offset": offset,
    })))
}
