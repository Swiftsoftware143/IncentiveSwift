//! Consent capture for contest entries (docs/04-integrations.md -> IncentiveSwift; kanban t_b88ec374).
//!
//! Entering a contest is a `contest_loyalty` grant with the contest's exact wording. It does not
//! cover marketing or a newsletter: those are separate, unticked-by-default boxes and each ticked
//! box is its own grant. The wording and its version live in the database (`admin_settings`) —
//! there is no copy in this file. Evidence is written onto the entry row, then reported to the
//! shared consent service (`POST {CONSENT_API_URL}/v1/consent-events`).

/// A consent statement's exact words and the version they were published under. Always read from
/// the database — never constructed from a literal in this file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wording {
    pub version: String,
    pub text: String,
}

impl Wording {
    /// Both fields must be non-empty after `trim()`, and within the widths the consent service
    /// accepts. A row that fails either check is treated as absent rather than patched.
    pub fn from_value(v: &serde_json::Value) -> Option<Self> {
        let version = v.get("version")?.as_str()?.trim().to_string();
        let text = v.get("text")?.as_str()?.trim().to_string();
        if version.is_empty() || text.is_empty() {
            return None;
        }
        if version.chars().count() > 100 || text.chars().count() > 8000 {
            return None;
        }
        Some(Wording { version, text })
    }
}

pub const KEY_CONTEST: &str = "consent_wording_contest_loyalty";
pub const KEY_MARKETING: &str = "consent_wording_marketing";
pub const KEY_NEWSLETTER: &str = "consent_wording_newsletter";
pub const TENANT_SETTING_KEY: &str = "consent_layer";

/// Read one wording row. Never a built-in default: a missing or unusable row reads as `None`.
pub async fn wording(
    pool: &sqlx::PgPool,
    key: &str,
) -> Result<Option<Wording>, crate::error::AppError> {
    let value = sqlx::query_scalar::<_, serde_json::Value>(
        "SELECT value FROM admin_settings WHERE key = $1",
    )
    .bind(key)
    .fetch_optional(pool)
    .await?;
    Ok(value.and_then(|v| Wording::from_value(&v)))
}

/// The wording the play page shows before a contest entry is submitted — only the rows that
/// actually exist.
pub async fn play_copy(pool: &sqlx::PgPool) -> Result<serde_json::Value, crate::error::AppError> {
    let mut out = serde_json::Map::new();
    if let Some(w) = wording(pool, KEY_CONTEST).await? {
        out.insert(
            "contest_loyalty".to_string(),
            serde_json::json!({"version": w.version, "text": w.text}),
        );
    }
    if let Some(w) = wording(pool, KEY_MARKETING).await? {
        out.insert(
            "marketing".to_string(),
            serde_json::json!({"version": w.version, "text": w.text}),
        );
    }
    if let Some(w) = wording(pool, KEY_NEWSLETTER).await? {
        out.insert(
            "newsletter".to_string(),
            serde_json::json!({"version": w.version, "text": w.text}),
        );
    }
    Ok(serde_json::Value::Object(out))
}

/// Which of the two unticked-by-default boxes a person checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Boxes {
    pub marketing: bool,
    pub newsletter: bool,
}

/// One planned consent grant: a purpose, a channel, and the exact wording it was granted under.
pub struct Grant {
    pub purpose: &'static str,
    pub channel: &'static str,
    pub identifier_kind: &'static str,
    pub identifier: String,
    pub wording: Wording,
}

/// Plan the grants an entry's identifiers and ticked boxes produce. Order: contest email, contest
/// phone, marketing, newsletter. `marketing`/`newsletter` only produce a grant when Some AND an
/// email is present — there is no SMS marketing/newsletter grant.
pub fn plan_grants(
    email: Option<&str>,
    phone: Option<&str>,
    contest: &Wording,
    marketing: Option<&Wording>,
    newsletter: Option<&Wording>,
) -> Vec<Grant> {
    let email = email.map(str::trim).filter(|s| !s.is_empty());
    let phone = phone.map(str::trim).filter(|s| !s.is_empty());

    let mut grants = Vec::new();
    if let Some(email) = email {
        grants.push(Grant {
            purpose: "contest_loyalty",
            channel: "email",
            identifier_kind: "email",
            identifier: email.to_string(),
            wording: contest.clone(),
        });
    }
    if let Some(phone) = phone {
        grants.push(Grant {
            purpose: "contest_loyalty",
            channel: "sms",
            identifier_kind: "phone",
            identifier: phone.to_string(),
            wording: contest.clone(),
        });
    }
    if let (Some(w), Some(email)) = (marketing, email) {
        grants.push(Grant {
            purpose: "marketing",
            channel: "email",
            identifier_kind: "email",
            identifier: email.to_string(),
            wording: w.clone(),
        });
    }
    if let (Some(w), Some(email)) = (newsletter, email) {
        grants.push(Grant {
            purpose: "newsletter",
            channel: "email",
            identifier_kind: "email",
            identifier: email.to_string(),
            wording: w.clone(),
        });
    }
    grants
}

/// Build one `POST /v1/consent-events` body for the shared consent service.
pub fn build_event_json(
    entry_id: uuid::Uuid,
    campaign_id: uuid::Uuid,
    grant: &Grant,
    page_url: Option<&str>,
    form_id: &str,
    captured_at: chrono::DateTime<chrono::Utc>,
) -> serde_json::Value {
    let mut source = serde_json::json!({
        "system": "incentiveswift",
        "record_id": entry_id.to_string(),
        "context": {"form_id": form_id, "campaign_id": campaign_id.to_string()},
    });
    if let Some(url) = page_url.map(str::trim) {
        if url.starts_with("http://") || url.starts_with("https://") {
            if let Some(obj) = source.as_object_mut() {
                obj.insert("url".to_string(), serde_json::json!(url));
            }
        }
    }

    serde_json::json!({
        "subject": {"identifier": {"kind": grant.identifier_kind, "value": grant.identifier}},
        "event": {
            "action": "granted",
            "channel": grant.channel,
            "purpose": grant.purpose,
            "basis": "form_submission",
            "source": source,
            "wording": {"version": grant.wording.version, "text": grant.wording.text},
            "captured_at": captured_at,
            "actor": {"kind": "person", "reference": format!("incentiveswift:entry:{entry_id}")},
            "evidence": {
                "reference": format!("incentiveswift:entry:{entry_id}"),
                "payload": {"checkbox": "checked_by_person"}
            },
            "idempotency_key": format!("{entry_id}:{}:{}", grant.channel, grant.purpose),
        }
    })
}

/// The shared consent service's base URL, trimmed with any trailing slash removed. `None` when
/// `CONSENT_API_URL` is unset or empty.
pub fn service_url() -> Option<String> {
    let raw = std::env::var("CONSENT_API_URL").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.trim_end_matches('/').to_string())
    }
}

/// The account's bearer credential for the shared consent service, opened from
/// `tenant_settings`. `None` when absent, empty, or unreadable.
pub async fn credential(pool: &sqlx::PgPool, account_id: uuid::Uuid) -> Option<String> {
    let value = match sqlx::query_scalar::<_, serde_json::Value>(
        "SELECT value FROM tenant_settings WHERE tenant_id = $1 AND key = $2",
    )
    .bind(account_id)
    .bind(TENANT_SETTING_KEY)
    .fetch_optional(pool)
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(%account_id, "consent credential lookup failed: {e}");
            return None;
        }
    };

    let stored = value?
        .get("token")
        .and_then(|t| t.as_str())
        .map(str::to_string)?;
    let opened = crate::secret_box::open(account_id, &stored);
    let trimmed = opened.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Write the outcome of sending (or attempting to send) an entry's planned grants onto the row.
async fn record_sync_outcome(
    db: &sqlx::PgPool,
    entry_id: uuid::Uuid,
    contest_event_id: Option<uuid::Uuid>,
    marketing_event_id: Option<uuid::Uuid>,
    newsletter_event_id: Option<uuid::Uuid>,
    sync_state: &str,
    sync_error: Option<String>,
) {
    let result = sqlx::query(
        "UPDATE entries SET consent_contest_event_id = $2, consent_marketing_event_id = $3, \
         consent_newsletter_event_id = $4, consent_sync_state = $5, consent_sync_error = $6 \
         WHERE id = $1",
    )
    .bind(entry_id)
    .bind(contest_event_id)
    .bind(marketing_event_id)
    .bind(newsletter_event_id)
    .bind(sync_state)
    .bind(sync_error)
    .execute(db)
    .await;
    if let Err(e) = result {
        tracing::warn!(%entry_id, "consent capture: failed to record sync outcome: {e}");
    }
}

/// Record an entry's consent evidence, then best-effort report it to the shared consent service.
///
/// No grant without the contest's exact wording, and no wording invented: a missing
/// `consent_wording_contest_loyalty` row means no grant is planned or sent. Evidence is written on
/// the entry BEFORE the network call, so a reporting failure never loses what was captured — it
/// only leaves `consent_sync_state = 'failed'` for the retry path to pick up.
pub async fn record_entry_grants(
    state: &crate::state::AppState,
    entry_id: uuid::Uuid,
    account_id: uuid::Uuid,
    campaign_id: uuid::Uuid,
    email: Option<&str>,
    phone: Option<&str>,
    page_url: Option<&str>,
    form_id: &str,
    boxes: Boxes,
) -> Result<(), crate::error::AppError> {
    let Some(contest) = wording(&state.db, KEY_CONTEST).await? else {
        tracing::warn!(
            %entry_id,
            "consent capture: no contest wording configured (consent_wording_contest_loyalty); \
             no grant recorded"
        );
        return Ok(());
    };

    let marketing = if boxes.marketing {
        wording(&state.db, KEY_MARKETING).await?
    } else {
        None
    };
    let newsletter = if boxes.newsletter {
        wording(&state.db, KEY_NEWSLETTER).await?
    } else {
        None
    };

    let captured_at = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
        "SELECT created_at FROM entries WHERE id = $1",
    )
    .bind(entry_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| {
        crate::error::AppError::NotFound("entry not found for consent capture".to_string())
    })?;

    sqlx::query(
        "UPDATE entries SET consent_form_id = $2, consent_contest_wording = $3, \
         consent_contest_wording_version = $4, consent_marketing_wording = $5, \
         consent_marketing_wording_version = $6, consent_newsletter_wording = $7, \
         consent_newsletter_wording_version = $8, consent_captured_at = NOW(), \
         consent_sync_state = 'pending', consent_sync_error = NULL WHERE id = $1",
    )
    .bind(entry_id)
    .bind(form_id)
    .bind(&contest.text)
    .bind(&contest.version)
    .bind(marketing.as_ref().map(|w| w.text.as_str()))
    .bind(marketing.as_ref().map(|w| w.version.as_str()))
    .bind(newsletter.as_ref().map(|w| w.text.as_str()))
    .bind(newsletter.as_ref().map(|w| w.version.as_str()))
    .execute(&state.db)
    .await?;

    let grants = plan_grants(
        email,
        phone,
        &contest,
        marketing.as_ref(),
        newsletter.as_ref(),
    );

    let (Some(base), Some(token)) = (service_url(), credential(&state.db, account_id).await) else {
        // Evidence already sits on the row with consent_sync_state = 'pending'; nothing is sent.
        return Ok(());
    };

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(%entry_id, "consent capture: failed to build http client: {e}");
            let sync_state = if grants.is_empty() { "sent" } else { "failed" };
            let sync_error = if grants.is_empty() {
                None
            } else {
                Some(format!("http client: {e}"))
            };
            record_sync_outcome(
                &state.db, entry_id, None, None, None, sync_state, sync_error,
            )
            .await;
            return Ok(());
        }
    };

    if !grants.is_empty() {
        let mut seen_kinds = Vec::new();
        let mut identifiers = Vec::new();
        for grant in &grants {
            if seen_kinds.contains(&grant.identifier_kind) {
                continue;
            }
            seen_kinds.push(grant.identifier_kind);
            identifiers.push(
                serde_json::json!({"kind": grant.identifier_kind, "value": grant.identifier}),
            );
        }

        let resolve_body = serde_json::json!({
            "identifiers": identifiers,
            "source_record_id": entry_id.to_string(),
            "create_if_missing": true,
        });
        let resolve_url = format!("{base}/v1/identities/resolve");
        let resolve_error = match client
            .post(&resolve_url)
            .bearer_auth(&token)
            .json(&resolve_body)
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                let has_identity_id = status.as_u16() == 200
                    && serde_json::from_str::<serde_json::Value>(&text)
                        .ok()
                        .and_then(|v| {
                            v.get("identity_id")
                                .and_then(|i| i.as_str())
                                .map(str::to_string)
                        })
                        .is_some();
                if has_identity_id {
                    None
                } else {
                    let snippet: String = text.chars().take(200).collect();
                    Some(format!("resolve {status}: {snippet}"))
                }
            }
            Err(e) => {
                let snippet: String = e.to_string().chars().take(200).collect();
                Some(format!("resolve failed: {snippet}"))
            }
        };

        if let Some(err) = resolve_error {
            record_sync_outcome(&state.db, entry_id, None, None, None, "failed", Some(err)).await;
            return Ok(());
        }
    }

    let mut contest_event_id = None;
    let mut marketing_event_id = None;
    let mut newsletter_event_id = None;
    let mut last_error: Option<String> = None;
    let mut all_accepted = true;

    for grant in &grants {
        let body = build_event_json(entry_id, campaign_id, grant, page_url, form_id, captured_at);
        let url = format!("{base}/v1/consent-events");
        let accepted_id = match client
            .post(&url)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                if status.as_u16() == 200 || status.as_u16() == 201 {
                    let parsed = serde_json::from_str::<serde_json::Value>(&text)
                        .ok()
                        .and_then(|v| {
                            v.get("event_id")
                                .and_then(|e| e.as_str())
                                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                        });
                    if parsed.is_none() {
                        let snippet: String = text.chars().take(200).collect();
                        last_error = Some(format!("{status}: {snippet}"));
                    }
                    parsed
                } else {
                    let snippet: String = text.chars().take(200).collect();
                    last_error = Some(format!("{status}: {snippet}"));
                    None
                }
            }
            Err(e) => {
                last_error = Some(format!("request failed: {e}"));
                None
            }
        };

        match accepted_id {
            Some(id) => match grant.purpose {
                "contest_loyalty" => contest_event_id = Some(id),
                "marketing" => marketing_event_id = Some(id),
                "newsletter" => newsletter_event_id = Some(id),
                _ => {}
            },
            None => all_accepted = false,
        }
    }

    let sync_state = if all_accepted { "sent" } else { "failed" };
    record_sync_outcome(
        &state.db,
        entry_id,
        contest_event_id,
        marketing_event_id,
        newsletter_event_id,
        sync_state,
        last_error,
    )
    .await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wording_of(version: &str, text: &str) -> Wording {
        Wording {
            version: version.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn from_value_rejects_missing_or_blank_fields() {
        assert!(Wording::from_value(&serde_json::json!({"text": "hello"})).is_none());
        assert!(Wording::from_value(&serde_json::json!({"version": "1"})).is_none());
        assert!(
            Wording::from_value(&serde_json::json!({"version": "  ", "text": "hello"})).is_none()
        );
        assert!(Wording::from_value(&serde_json::json!({"version": "1", "text": "   "})).is_none());
        assert!(
            Wording::from_value(&serde_json::json!({"version": "1", "text": "hello"})).is_some()
        );
    }

    #[test]
    fn plan_grants_email_only_with_no_boxes_ticked() {
        let contest = wording_of("v1", "I agree to enter");
        let grants = plan_grants(Some("a@b.com"), None, &contest, None, None);
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].purpose, "contest_loyalty");
        assert_eq!(grants[0].channel, "email");
        assert_eq!(grants[0].identifier, "a@b.com");
    }

    #[test]
    fn plan_grants_email_with_marketing_and_newsletter() {
        let contest = wording_of("v1", "I agree to enter");
        let marketing = wording_of("m1", "marketing text");
        let newsletter = wording_of("n1", "newsletter text");
        let grants = plan_grants(
            Some("a@b.com"),
            None,
            &contest,
            Some(&marketing),
            Some(&newsletter),
        );
        assert_eq!(grants.len(), 3);
        assert_eq!(grants[0].purpose, "contest_loyalty");
        assert_eq!(grants[0].channel, "email");
        assert_eq!(grants[1].purpose, "marketing");
        assert_eq!(grants[1].channel, "email");
        assert_eq!(grants[2].purpose, "newsletter");
        assert_eq!(grants[2].channel, "email");
    }

    #[test]
    fn plan_grants_phone_only_ignores_marketing_and_newsletter() {
        let contest = wording_of("v1", "I agree to enter");
        let marketing = wording_of("m1", "marketing text");
        let newsletter = wording_of("n1", "newsletter text");
        let grants = plan_grants(
            None,
            Some("+15551234567"),
            &contest,
            Some(&marketing),
            Some(&newsletter),
        );
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].purpose, "contest_loyalty");
        assert_eq!(grants[0].channel, "sms");
        assert_eq!(grants[0].identifier_kind, "phone");
    }

    #[test]
    fn build_event_json_carries_purpose_channel_wording_and_idempotency_key() {
        let entry_id = uuid::Uuid::new_v4();
        let campaign_id = uuid::Uuid::new_v4();
        let grant = Grant {
            purpose: "marketing",
            channel: "email",
            identifier_kind: "email",
            identifier: "a@b.com".to_string(),
            wording: wording_of("m1", "marketing text"),
        };
        let captured_at = chrono::DateTime::parse_from_rfc3339("2027-01-01T00:00:00Z")
            .expect("valid fixed timestamp")
            .with_timezone(&chrono::Utc);

        let with_url = build_event_json(
            entry_id,
            campaign_id,
            &grant,
            Some("https://example.com/play"),
            "form1",
            captured_at,
        );
        assert_eq!(with_url["event"]["purpose"], "marketing");
        assert_eq!(with_url["event"]["channel"], "email");
        assert_eq!(with_url["event"]["wording"]["version"], "m1");
        assert_eq!(with_url["event"]["wording"]["text"], "marketing text");
        assert_eq!(
            with_url["event"]["idempotency_key"],
            format!("{entry_id}:email:marketing")
        );
        assert_eq!(
            with_url["event"]["source"]["url"],
            "https://example.com/play"
        );

        let no_url = build_event_json(entry_id, campaign_id, &grant, None, "form1", captured_at);
        assert!(no_url["event"]["source"].get("url").is_none());

        let bad_scheme = build_event_json(
            entry_id,
            campaign_id,
            &grant,
            Some("ftp://example.com"),
            "form1",
            captured_at,
        );
        assert!(bad_scheme["event"]["source"].get("url").is_none());
    }
}
