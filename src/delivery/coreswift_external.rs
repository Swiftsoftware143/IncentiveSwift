//! CoreSwift external push — per-user (personal API key) delivery of captured
//! lead data points from IncentiveSwift into CoreSwift CRM.
//!
//! Replaces the old hardcoded `coreswift_push.rs` anti-pattern (hardcoded tenant
//! UUID + global X-Internal-Key). Uses the per-account personal API key (stored in
//! `provider_keys` with provider="coreswift") and pushes to CoreSwift's
//! `/api/external/contacts` endpoint.
//!
//! Field mapping is per-campaign via question `crm_field`:
//!   - crm_field set to a name  -> map that question's answer to that CoreSwift field
//!   - crm_field = null/empty   -> auto: use question_text as the field name
//!   - crm_field = "__ignore__" -> skip this question (don't push)

use crate::state::AppState;
use serde_json::{json, Map, Value};
use uuid::Uuid;

/// Fleet default when neither the tenant nor the catalogue carries a base URL.
pub const DEFAULT_CORESWIFT_URL: &str = "https://coreswiftcrm.com";

/// Fleet-wide CoreSwift base URL from `integration_provider_presets` (seeded by
/// migration). Step 2 of the documented resolution order — never env-only.
async fn preset_base_url_from(db: &sqlx::PgPool) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT base_url FROM integration_provider_presets
         WHERE key = 'coreswift' AND base_url IS NOT NULL AND base_url <> ''",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}

/// Why a CoreSwift connection could not be handed to a caller.
#[derive(Debug)]
pub enum ConnError {
    /// No active row with a usable credential.
    NotConnected,
    /// The endpoint the row resolves to is not the platform preset for `coreswift` and is
    /// internal — refused by `security::webhook_security::gate_provider_endpoint`
    /// (kanban t_f3c75b2a). The reason is the gate's own message.
    Refused(String),
}

/// Resolve the account's CoreSwift connection (personal API key + base URL) from
/// provider_keys. `Err(ConnError::NotConnected)` when not connected, `Err(ConnError::Refused)`
/// when the resolved endpoint is refused by the provider-endpoint gate.
///
/// Base URL resolution order (standard §Hub contract):
///   1. `provider_keys.base_url` (tenant override)
///   2. `integration_provider_presets.base_url` where key='coreswift'
///   3. app config fallback
///   4. constant default `https://coreswiftcrm.com`
///
/// STEP 5, and the reason this is the only resolution site: the endpoint is caller-settable (the
/// tenant's own `POST /api/v1/provider-keys` writes it), so it passes the provider-endpoint gate
/// before it is ever contacted. The platform preset value itself (the first-party CoreSwift
/// bridge) is admitted by the gate's carve-out.
pub async fn resolve_coreswift_connection(
    state: &AppState,
    account_id: &Uuid,
) -> Result<(String, String), ConnError> {
    resolve_coreswift_connection_parts(&state.db, &state.config, account_id).await
}

/// The same resolution, from its three inputs — so a caller that has a pool but not a full
/// `AppState` (the MCP door) still resolves through the ONE site, never a second copy.
pub async fn resolve_coreswift_connection_parts(
    db: &sqlx::PgPool,
    config: &std::sync::Arc<crate::config::AppConfig>,
    account_id: &Uuid,
) -> Result<(String, String), ConnError> {
    let row = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT api_key, base_url FROM provider_keys
         WHERE account_id = $1 AND provider = 'coreswift' AND is_active = true",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .ok_or(ConnError::NotConnected)?;

    // Stored as ciphertext at rest: unwind before the key is used as a credential.
    let api_key = crate::security::provider_key_crypto::decrypt_from_storage(db, row.0.trim())
        .await
        .map_err(|_| ConnError::NotConnected)?;
    if api_key.trim().is_empty() {
        return Err(ConnError::NotConnected);
    }

    let tenant_override = row.1.filter(|u| !u.trim().is_empty());
    let base_url = match tenant_override {
        Some(u) => u,
        None => match preset_base_url_from(db).await {
            Some(u) => u,
            None => {
                let cfg = config.coreswift_url.trim().to_string();
                if cfg.is_empty() {
                    DEFAULT_CORESWIFT_URL.to_string()
                } else {
                    cfg
                }
            }
        },
    }
    .trim_end_matches('/')
    .to_string();

    if let Err(reason) =
        crate::security::webhook_security::gate_provider_endpoint(db, "coreswift", &base_url).await
    {
        tracing::warn!(
            "CoreSwift endpoint '{}' refused by the provider-endpoint gate: {}",
            base_url,
            reason
        );
        return Err(ConnError::Refused(reason));
    }

    Ok((api_key, base_url))
}

/// The delivery path's view of the resolution above: `None` when the account is not connected
/// OR the endpoint was refused. A refusal is logged with its reason inside
/// `resolve_coreswift_connection`, so a blocked push is never silent. Route handlers that must
/// surface WHICH of the two happened use `resolve_coreswift_connection` directly.
pub async fn get_coreswift_connection(
    state: &AppState,
    account_id: &Uuid,
) -> Option<(String, String)> {
    resolve_coreswift_connection(state, account_id).await.ok()
}

/// THE shared inbound helper — every capture path and the manual push endpoint
/// goes through this. Quietly does nothing when the tenant is not connected;
/// logs real failures. Never fails the caller.
pub async fn push_lead_to_coreswift(
    state: &AppState,
    account_id: &Uuid,
    contact_id: &Uuid,
    tags: &[String],
    list_id: Option<String>,
    fields: Value,
    context_label: &str,
) -> bool {
    do_push(
        state,
        account_id,
        contact_id,
        tags,
        list_id,
        fields,
        context_label,
    )
    .await
}

/// Fetch the campaign's per-campaign CoreSwift list id from delivery_config jsonb.
pub async fn get_campaign_coreswift_list(state: &AppState, campaign_id: &Uuid) -> Option<String> {
    let cfg: Value = sqlx::query_scalar::<_, Value>(
        "SELECT delivery_config FROM campaigns WHERE id = $1 AND delivery_config IS NOT NULL",
    )
    .bind(campaign_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()?;

    cfg.get("coreswift")
        .and_then(|c| c.get("list_id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Find the campaign id linked to an IQS funnel via campaigns.iqs_funnel_id.
///
/// DETERMINISTIC on purpose (kanban t_6c8d8e40). This used to be
/// `SELECT id ... WHERE iqs_funnel_id = $1 LIMIT 1` with no ORDER BY, and the card that filed this
/// one measured what that costs: two campaigns were left gated to one funnel (see
/// `handlers::campaigns::resolve_iqs_gate` — the write path now refuses a second attachment), and
/// the `LIMIT 1` picked one of them arbitrarily, which is to say the submission was pushed to an
/// arbitrary campaign's CoreSwift `list_id`.
///
/// Order: newest campaign first, id as the tie-break, so the same data always resolves the same way.
/// More than one match can now only be legacy data (the write refuses it and
/// `campaigns_iqs_funnel_id_uidx` backstops that), so the duplicate is logged loudly instead of
/// being silently absorbed.
pub async fn find_campaign_by_iqs_funnel(state: &AppState, funnel_id: &Uuid) -> Option<Uuid> {
    let ids = match sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM campaigns WHERE iqs_funnel_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(funnel_id.to_string())
    .fetch_all(&state.db)
    .await
    {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!(
                error = %e,
                funnel = %funnel_id,
                "IQS funnel -> campaign lookup failed; no CoreSwift list id will be resolved"
            );
            return None;
        }
    };

    if ids.len() > 1 {
        tracing::warn!(
            funnel = %funnel_id,
            gated_campaigns = ids.len(),
            "IQS funnel is gated by more than one campaign (legacy data): resolving to the most \
             recent one. The campaign write path refuses a second attachment"
        );
    }

    ids.into_iter().next()
}

/// Core push: contact + fields + tags + list -> POST /api/external/contacts.
///
/// Shared by the regular-entry path and the IQS path. Never fails the caller.
async fn do_push(
    state: &AppState,
    account_id: &Uuid,
    contact_id: &Uuid,
    tags: &[String],
    list_id: Option<String>,
    fields: Value,
    context_label: &str,
) -> bool {
    let (api_key, base_url) = match get_coreswift_connection(state, account_id).await {
        Some(c) => c,
        None => {
            tracing::debug!(
                "CoreSwift external push: account {account_id} not connected, skipping"
            );
            return false;
        }
    };

    // `contacts.first_name` / `last_name` are NULLABLE (a contact captured by email or
    // phone alone has no name). Every tuple element is decoded as `Option`: a NULL is data,
    // not a decode failure. With a non-Option element the WHOLE tuple becomes undecodable,
    // so the CoreSwift push was abandoned for 89 live contacts while the log blamed
    // "contact not found" — a lie, since the row existed and was never fetched.
    let contact = sqlx::query_as::<
        _,
        (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >(
        // Only push a contact this account actually owns (contact_tenants, kanban t_369cb159):
        // the push leaves the building to a third party, so a foreign row must not ride along.
        "SELECT first_name, last_name, email, phone, business_name FROM contacts \
         WHERE id = $1 \
           AND EXISTS (SELECT 1 FROM contact_tenants ct \
                       WHERE ct.contact_id = contacts.id AND ct.account_id = $2)",
    )
    .bind(contact_id)
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| {
        tracing::warn!("CoreSwift external push: contact lookup failed for {contact_id}: {e}");
    })
    .ok()
    .flatten();

    let (first_name, last_name, email, phone, business_name) = match contact {
        Some(c) => c,
        None => {
            tracing::warn!("CoreSwift external push: contact {} not found", contact_id);
            return false;
        }
    };

    // Harness residue never reaches the hub (see the `test-mail-hygiene` skill): a probe, canary or
    // test-run address is not a person, and the contact it creates in the operator's CRM outlives
    // the probe row that produced it. Measured 2026-10-20 on this app: pushing a
    // `probe-...@example.invalid` contact answered `pushed: true` and POSTed it to
    // `/api/external/contacts`, exactly the residue FunnelSwift and ADASwift already refuse.
    // The predicate is the app's own reserved-domain rule (the same one the mail seam uses), so a
    // routable-but-typo'd address is still pushed: this refuses only what provably is not a person.
    if let Some(addr) = email.as_deref() {
        if crate::security::email_addr::is_reserved_address(addr) {
            tracing::info!(
                "CoreSwift external push skipped: {addr} is a reserved test address (harness residue stays out of the hub, {context_label})"
            );
            return false;
        }
    }

    let mut body = Map::new();
    // Send only the name parts we actually hold. CoreSwift accepts a contact with no name
    // when an email or phone is present (its own contract) and preserves an existing name on
    // update (COALESCE(NULLIF($,''), name)); inventing an empty string here would be the
    // silent-default defect this fix removes.
    match (&first_name, &last_name) {
        (None, None) => tracing::warn!(
            "CoreSwift external push: contact {contact_id} has no first or last name (NULLABLE contacts columns) — pushing identity-less ({context_label})"
        ),
        _ => tracing::debug!(
            "CoreSwift external push: contact {contact_id} names first={first_name:?} last={last_name:?} ({context_label})"
        ),
    }
    if let Some(f) = &first_name {
        body.insert("first_name".into(), json!(f));
    }
    if let Some(l) = &last_name {
        body.insert("last_name".into(), json!(l));
    }
    if let Some(e) = email {
        body.insert("email".into(), json!(e));
    }
    if let Some(p) = phone {
        body.insert("phone".into(), json!(p));
    }
    if let Some(b) = business_name {
        body.insert("company".into(), json!(b));
    }
    body.insert("source".into(), json!("incentiveswift"));
    body.insert("source_app".into(), json!("incentiveswift"));
    if let Some(lid) = &list_id {
        body.insert("list_id".into(), json!(lid));
    }
    if !tags.is_empty() {
        body.insert("tags".into(), json!(tags));
    }
    body.insert("fields".into(), fields);

    // A manual/legacy push applies the SAME workspace settings as an automatic capture (kanban
    // t_25b9a7b8): one workspace, one lead, one mapping — the field mapping must not be a property
    // of one door only. A list the caller named already sits in this body, so it wins; the settings
    // only fill the gap and merge the workspace's tags + mapping.
    let settings = load_sync_settings(&state.db, *account_id).await;
    let mut body_value = Value::Object(body);
    if let Some(list) = &settings.list_id {
        let has_list = body_value
            .get("list_id")
            .and_then(|v| v.as_str())
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !has_list {
            if let Some(o) = body_value.as_object_mut() {
                o.insert("list_id".into(), json!(list));
            }
        }
    }
    apply_switch_tags(&mut body_value, &settings);
    apply_mapping(&mut body_value, &settings);
    let Value::Object(body) = body_value else {
        return false;
    };

    let url = format!("{base_url}/api/external/contacts");

    let resp = match state
        .http_client
        .post(&url)
        .bearer_auth(&api_key)
        .json(&Value::Object(body))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(
                "CoreSwift external push failed (network) for contact {contact_id}: {e}"
            );
            return false;
        }
    };

    let status = resp.status();
    if status.is_success() {
        tracing::info!(
            "CoreSwift external push OK: contact {contact_id} ({context_label}, list={})",
            list_id.unwrap_or_else(|| "-".into())
        );
        true
    } else {
        let body = resp.text().await.unwrap_or_default();
        let body: String = body.chars().take(300).collect();
        tracing::warn!(
            "CoreSwift external push returned {status} for contact {contact_id}: {body}"
        );
        false
    }
}

/// Map an answer's target field name from question_text + optional crm_field override.
fn resolve_field_key(question_text: &str, crm_field: Option<&str>) -> Option<String> {
    if crm_field == Some("__ignore__") {
        return None;
    }
    match crm_field {
        Some(cf) if !cf.trim().is_empty() => Some(cf.trim().to_string()),
        _ => {
            let t = question_text.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Path 1: regular campaign entries
// ---------------------------------------------------------------------------

/// Extract the operator's own entry-form answers from a raw `answers` JSONB document.
///
/// The served `/play/<slug>` page stores `campaign_custom_fields.field_key` answers under a
/// top-level `_custom` object (`{field_key: value, ...}`) — the shape the quiz's `answers` table
/// and IQS's `iqs_questions.crm_field` never see, because a generic entry form (calculator,
/// personality, spin, raffle) carries its answers free-form on the entry, not in a question table.
/// The `personality` arm of the entries door additionally wraps the whole answers document under an
/// `answers` key, so `_custom` may sit one level down. `field:<key>` mapping rules read these keys
/// from the push `fields`, so folding them in is what makes an entry-form answer reach CoreSwift
/// (kanban t_36f7c34f). First-wins: a quiz/IQS answer that already claimed a key is never
/// overwritten by the entry-form value.
pub fn entry_form_fields(answers: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(Value::Object(doc)) = answers else {
        return out;
    };
    let mut docs: Vec<&Map<String, Value>> = vec![doc];
    if let Some(Value::Object(inner)) = doc.get("answers") {
        docs.push(inner);
    }
    for d in docs {
        let Some(Value::Object(custom)) = d.get("_custom") else {
            continue;
        };
        for (key, value) in custom {
            let key = key.trim();
            if key.is_empty() || out.contains_key(key) {
                continue;
            }
            out.insert(key.to_string(), value.clone());
        }
    }
    out
}

/// Build the mapped `fields` object from an entry's answers + the campaign's questions.
pub async fn build_field_mapping(state: &AppState, entry_id: &Uuid) -> Value {
    let rows = sqlx::query_as::<_, (String, Option<String>, Option<String>, String)>(
        r#"SELECT q.question_text, q.crm_field, q.question_type, a.value
           FROM answers a
           JOIN questions q ON q.id = a.question_id
           WHERE a.entry_id = $1
           ORDER BY q.sort_order"#,
    )
    .bind(entry_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_else(|e| {
        tracing::error!(error = %e, entry_id = %entry_id, "answers/questions fetch failed — emitting an empty field mapping");
        Default::default()
    });

    let mut fields = Map::new();
    for (question_text, crm_field, _qtype, value) in rows {
        let Some(key) = resolve_field_key(&question_text, crm_field.as_deref()) else {
            continue;
        };
        if fields.contains_key(&key) {
            continue;
        }
        fields.insert(key, json!(value));
    }

    // Generic entry-form answers (kanban t_36f7c34f): a non-quiz form answers the operator's own
    // `campaign_custom_fields.field_key` questions, and those values live in the entry's JSONB under
    // `_custom` — never in the quiz `answers` table above, so they would otherwise map to nothing.
    let entry_answers: Option<Value> = sqlx::query_scalar::<_, Value>(
        "SELECT answers FROM entries WHERE id = $1",
    )
    .bind(entry_id)
    .fetch_optional(&state.db)
    .await
    .unwrap_or_else(|e| {
        tracing::error!(error = %e, entry_id = %entry_id, "entries.answers fetch failed — omitting entry-form field mapping");
        None
    });
    for (key, value) in entry_form_fields(entry_answers.as_ref()) {
        if !fields.contains_key(&key) {
            fields.insert(key, value);
        }
    }

    Value::Object(fields)
}

/// Best-effort push of a regular campaign entry into CoreSwift.
pub async fn push_entry_to_coreswift(
    state: &AppState,
    contact_id: &Uuid,
    campaign_id: &Uuid,
    entry_id: &Uuid,
    tags: &[String],
) -> bool {
    let campaign =
        sqlx::query_as::<_, (Uuid, String)>("SELECT account_id, name FROM campaigns WHERE id = $1")
            .bind(campaign_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();

    let (account_id, campaign_name) = match campaign {
        Some((a, n)) => (a, n),
        None => {
            tracing::warn!(
                "CoreSwift external push: campaign {} not found",
                campaign_id
            );
            return false;
        }
    };

    let list_id = get_campaign_coreswift_list(state, campaign_id).await;
    let fields = build_field_mapping(state, entry_id).await;

    // The interest tag (SPEC §3): the name of the campaign the customer actually responded to,
    // verbatim — never renamed into a marketing vocabulary. The capture's own tags ride along.
    let mut sync_tags = vec![campaign_name.clone()];
    sync_tags.extend(tags.iter().cloned());

    let rt = SyncRuntime::from_state(state);
    sync_contact(
        &rt,
        account_id,
        *contact_id,
        sync_tags,
        list_id,
        fields,
        "campaign",
    )
    .await;
    true
}

// ---------------------------------------------------------------------------
// Path 2: IQS funnel submissions
// ---------------------------------------------------------------------------

/// One answer record from an IQS submission (question question_key/question_text + value).
#[derive(Debug, Clone)]
pub struct IqsAnswerField {
    pub question_key: String,
    pub question_text: String,
    pub value: String,
    pub crm_field: Option<String>,
}

/// Build the mapped `fields` object from IQS answer records (already resolved from
/// the funnel's `iqs_questions` with crm_field baked in).
pub fn build_iqs_field_mapping(answers: &[IqsAnswerField]) -> Value {
    let mut fields = Map::new();
    for a in answers {
        let Some(key) = resolve_field_key(&a.question_text, a.crm_field.as_deref()) else {
            continue;
        };
        if fields.contains_key(&key) {
            continue;
        }
        fields.insert(key, json!(a.value));
    }
    Value::Object(fields)
}

/// Best-effort push of an IQS submission into CoreSwift.
///
/// `footer`: resolved field mapping (question -> crm_field) already applied to `answers`.
/// The list is resolved by finding the campaign linked to this funnel.
pub async fn push_iqs_submission_to_coreswift(
    state: &AppState,
    account_id: &Uuid,
    funnel_id: &Uuid,
    contact_id: &Uuid,
    tags: &[String],
    answers: &[IqsAnswerField],
) -> bool {
    // Find the campaign linked to this funnel (for its list id)
    let campaign_id = find_campaign_by_iqs_funnel(state, funnel_id).await;
    let list_id = match campaign_id {
        Some(cid) => get_campaign_coreswift_list(state, &cid).await,
        None => None,
    };

    let fields = build_iqs_field_mapping(answers);

    // The interest tag is the funnel's own name (the thing the customer responded to), verbatim.
    let funnel_name: Option<String> =
        sqlx::query_scalar::<_, String>("SELECT name FROM iqs_funnels WHERE id = $1")
            .bind(funnel_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
            .filter(|n| !n.trim().is_empty());
    let mut sync_tags = Vec::new();
    if let Some(n) = funnel_name {
        sync_tags.push(n);
    }
    sync_tags.extend(tags.iter().cloned());

    let rt = SyncRuntime::from_state(state);
    sync_contact(
        &rt,
        *account_id,
        *contact_id,
        sync_tags,
        list_id,
        fields,
        "iqs_submission",
    )
    .await;
    true
}

// ---------------------------------------------------------------------------
// Per-account CoreSwift lead-sync switch (kanban t_4b20c221, port of FunnelSwift
// coreswift.rs). Every capture door reads this switch; ABSENT MEANS OFF.
// ---------------------------------------------------------------------------

/// The three inputs the sync machinery needs, independent of `AppState` so the MCP door (which is
/// built against a pool alone) can drive the SAME path — no second client, no second resolver.
#[derive(Clone)]
pub struct SyncRuntime {
    db: sqlx::PgPool,
    config: std::sync::Arc<crate::config::AppConfig>,
    client: reqwest::Client,
}

impl SyncRuntime {
    pub fn new(
        db: sqlx::PgPool,
        config: std::sync::Arc<crate::config::AppConfig>,
        client: reqwest::Client,
    ) -> Self {
        SyncRuntime { db, config, client }
    }

    fn from_state(state: &AppState) -> Self {
        SyncRuntime {
            db: state.db.clone(),
            config: state.config.clone(),
            client: state.http_client.clone(),
        }
    }
}

/// The `tenant_settings` key holding an account's automatic-sync switch.
pub const SYNC_SETTINGS_KEY: &str = "coreswift_sync";
/// A workspace may map a handful of tags, not a taxonomy: the hub's tag name is varchar(100).
pub const SYNC_MAX_TAGS: usize = 25;
pub const SYNC_MAX_TAG_CHARS: usize = 100;
/// A workspace maps a handful of fields, not a schema.
pub const SYNC_MAX_MAPPINGS: usize = 30;
pub const SYNC_MAX_FIELD_CHARS: usize = 80;

/// One Zapier-shaped rule: take this value from the IncentiveSwift capture, land it on that
/// CoreSwift field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldMapping {
    /// Where the value comes from: `name`, `full_name`, `email`, `phone`, `company`, or
    /// `field:<form answer key>` (the campaign/IQS answer field resolved by [`resolve_field_key`]).
    pub from: String,
    /// Where it lands: `first_name`/`last_name`/`email`/`phone`/`company` (contact columns) or any
    /// other name (a CoreSwift custom field, which the hub auto-creates).
    pub to: String,
}

/// A workspace's automatic lead-sync configuration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncSettings {
    pub enabled: bool,
    /// Hub list every synced person joins (`GET /api/external/lists` ids).
    pub list_id: Option<String>,
    /// Extra tags applied to every synced person, on top of the capture's own tags.
    pub tags: Vec<String>,
    /// Field-by-field mapping applied on every push, in order. Empty = the built-in mapping.
    pub mapping: Vec<FieldMapping>,
}

/// The account's own answer-field keys, the sources a `field:<key>` mapping rule can actually read.
///
/// In this app a capture's answers resolve to a field key one of two ways (see [`resolve_field_key`]):
/// a campaign quiz question's `crm_field` (or its `question_text`), and an IQS funnel question's
/// `crm_field` (or its `question_text`). The console's source picker lists the DISTINCT, non-empty
/// `crm_field` names across the account's campaigns and IQS funnels, so the operator picks a real
/// key instead of guessing one. Question text is deliberately not listed — it is a fallback the
/// resolver uses only when no `crm_field` is set, and it is not a stable mapping key.
pub async fn answer_field_sources(db: &sqlx::PgPool, account_id: Uuid) -> Vec<String> {
    let rows = sqlx::query_scalar::<_, String>(
        r#"SELECT DISTINCT btrim(q.crm_field)
           FROM questions q
           JOIN campaigns c ON c.id = q.campaign_id
           WHERE c.account_id = $1 AND q.crm_field IS NOT NULL AND btrim(q.crm_field) <> ''
           UNION
           SELECT DISTINCT btrim(iq.crm_field)
           FROM iqs_questions iq
           JOIN iqs_funnels f ON f.id = iq.funnel_id
           WHERE f.account_id = $1 AND iq.crm_field IS NOT NULL AND btrim(iq.crm_field) <> ''
           UNION
           SELECT DISTINCT btrim(ccf.field_key)
           FROM campaign_custom_fields ccf
           JOIN campaigns c ON c.id = ccf.campaign_id
           WHERE c.account_id = $1 AND ccf.field_key IS NOT NULL AND btrim(ccf.field_key) <> ''
           ORDER BY 1"#,
    )
    .bind(account_id)
    .fetch_all(db)
    .await
    .unwrap_or_default();
    rows
}

/// Read a stored `coreswift_sync` document. `enabled` accepts either the object form or a bare
/// boolean, so a hand-written row still reads.
pub fn sync_settings_from_value(v: &Value) -> SyncSettings {
    let enabled = v
        .get("enabled")
        .and_then(|e| e.as_bool())
        .or_else(|| v.as_bool())
        .unwrap_or(false);
    let list_id = v
        .get("list_id")
        .and_then(|l| l.as_str())
        .map(str::trim)
        .filter(|l| !l.is_empty())
        // A list id the hub cannot parse is not a list: dropped here rather than sent as a body
        // field, where CoreSwift would ignore it and the lead would silently miss the list.
        .filter(|l| Uuid::parse_str(l).is_ok())
        .map(str::to_string);
    let mut tags: Vec<String> = Vec::new();
    if let Some(arr) = v.get("tags").and_then(|t| t.as_array()) {
        for tag in arr {
            let Some(tag) = tag.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            let tag = tag.chars().take(SYNC_MAX_TAG_CHARS).collect::<String>();
            if !tags.contains(&tag) {
                tags.push(tag);
            }
            if tags.len() >= SYNC_MAX_TAGS {
                break;
            }
        }
    }
    // Zapier-shaped field mapping (kanban: "they should have zapier like mapping"). Accepts
    // [{"from":"field:company_size","to":"Company Size"}, ...]. A rule missing either side, or one
    // naming a source we cannot read, is dropped here rather than shipped — a half-rule would push
    // a CoreSwift field with no value and read to the operator as "the mapping does nothing".
    let mut mappings: Vec<FieldMapping> = Vec::new();
    if let Some(arr) = v.get("mapping").and_then(|m| m.as_array()) {
        for rule in arr {
            let from = rule
                .get("from")
                .and_then(|s| s.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(SYNC_MAX_FIELD_CHARS).collect::<String>());
            let to = rule
                .get("to")
                .and_then(|s| s.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(SYNC_MAX_FIELD_CHARS).collect::<String>());
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            let known = matches!(
                from.as_str(),
                "name" | "full_name" | "email" | "phone" | "company"
            ) || from.starts_with("field:");
            if !known {
                continue;
            }
            if mappings.iter().any(|m| m.from == from && m.to == to) {
                continue;
            }
            mappings.push(FieldMapping { from, to });
            if mappings.len() >= SYNC_MAX_MAPPINGS {
                break;
            }
        }
    }
    SyncSettings {
        enabled,
        list_id,
        tags,
        mapping: mappings,
    }
}

/// Load an account's sync switch. A read error is treated as OFF and logged: an unreadable switch
/// must never ship a workspace's leads somewhere the workspace did not ask for.
pub async fn load_sync_settings(db: &sqlx::PgPool, account_id: Uuid) -> SyncSettings {
    let stored: Result<Option<Value>, sqlx::Error> =
        sqlx::query_scalar("SELECT value FROM tenant_settings WHERE tenant_id = $1 AND key = $2")
            .bind(account_id)
            .bind(SYNC_SETTINGS_KEY)
            .fetch_optional(db)
            .await;
    match stored {
        Ok(Some(v)) => sync_settings_from_value(&v),
        Ok(None) => SyncSettings::default(),
        Err(e) => {
            tracing::warn!(%account_id, "coreswift sync setting unreadable, treating as off: {e}");
            SyncSettings::default()
        }
    }
}

/// A CoreSwift connection IS the lead-sync switch (David, 2026-11-28: "the integration in general is
/// supposed to do that… it is just how it's supposed to be by default once the connection is made").
///
/// Writes an explicit `enabled: true` only when the account has not expressed one. A deliberate
/// `{"enabled": false}` is never reversed — switching off stays possible and stays the account's
/// decision. Every other stored field (`list_id`, `tags`, `mapping`, …) is preserved, because the
/// write only inserts the one missing key into the existing document.
pub async fn ensure_coreswift_sync_default(
    pool: &sqlx::PgPool,
    account_id: Uuid,
    provider: &str,
) -> Result<(), sqlx::Error> {
    if !provider.eq_ignore_ascii_case("coreswift") {
        return Ok(());
    }
    let existing: Option<Value> =
        sqlx::query_scalar("SELECT value FROM tenant_settings WHERE tenant_id = $1 AND key = $2")
            .bind(account_id)
            .bind(SYNC_SETTINGS_KEY)
            .fetch_optional(pool)
            .await?;
    let needs_default = match &existing {
        None => true,
        Some(v) => v.get("enabled").and_then(|e| e.as_bool()).is_none(),
    };
    if !needs_default {
        return Ok(());
    }
    let mut doc = existing.unwrap_or_else(|| json!({}));
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("enabled".into(), json!(true));
    }
    // Same INSERT shape as `settings_handler`'s writer (a String bound to a `::jsonb` cast), so the
    // document round-trips through the column exactly as a panel save would.
    sqlx::query(
        r#"INSERT INTO tenant_settings (tenant_id, key, value)
           VALUES ($1, $2, $3::jsonb)
           ON CONFLICT (tenant_id, key)
           DO UPDATE SET value = $3::jsonb, updated_at = NOW()"#,
    )
    .bind(account_id)
    .bind(SYNC_SETTINGS_KEY)
    .bind(doc.to_string())
    .execute(pool)
    .await?;
    tracing::info!(%account_id, "coreswift connected: lead sync defaulted ON");
    Ok(())
}

/// A credential the hub REFUSED is not a hub outage (see FunnelSwift coreswift.rs).
const REJECTED_PLAIN: &str = "CoreSwift refused this workspace's key - reconnect CoreSwift in Settings > Integrations; this lead stays queued and syncs once the new key is accepted";

fn credential_rejection(err: &str) -> bool {
    err.contains("returned 401") || err.contains("returned 403")
}

fn push_reason(err: &str) -> String {
    if credential_rejection(err) {
        REJECTED_PLAIN.to_string()
    } else {
        err.to_string()
    }
}

/// Exponential backoff 60s -> 3600s; a rejected credential waits the ceiling, not the ladder.
fn push_delay_secs(attempt: i32, reason: &str) -> i64 {
    if reason == REJECTED_PLAIN {
        3600
    } else {
        (60i64 << (attempt.saturating_sub(1).clamp(0, 10) as u32)).min(3600)
    }
}

/// The identity a captured person provides, for building the hub body.
struct PersonIdentity {
    first_name: Option<String>,
    last_name: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    company: Option<String>,
}

impl PersonIdentity {
    fn has_identity(&self) -> bool {
        fn nonempty(v: &Option<String>) -> bool {
            v.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false)
        }
        nonempty(&self.email)
            || nonempty(&self.phone)
            || nonempty(&self.first_name)
            || nonempty(&self.last_name)
    }
}

fn nonempty_ident(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// True when an email can never belong to a customer (SPEC §7): the RFC 2606/6761 reserved class,
/// the fleet's own harness domains (the same predicate the mail seam suppresses), and the fleet's
/// internal CoreSwift bridge host. A harness/probe address must never be written into the hub.
fn is_reserved_test_email(email: &str) -> bool {
    if crate::security::email_addr::is_reserved_address(email) {
        return true;
    }
    if crate::security::probe_addr::harness_domain(email).is_some() {
        return true;
    }
    let Some((_, domain)) = email.rsplit_once('@') else {
        return false;
    };
    domain == "local.coreswift" || domain.ends_with(".local.coreswift")
}

/// Load a contact's identity, scoped by contact_tenants (a foreign row must not ride along) and
/// refusing reserved/harness addresses. `None` = not found, not visible, or harness residue.
async fn load_contact_identity(
    db: &sqlx::PgPool,
    account_id: Uuid,
    contact_id: Uuid,
) -> Option<PersonIdentity> {
    let row = sqlx::query_as::<
        _,
        (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >(
        "SELECT first_name, last_name, email, phone, business_name FROM contacts \
         WHERE id = $1 \
           AND EXISTS (SELECT 1 FROM contact_tenants ct \
                       WHERE ct.contact_id = contacts.id AND ct.account_id = $2)",
    )
    .bind(contact_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten();

    let (first_name, last_name, email, phone, business_name) = row?;
    if let Some(addr) = email.as_deref() {
        if is_reserved_test_email(addr) {
            tracing::info!(
                %contact_id,
                "coreswift sync skipped: {addr} is a reserved test address (harness residue stays out of the hub)"
            );
            return None;
        }
    }
    let ident = PersonIdentity {
        first_name,
        last_name,
        email,
        phone,
        company: business_name,
    };
    if !ident.has_identity() {
        return None;
    }
    Some(ident)
}

/// Build the hub contact body per SPEC §2/§3. Tags = the app's own
/// `incentiveswift-lead` / `source:incentiveswift` / `incentiveswift:<source>` plus every capture
/// tag (the campaign/quiz name verbatim, `tags_applied`, persona, etc.), deduped first-wins.
fn build_sync_body(
    ident: &PersonIdentity,
    capture_tags: &[String],
    list_id: Option<&str>,
    fields: Value,
    source: &str,
) -> Value {
    let mut body = Map::new();
    if let Some(f) = nonempty_ident(ident.first_name.clone()) {
        body.insert("first_name".into(), json!(f));
    }
    if let Some(l) = nonempty_ident(ident.last_name.clone()) {
        body.insert("last_name".into(), json!(l));
    }
    if let Some(e) = nonempty_ident(ident.email.clone()) {
        body.insert("email".into(), json!(e));
    }
    if let Some(p) = nonempty_ident(ident.phone.clone()) {
        body.insert("phone".into(), json!(p));
    }
    if let Some(c) = nonempty_ident(ident.company.clone()) {
        body.insert("company".into(), json!(c));
    }
    body.insert("source_app".into(), json!("incentiveswift"));

    let mut tags: Vec<String> = vec![
        "incentiveswift-lead".to_string(),
        "source:incentiveswift".to_string(),
        format!("incentiveswift:{source}"),
    ];
    tags.extend(capture_tags.iter().cloned());
    let mut unique: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_string();
        if !tag.is_empty() && !unique.contains(&tag) {
            unique.push(tag);
        }
    }
    body.insert("tags".into(), json!(unique));

    if let Some(lid) = list_id.map(str::trim).filter(|s| !s.is_empty()) {
        if Uuid::parse_str(lid).is_ok() {
            body.insert("list_id".into(), json!(lid));
        }
    }
    if !fields.is_null() {
        if let Value::Object(m) = fields {
            if !m.is_empty() {
                body.insert("fields".into(), Value::Object(m));
            }
        } else {
            body.insert("fields".into(), fields);
        }
    }
    Value::Object(body)
}

/// Merge the switch's extra tags into a built body, deduped.
fn apply_switch_tags(body: &mut Value, settings: &SyncSettings) {
    if settings.tags.is_empty() {
        return;
    }
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let mut merged: Vec<Value> = obj
        .get("tags")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    for tag in &settings.tags {
        if !merged.iter().any(|t| t.as_str() == Some(tag.as_str())) {
            merged.push(json!(tag));
        }
    }
    obj.insert("tags".to_string(), Value::Array(merged));
}

/// Fold the account's Zapier-shaped field mapping into a built body.
///
/// Destinations that are contact columns are written top-level; anything else becomes a CoreSwift
/// custom field, which the hub provisions on first sight (that is what makes a form answer become a
/// column instead of dying in a notes blob). A rule never overwrites a value the capture itself
/// supplied — it fills gaps, so a mapping cannot silently replace a customer's email or company.
fn apply_mapping(body: &mut Value, settings: &SyncSettings) {
    if settings.mapping.is_empty() {
        return;
    }
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let mut fields = obj
        .get("fields")
        .and_then(|f| f.as_object())
        .cloned()
        .unwrap_or_default();
    for rule in &settings.mapping {
        let value: Option<String> = match rule.from.as_str() {
            "name" | "full_name" => {
                let first = obj.get("first_name").and_then(|v| v.as_str()).unwrap_or("");
                let last = obj.get("last_name").and_then(|v| v.as_str()).unwrap_or("");
                let joined = format!("{} {}", first, last).trim().to_string();
                if joined.is_empty() {
                    fields
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                } else {
                    Some(joined)
                }
            }
            "email" => obj
                .get("email")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            "phone" => obj
                .get("phone")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            "company" => obj
                .get("company")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            src if src.starts_with("field:") => {
                let key = &src["field:".len()..];
                fields.get(key).and_then(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    Value::Null => None,
                    other => Some(other.to_string().trim_matches('"').to_string()),
                })
            }
            _ => None,
        };
        let Some(value) = value.filter(|v| !v.trim().is_empty()) else {
            continue;
        };
        match rule.to.as_str() {
            "first_name" | "last_name" | "email" | "phone" | "company" => {
                let occupied = obj
                    .get(rule.to.as_str())
                    .map(|v| {
                        !v.is_null() && v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(true)
                    })
                    .unwrap_or(false);
                if !occupied {
                    obj.insert(rule.to.clone(), Value::String(value));
                }
            }
            _ => {
                fields.insert(rule.to.clone(), Value::String(value));
            }
        }
    }
    if !fields.is_empty() {
        obj.insert("fields".to_string(), Value::Object(fields));
    }
}

/// POST an already-built hub contact body. The connection is resolved HERE, per attempt, so a
/// retried row honours a rotated key or a corrected base URL. `Ok(false)` = not connected.
async fn push_body_to_hub(
    rt: &SyncRuntime,
    account_id: &Uuid,
    body: &Value,
) -> Result<bool, String> {
    let Some((api_key, base_url)) =
        resolve_coreswift_connection_parts(&rt.db, &rt.config, account_id)
            .await
            .ok()
    else {
        tracing::debug!(%account_id, "coreswift sync skipped: CoreSwift not connected");
        return Ok(false);
    };

    let url = format!("{base_url}/api/external/contacts");
    let resp = rt
        .client
        .post(&url)
        .bearer_auth(&api_key)
        .json(body)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("CoreSwift contact push failed: {e}"))?;

    let status = resp.status();
    if status.is_success() {
        tracing::info!("[coreswift] person pushed to hub {base_url} (account {account_id})");
        return Ok(true);
    }
    let text = resp.text().await.unwrap_or_default();
    let text: String = text.chars().take(300).collect();
    Err(format!("CoreSwift contact push returned {status}: {text}"))
}

/// Record what happened to ONE contact's sync, on the contact itself. Best effort.
async fn record_contact_sync(
    db: &sqlx::PgPool,
    contact_id: Uuid,
    status: &str,
    detail: Option<&str>,
) {
    let detail: Option<String> = detail.map(|d| d.chars().take(500).collect());
    let written = sqlx::query(
        "UPDATE contacts SET coreswift_sync_status = $2, coreswift_sync_detail = $3, \
         coreswift_synced_at = CASE WHEN $2 = 'pushed' THEN now() ELSE coreswift_synced_at END \
         WHERE id = $1",
    )
    .bind(contact_id)
    .bind(status)
    .bind(detail)
    .execute(db)
    .await;
    if let Err(e) = written {
        tracing::warn!(%contact_id, "coreswift sync outcome not recorded: {e}");
    }
}

/// Record what happened to ONE lead's sync (the MCP create-lead door).
async fn record_lead_sync(db: &sqlx::PgPool, lead_id: Uuid, status: &str, detail: Option<&str>) {
    let detail: Option<String> = detail.map(|d| d.chars().take(500).collect());
    let written = sqlx::query(
        "UPDATE leads SET coreswift_sync_status = $2, coreswift_sync_detail = $3, \
         coreswift_synced_at = CASE WHEN $2 = 'pushed' THEN now() ELSE coreswift_synced_at END \
         WHERE id = $1",
    )
    .bind(lead_id)
    .bind(status)
    .bind(detail)
    .execute(db)
    .await;
    if let Err(e) = written {
        tracing::warn!(%lead_id, "coreswift sync outcome not recorded: {e}");
    }
}

/// Record a push the hub refused, so it is retried instead of dropped.
async fn enqueue_push(
    db: &sqlx::PgPool,
    account_id: Uuid,
    contact_id: Option<Uuid>,
    lead_id: Option<Uuid>,
    body: &Value,
    error: &str,
    delay_secs: i64,
) {
    let reason: String = error.chars().take(500).collect();
    let inserted = sqlx::query(
        "INSERT INTO coreswift_push_queue (account_id, payload, last_error, next_retry_at, contact_id, lead_id) \
         VALUES ($1, $2, $3, now() + make_interval(secs => $4), $5, $6)",
    )
    .bind(account_id)
    .bind(body)
    .bind(&reason)
    .bind(delay_secs as f64)
    .bind(contact_id)
    .bind(lead_id)
    .execute(db)
    .await;
    match inserted {
        Ok(_) => tracing::warn!(%account_id, "coreswift push queued for retry after: {reason}"),
        Err(e) => tracing::error!(
            %account_id,
            "coreswift push NOT queued ({e}) — the hub refused with: {reason}"
        ),
    }
}

/// Which row a synced person lives on.
enum SyncTarget {
    Contact(Uuid),
    Lead(Uuid),
}

/// Record an outcome on whichever row a [`SyncTarget`] names.
async fn record_target_sync(
    db: &sqlx::PgPool,
    target: &SyncTarget,
    status: &str,
    detail: Option<&str>,
) {
    match target {
        SyncTarget::Contact(id) => record_contact_sync(db, *id, status, detail).await,
        SyncTarget::Lead(id) => record_lead_sync(db, *id, status, detail).await,
    }
}

/// The shared push-and-record arm: push the body, and record the outcome on the person's row
/// (pushed / skipped / failed + queued for retry).
async fn run_sync_push(rt: &SyncRuntime, account_id: Uuid, target: SyncTarget, body: &Value) {
    match push_body_to_hub(rt, &account_id, body).await {
        Ok(true) => record_target_sync(&rt.db, &target, "pushed", None).await,
        Ok(false) => {
            record_target_sync(
                &rt.db,
                &target,
                "skipped",
                Some("CoreSwift is not connected for this account"),
            )
            .await
        }
        Err(e) => {
            let reason = push_reason(&e);
            let (contact_id, lead_id) = match &target {
                SyncTarget::Contact(id) => (Some(*id), None),
                SyncTarget::Lead(id) => (None, Some(*id)),
            };
            enqueue_push(
                &rt.db,
                account_id,
                contact_id,
                lead_id,
                body,
                &reason,
                push_delay_secs(1, &reason),
            )
            .await;
            record_target_sync(&rt.db, &target, "failed", Some(&reason)).await;
        }
    }
}

/// THE switch-gated core for a contact capture: off -> nothing; on -> build, push, record.
async fn sync_contact(
    rt: &SyncRuntime,
    account_id: Uuid,
    contact_id: Uuid,
    capture_tags: Vec<String>,
    list_id_override: Option<String>,
    fields: Value,
    source: &str,
) {
    let settings = load_sync_settings(&rt.db, account_id).await;
    if !settings.enabled {
        tracing::debug!(%account_id, "coreswift sync off for this account; capture stays local");
        return;
    }
    let Some(ident) = load_contact_identity(&rt.db, account_id, contact_id).await else {
        record_contact_sync(
            &rt.db,
            contact_id,
            "skipped",
            Some("nothing to identify the person (or a reserved test address)"),
        )
        .await;
        return;
    };
    // A list the CALLER named (the campaign's own delivery_config.coreswift.list_id) wins over the
    // switch's configured list.
    let list_id = list_id_override
        .filter(|s| !s.trim().is_empty())
        .or(settings.list_id.clone());
    let mut body = build_sync_body(&ident, &capture_tags, list_id.as_deref(), fields, source);
    apply_switch_tags(&mut body, &settings);
    apply_mapping(&mut body, &settings);
    run_sync_push(rt, account_id, SyncTarget::Contact(contact_id), &body).await;
}

/// Fire-and-forget switch-gated sync for a `contacts` row (the primary capture door).
pub fn spawn_contact_sync(
    state: AppState,
    account_id: Uuid,
    contact_id: Uuid,
    capture_tags: Vec<String>,
    list_id_override: Option<String>,
    fields: Value,
    source: &'static str,
) {
    let rt = SyncRuntime::from_state(&state);
    crate::db::spawn_service(async move {
        sync_contact(
            &rt,
            account_id,
            contact_id,
            capture_tags,
            list_id_override,
            fields,
            source,
        )
        .await;
    });
}

/// Fire-and-forget switch-gated sync for a `contacts` row, driven by a [`SyncRuntime`] instead of
/// an `AppState` (the MCP door's pool-only call path).
pub fn spawn_contact_sync_rt(
    rt: SyncRuntime,
    account_id: Uuid,
    contact_id: Uuid,
    capture_tags: Vec<String>,
    list_id_override: Option<String>,
    fields: Value,
    source: &'static str,
) {
    crate::db::spawn_service(async move {
        sync_contact(
            &rt,
            account_id,
            contact_id,
            capture_tags,
            list_id_override,
            fields,
            source,
        )
        .await;
    });
}

/// Split a full name into first/last (used by the MCP create-lead door, which stores one `name`).
fn split_full_name(full: &str) -> (Option<String>, Option<String>) {
    let mut parts = full.split_whitespace();
    let first = parts.next().map(str::to_string);
    let rest = parts.collect::<Vec<_>>().join(" ");
    let last = if rest.is_empty() { None } else { Some(rest) };
    (first, last)
}

/// Fire-and-forget switch-gated sync for a `leads` row (the MCP create-lead door), driven by a
/// [`SyncRuntime`] (the MCP door's pool-only call path).
pub fn spawn_lead_sync(
    rt: SyncRuntime,
    account_id: Uuid,
    lead_id: Uuid,
    name: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    source: &'static str,
) {
    crate::db::spawn_service(async move {
        let settings = load_sync_settings(&rt.db, account_id).await;
        if !settings.enabled {
            return;
        }
        if let Some(addr) = email.as_deref() {
            if is_reserved_test_email(addr) {
                record_lead_sync(&rt.db, lead_id, "skipped", Some("reserved test address")).await;
                return;
            }
        }
        let (first_name, last_name) = match name.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            Some(full) => split_full_name(full),
            None => (None, None),
        };
        let ident = PersonIdentity {
            first_name,
            last_name,
            email,
            phone,
            company: None,
        };
        if !ident.has_identity() {
            record_lead_sync(
                &rt.db,
                lead_id,
                "skipped",
                Some("nothing to identify the lead"),
            )
            .await;
            return;
        }
        let mut body = build_sync_body(&ident, &[], settings.list_id.as_deref(), json!({}), source);
        apply_switch_tags(&mut body, &settings);
        apply_mapping(&mut body, &settings);
        run_sync_push(&rt, account_id, SyncTarget::Lead(lead_id), &body).await;
    });
}

// ───────────────────────── durable retry (port of FunnelSwift) ─────────────────────────

const PUSH_SWEEP_INTERVAL_SECS: u64 = 60;
const PUSH_SWEEP_BATCH: usize = 20;

/// Boot-time worker: retries queued pushes. A failure inside one sweep is logged and the loop
/// continues.
pub fn spawn_push_retry_worker(state: AppState) {
    let rt = SyncRuntime::from_state(&state);
    crate::db::spawn_service(async move {
        let mut ticker =
            tokio::time::interval(std::time::Duration::from_secs(PUSH_SWEEP_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            match sweep_pushes_once(&rt).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(retried = n, "coreswift push sweep"),
                Err(e) => tracing::warn!(error = %e, "coreswift push sweep failed"),
            }
        }
    });
}

/// Claims and re-sends at most `PUSH_SWEEP_BATCH` due rows (`FOR UPDATE SKIP LOCKED`).
async fn sweep_pushes_once(rt: &SyncRuntime) -> Result<usize, sqlx::Error> {
    let mut handled = 0usize;
    while handled < PUSH_SWEEP_BATCH {
        let mut tx = rt.db.begin().await?;
        let claimed: Option<(Uuid, Uuid, Value, i32, i32, Option<Uuid>, Option<Uuid>)> =
            sqlx::query_as(
                "SELECT id, account_id, payload, attempt, max_attempts, contact_id, lead_id \
                 FROM coreswift_push_queue \
                 WHERE status = 'pending' AND attempt < max_attempts \
                   AND (next_retry_at IS NULL OR next_retry_at <= now()) \
                 ORDER BY created_at ASC LIMIT 1 FOR UPDATE SKIP LOCKED",
            )
            .fetch_optional(&mut *tx)
            .await?;
        let Some((id, account_id, payload, attempt, max_attempts, contact_id, lead_id)) = claimed
        else {
            tx.commit().await?;
            break;
        };
        let taken = sqlx::query(
            "UPDATE coreswift_push_queue SET status = 'sending', attempt = attempt + 1 \
             WHERE id = $1 AND status = 'pending'",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if taken.rows_affected() == 0 {
            continue;
        }

        let attempted = attempt + 1;

        // A queued capture for an account that no longer exists has nowhere to go.
        let account_alive: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM accounts WHERE id = $1)")
                .bind(account_id)
                .fetch_one(&rt.db)
                .await?;
        if !account_alive {
            sqlx::query(
                "UPDATE coreswift_push_queue SET status = 'cancelled', last_error = $2 \
                 WHERE id = $1",
            )
            .bind(id)
            .bind("the account was deleted, so this capture has nowhere to go")
            .execute(&rt.db)
            .await?;
            handled += 1;
            continue;
        }

        let reason: Option<String> = match push_body_to_hub(rt, &account_id, &payload).await {
            Ok(true) => None,
            Ok(false) => Some("CoreSwift is not connected for this account".to_string()),
            Err(e) => Some(push_reason(&e)),
        };
        let rejected = reason.as_deref() == Some(REJECTED_PLAIN);
        if rejected {
            let _ = sqlx::query("UPDATE coreswift_push_queue SET attempt = 0 WHERE id = $1")
                .bind(id)
                .execute(&rt.db)
                .await;
        }

        match reason {
            None => {
                sqlx::query(
                    "UPDATE coreswift_push_queue SET status = 'sent', sent_at = now(), \
                     last_error = NULL WHERE id = $1",
                )
                .bind(id)
                .execute(&rt.db)
                .await?;
                // The row said "failed" when it was queued; this retry is what makes it true.
                if let Some(cid) = contact_id {
                    record_contact_sync(&rt.db, cid, "pushed", None).await;
                }
                if let Some(lid) = lead_id {
                    record_lead_sync(&rt.db, lid, "pushed", None).await;
                }
            }
            Some(reason) => {
                let exhausted = attempted >= max_attempts && !rejected;
                let delay = push_delay_secs(attempted, &reason);
                sqlx::query(
                    "UPDATE coreswift_push_queue \
                     SET status = CASE WHEN $2 THEN 'failed' ELSE 'pending' END, \
                         last_error = $3, next_retry_at = now() + make_interval(secs => $4) \
                     WHERE id = $1",
                )
                .bind(id)
                .bind(exhausted)
                .bind(reason.chars().take(500).collect::<String>())
                .bind(delay as f64)
                .execute(&rt.db)
                .await?;
                if let Some(cid) = contact_id {
                    record_contact_sync(&rt.db, cid, "failed", Some(&reason)).await;
                }
                if let Some(lid) = lead_id {
                    record_lead_sync(&rt.db, lid, "failed", Some(&reason)).await;
                }
            }
        }
        handled += 1;
    }
    Ok(handled)
}

#[cfg(test)]
mod mapping_tests {
    use super::*;

    #[test]
    fn parse_mapping_drops_unknown_dupe_and_empty() {
        let s = sync_settings_from_value(&json!({
            "enabled": true,
            "mapping": [
                {"from": "field:company_size", "to": "Employee Count"},
                {"from": "company", "to": "company"},
                {"from": "bogus_source", "to": "Whatever"},
                {"from": "field:company_size", "to": "Employee Count"},
                {"from": "", "to": "Empty"},
                {"from": "name", "to": "Full Name"}
            ]
        }));
        assert!(s.enabled);
        assert_eq!(
            s.mapping,
            vec![
                FieldMapping {
                    from: "field:company_size".into(),
                    to: "Employee Count".into()
                },
                FieldMapping {
                    from: "company".into(),
                    to: "company".into()
                },
                FieldMapping {
                    from: "name".into(),
                    to: "Full Name".into()
                },
            ]
        );
    }

    #[test]
    fn mapping_writes_custom_field_and_never_overwrites_a_capture_value() {
        // The exact rule from the spec: a form answer becomes a CoreSwift custom field, while a
        // rule aimed at an occupied contact column (company) must NOT clobber the capture's value.
        let settings = sync_settings_from_value(&json!({
            "enabled": true,
            "mapping": [
                {"from": "field:company_size", "to": "Employee Count"},
                {"from": "field:company_size", "to": "company"},
            ]
        }));
        let mut body = json!({
            "first_name": "Alice",
            "last_name": "Probe",
            "email": "alice@acme.io",
            "company": "Acme",
            "fields": {"company_size": "999"}
        });
        apply_mapping(&mut body, &settings);
        assert_eq!(body["company"], json!("Acme")); // not overwritten by "999"
        assert_eq!(body["fields"]["Employee Count"], json!("999"));
        assert_eq!(body["fields"]["company_size"], json!("999"));
    }

    #[test]
    fn mapping_fills_an_empty_contact_column_only() {
        // A contact column is only written when empty, so a mapping can backfill `company` from the
        // full name without touching an existing value.
        let settings = sync_settings_from_value(&json!({
            "enabled": true,
            "mapping": [{"from": "name", "to": "company"}]
        }));
        let mut body = json!({"first_name": "Alice", "last_name": "Probe", "company": ""});
        apply_mapping(&mut body, &settings);
        assert_eq!(body["company"], json!("Alice Probe"));
    }
}
