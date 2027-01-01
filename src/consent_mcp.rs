//! Consent/suppression/identity tools for IncentiveSwift's own MCP door (kanban t_be0695a8).
//!
//! Every tool below forwards to the SAME shared ConsentLayer service the console's consent
//! screen uses (`src/handlers/consent_handler.rs` is the reference for the proxy pattern, role
//! map and error shapes), with the credential of the ONE account a key resolves to
//! (`mcp.rs`'s `ApiKeyResolver` — the tenant never comes from a tool argument). The six
//! administrator-only tools (lift a suppression, export, legal hold, release a hold, request and
//! approve an erasure) require `Role::Admin`, set the same way the console's `consent_admin_role`
//! is: the resolver maps the key's owning user's account role (`admin` / `super_admin` /
//! `company_admin`) to `Role::Admin`, everyone else to `Role::Workspace`.

use std::time::Duration;

use chrono::SecondsFormat;
use mcp_door::{Ctx, Registry, Role, ToolError, ToolSpec};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::state::AppState;

const IDENTIFIER_KINDS: [&str; 9] = [
    "email",
    "phone",
    "social",
    "chat_visitor",
    "form_capture",
    "external_id",
    "domain",
    "postal_address",
    "push_token",
];
const CHANNELS: [&str; 8] = [
    "email",
    "sms",
    "voice",
    "social_dm",
    "chat",
    "push",
    "direct_mail",
    "other",
];
const PURPOSES: [&str; 9] = [
    "marketing",
    "prospecting",
    "transactional",
    "service",
    "booking",
    "support",
    "newsletter",
    "contest_loyalty",
    "other",
];
const SUPPRESSION_REASONS: [&str; 4] = ["opt_out", "revocation", "do_not_contact", "manual"];
const LIFTS: [&str; 2] = ["person_reopted_in", "recorded_in_error"];

/// The approver slot exists only for the two-person erasure gate
/// (`incentiveswift_approve_erasure`); every other tool forwards with the primary slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CredentialSlot {
    Primary,
    Approver,
}

impl CredentialSlot {
    fn tenant_settings_key(self) -> &'static str {
        match self {
            CredentialSlot::Primary => crate::consent_capture::TENANT_SETTING_KEY,
            CredentialSlot::Approver => "consent_layer_approver",
        }
    }

    fn missing_message(self) -> String {
        match self {
            CredentialSlot::Primary => "This workspace is not connected to the consent service \
                yet, so permissions cannot be read or changed here."
                .to_string(),
            CredentialSlot::Approver => "No second consent credential is configured for this \
                workspace, so an erasure cannot be approved here. An erasure needs a second \
                person's credential: ask your platform operator to add the approver credential \
                (tenant_settings consent_layer_approver) for this account."
                .to_string(),
        }
    }
}

/// The account's bearer credential stored under `key`, opened the SAME way
/// `consent_capture::credential` opens the primary slot (`secret_box::open`) — never a second
/// sealing scheme, only a different `tenant_settings` key.
async fn credential_in_slot(pool: &PgPool, account_id: Uuid, key: &str) -> Option<String> {
    let value = match sqlx::query_scalar::<_, Value>(
        "SELECT value FROM tenant_settings WHERE tenant_id = $1 AND key = $2",
    )
    .bind(account_id)
    .bind(key)
    .fetch_optional(pool)
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(%account_id, key, "consent mcp credential lookup failed: {e}");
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

/// The upstream error sentence (`{"error":{"message"}}`), falling back to a plain sentence when
/// the body does not carry one.
fn upstream_message(body: &Value, fallback: &str) -> String {
    body.pointer("/error/message")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| fallback.to_string())
}

/// Map an upstream status + body onto the door's error vocabulary. Pure, so it is unit-testable
/// without an HTTP round trip. A non-2xx answer never becomes `Ok`.
fn map_upstream(status: u16, body: &Value) -> Result<Value, ToolError> {
    if (200..300).contains(&status) {
        return Ok(body.clone());
    }
    let message = upstream_message(body, "The consent service refused the request.");
    match status {
        404 => Err(ToolError::NotFound),
        403 => Err(ToolError::Forbidden(message)),
        409 | 422 | 400 => Err(ToolError::Invalid(message)),
        401 | 429 | 503 => Err(ToolError::Unavailable(message)),
        _ => Err(ToolError::Unavailable(message)),
    }
}

/// Forward one call to the shared ConsentLayer service with the account's stored credential.
/// Nothing is computed here — the upstream JSON travels through unchanged on success.
async fn forward(
    pool: &PgPool,
    account: Uuid,
    credential_slot: CredentialSlot,
    method: reqwest::Method,
    path: &str,
    query: Option<&str>,
    body: Option<&Value>,
) -> Result<Value, ToolError> {
    let Some(base) = crate::consent_capture::service_url() else {
        return Err(ToolError::Unavailable(
            "The consent service address is not set for this installation (CONSENT_API_URL \
             unset). Nothing was read or changed."
                .into(),
        ));
    };
    let Some(token) =
        credential_in_slot(pool, account, credential_slot.tenant_settings_key()).await
    else {
        return Err(ToolError::Invalid(credential_slot.missing_message()));
    };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| ToolError::Unavailable(format!("could not build an http client: {e}")))?;

    let mut url = format!("{base}/v1{path}");
    if let Some(q) = query {
        let q = q.trim();
        if !q.is_empty() {
            url.push('?');
            url.push_str(q);
        }
    }

    let mut req = client
        .request(method, &url)
        .bearer_auth(&token)
        .header("accept", "application/json");
    if let Some(b) = body {
        req = req.json(b);
    }

    let resp = req.send().await.map_err(|_| {
        ToolError::Unavailable(
            "The consent service did not answer. Nothing was changed — try again.".into(),
        )
    })?;
    let status = resp.status().as_u16();
    let bytes = resp.bytes().await.map_err(|_| {
        ToolError::Unavailable(
            "The consent service did not answer. Nothing was changed — try again.".into(),
        )
    })?;
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    map_upstream(status, &value)
}

// ── arg helpers ──────────────────────────────────────────────────────────────────────────────

/// The single account id this call is scoped to — mirrors `account_id` in `mcp.rs`.
fn account_of(ctx: &Ctx) -> Result<Uuid, ToolError> {
    ctx.scope
        .ids()
        .first()
        .copied()
        .ok_or_else(|| ToolError::Invalid("no workspace bound to this credential".into()))
}

fn req_uuid(args: &Value, key: &str) -> Result<Uuid, ToolError> {
    let raw = args
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::Invalid(format!("`{key}` is required")))?;
    Uuid::parse_str(raw).map_err(|_| ToolError::Invalid(format!("`{key}` must be a uuid")))
}

fn opt_uuid(args: &Value, key: &str) -> Result<Option<Uuid>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Uuid::parse_str(s.trim())
            .map(Some)
            .map_err(|_| ToolError::Invalid(format!("`{key}` must be a uuid"))),
        Some(_) => Err(ToolError::Invalid(format!("`{key}` must be a uuid string"))),
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::Invalid(format!("`{key}` is required")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn validate_enum(value: &str, allowed: &[&str], key: &str) -> Result<(), ToolError> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(ToolError::Invalid(format!(
            "`{key}` must be one of: {}",
            allowed.join("|")
        )))
    }
}

/// The ConsentLayer `subject`: exactly one of an `identity_id` or a `kind` + `value` identifier.
fn subject_from(args: &Value) -> Result<Value, ToolError> {
    let identity_id = opt_uuid(args, "identity_id")?;
    let kind = opt_str(args, "kind");
    let value = opt_str(args, "value");
    match (identity_id, kind, value) {
        (Some(id), None, None) => Ok(json!({ "identity_id": id })),
        (None, Some(k), Some(v)) => {
            validate_enum(k, &IDENTIFIER_KINDS, "kind")?;
            Ok(json!({ "identifier": { "kind": k, "value": v } }))
        }
        _ => Err(ToolError::Invalid(
            "give either `identity_id` or `kind` + `value`".into(),
        )),
    }
}

/// One contact-check body (`POST /contact-checks`, and one entry of `/contact-checks/batch`).
fn check_body(args: &Value) -> Result<Value, ToolError> {
    let subject = subject_from(args)?;
    let channel = req_str(args, "channel")?;
    validate_enum(channel, &CHANNELS, "channel")?;
    let purpose = req_str(args, "purpose")?;
    validate_enum(purpose, &PURPOSES, "purpose")?;
    let mut body = json!({ "subject": subject, "channel": channel, "purpose": purpose });
    if let Some(ck) = opt_str(args, "correlation_key") {
        body["correlation_key"] = json!(ck);
    }
    Ok(body)
}

/// The audit identity for a change made through this door — never a secret.
fn operator_actor(ctx: &Ctx) -> Value {
    json!({ "kind": "operator", "reference": ctx.caller.subject })
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn idempotency_key(args: &Value) -> String {
    opt_str(args, "idempotency_key")
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string())
}

/// Percent-encode one query-string value. The URL is built by string concatenation in `forward`,
/// so an RFC3339 timestamp's `:`/`+` must be escaped here rather than relying on re-encoding.
fn encode_query_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn rfc3339(key: &str, value: &str) -> Result<(), ToolError> {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|_| ())
        .map_err(|_| ToolError::Invalid(format!("`{key}` must be an RFC3339 timestamp")))
}

// ── schema helpers ───────────────────────────────────────────────────────────────────────────

fn object_schema(properties: serde_json::Map<String, Value>, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": Value::Object(properties),
        "required": required,
        "additionalProperties": false,
    })
}

/// The `identity_id` / `kind` / `value` trio every subject-taking tool's schema describes.
fn with_subject_properties(
    mut props: serde_json::Map<String, Value>,
) -> serde_json::Map<String, Value> {
    props.insert(
        "identity_id".to_string(),
        json!({
            "type": "string",
            "description": "The member's identity id in the consent registry. Give this OR \
                `kind` + `value` — never both.",
        }),
    );
    props.insert(
        "kind".to_string(),
        json!({
            "type": "string",
            "enum": IDENTIFIER_KINDS,
            "description": "The identifier kind, when `identity_id` is not known. Must be given \
                together with `value`.",
        }),
    );
    props.insert(
        "value".to_string(),
        json!({
            "type": "string",
            "description": "The identifier's value (for example the email address), when \
                `kind` is given.",
        }),
    );
    props
}

/// The shared shape of one contact-permission check: a subject plus channel/purpose/correlation.
fn contact_check_item_schema() -> Value {
    let mut props = with_subject_properties(serde_json::Map::new());
    props.insert(
        "channel".to_string(),
        json!({
            "type": "string",
            "enum": CHANNELS,
            "description": "The contact channel to check.",
        }),
    );
    props.insert(
        "purpose".to_string(),
        json!({
            "type": "string",
            "enum": PURPOSES,
            "description": "The purpose of the contact to check.",
        }),
    );
    props.insert(
        "correlation_key".to_string(),
        json!({
            "type": "string",
            "description": "An optional caller-supplied key to correlate this check with a \
                later send.",
        }),
    );
    object_schema(props, &["channel", "purpose"])
}

// ── registration ─────────────────────────────────────────────────────────────────────────────

/// Register the consent/suppression/identity tool set on `reg`. Every tool name starts with
/// `incentiveswift_`; every write forwards with the workspace's own `consent_layer` credential
/// except `incentiveswift_approve_erasure`, which uses the separate approver slot.
pub fn register(reg: Registry, state: &AppState) -> Registry {
    let pool = state.db.clone();
    let mut reg = reg;

    // 1 ── find_member ────────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        let mut kinds_plus: Vec<&str> = IDENTIFIER_KINDS.to_vec();
        kinds_plus.push("name");
        kinds_plus.push("business");
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_find_member",
                "Finds a member in the consent registry by email, phone, name or business. \
                 Read-only: sends nothing.",
            )
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "kind".to_string(),
                        json!({
                            "type": "string",
                            "enum": kinds_plus,
                            "description": "The identifier kind to search by, or the words \
                                `name` / `business`.",
                        }),
                    );
                    props.insert(
                        "value".to_string(),
                        json!({
                            "type": "string",
                            "description": "The value to search for (an email address, phone \
                                number, name, or business name).",
                        }),
                    );
                    props.insert(
                        "limit".to_string(),
                        json!({
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 50,
                            "description": "Maximum number of matches to return (1-50, default \
                                10).",
                        }),
                    );
                    props
                },
                &["kind", "value"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let kind = req_str(&args, "kind")?;
                    let value = req_str(&args, "value")?;
                    let limit = ctx.limit(args.get("limit"), 10, 50) as usize;
                    let body = match kind {
                        "name" => json!({ "name": value }),
                        "business" => json!({ "business": value }),
                        _ => json!({ "identifier": { "kind": kind, "value": value } }),
                    };
                    let result = forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        "/identities/search",
                        None,
                        Some(&body),
                    )
                    .await?;
                    let items: Vec<Value> = result
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .take(limit)
                        .collect();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 2 ── get_member_consent ────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_member_consent",
                "Reads one member's current consent and suppression permissions from the \
                 consent registry. Read-only: sends nothing.",
            )
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "identity_id".to_string(),
                        json!({
                            "type": "string",
                            "description": "The member's identity id in the consent registry."
                        }),
                    );
                    props
                },
                &["identity_id"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let id = req_uuid(&args, "identity_id")?;
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::GET,
                        &format!("/identities/{id}/permissions"),
                        None,
                        None,
                    )
                    .await
                })
            },
        );
    }

    // 3 ── get_consent_timeline ───────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_get_consent_timeline",
                "Reads the consent/suppression event history for one member, newest first. \
                 Read-only: sends nothing.",
            )
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "identity_id".to_string(),
                        json!({
                            "type": "string",
                            "description": "The member's identity id in the consent registry."
                        }),
                    );
                    props.insert(
                        "limit".to_string(),
                        json!({
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 100,
                            "description": "Maximum number of events to return (1-100, \
                                default 25)."
                        }),
                    );
                    props.insert(
                        "before".to_string(),
                        json!({
                            "type": "string",
                            "description": "Only events before this RFC3339 timestamp (for \
                                paging)."
                        }),
                    );
                    props.insert(
                        "before_id".to_string(),
                        json!({
                            "type": "string",
                            "description": "Tie-breaker event id for paging when several \
                                events share `before`'s timestamp."
                        }),
                    );
                    props
                },
                &["identity_id"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let id = req_uuid(&args, "identity_id")?;
                    let limit = ctx.limit(args.get("limit"), 25, 100);
                    let mut q = format!("limit={limit}");
                    if let Some(before) = opt_str(&args, "before") {
                        rfc3339("before", before)?;
                        q.push_str(&format!("&before={}", encode_query_value(before)));
                    }
                    if let Some(before_id) = opt_uuid(&args, "before_id")? {
                        q.push_str(&format!("&before_id={before_id}"));
                    }
                    let result = forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::GET,
                        &format!("/identities/{id}/events"),
                        Some(&q),
                        None,
                    )
                    .await?;
                    let items = result.as_array().cloned().unwrap_or_default();
                    Ok(json!({ "count": items.len(), "items": items }))
                })
            },
        );
    }

    // 4 ── check_contact_permission ───────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_check_contact_permission",
                "Answers whether contact is allowed on a channel and purpose for one person. \
                 This tool SENDS NOTHING and lets nothing be sent — a denied answer means do not \
                 contact the person.",
            )
            .schema(contact_check_item_schema()),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let body = check_body(&args)?;
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        "/contact-checks",
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 5 ── check_contacts_batch ───────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_check_contacts_batch",
                "Answers whether contact is allowed for up to 500 people at once, one decision \
                 per entry. This tool SENDS NOTHING and lets nothing be sent.",
            )
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "items".to_string(),
                        json!({
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 500,
                            "items": contact_check_item_schema(),
                            "description": "1 to 500 checks, each shaped like \
                                incentiveswift_check_contact_permission's arguments.",
                        }),
                    );
                    props
                },
                &["items"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let items = args
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if items.is_empty() || items.len() > 500 {
                        return Err(ToolError::Invalid(
                            "`items` must contain between 1 and 500 entries".into(),
                        ));
                    }
                    let mut upstream_items = Vec::with_capacity(items.len());
                    for item in &items {
                        upstream_items.push(check_body(item)?);
                    }
                    let body = Value::Array(upstream_items);
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        "/contact-checks/batch",
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 6 ── record_opt_out ─────────────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_record_opt_out",
                "Records that a person asked to stop being contacted. The very next permission \
                 check answers not allowed and must-block. Omit `channel` to stop ALL contact.",
            )
            .schema(object_schema(
                {
                    let mut props = with_subject_properties(serde_json::Map::new());
                    props.insert(
                        "channel".to_string(),
                        json!({
                            "type": "string",
                            "enum": CHANNELS,
                            "description": "The channel to stop, or omit to stop ALL contact.",
                        }),
                    );
                    props.insert(
                        "purpose".to_string(),
                        json!({
                            "type": "string",
                            "enum": PURPOSES,
                            "description": "The purpose to stop, or omit to cover every purpose.",
                        }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({
                            "type": "string",
                            "description": "Why this opt-out is being recorded."
                        }),
                    );
                    props.insert(
                        "reason".to_string(),
                        json!({
                            "type": "string",
                            "enum": SUPPRESSION_REASONS,
                            "description": "The reason code (default opt_out).",
                        }),
                    );
                    props.insert(
                        "idempotency_key".to_string(),
                        json!({
                            "type": "string",
                            "description": "A caller-supplied key to make a retried call \
                                safe; a fresh one is generated when omitted."
                        }),
                    );
                    props
                },
                &["note"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let subject = subject_from(&args)?;
                    let channel = match opt_str(&args, "channel") {
                        Some(c) => {
                            validate_enum(c, &CHANNELS, "channel")?;
                            Some(c)
                        }
                        None => None,
                    };
                    let purpose = match opt_str(&args, "purpose") {
                        Some(p) => {
                            validate_enum(p, &PURPOSES, "purpose")?;
                            Some(p)
                        }
                        None => None,
                    };
                    let note = req_str(&args, "note")?;
                    let reason = opt_str(&args, "reason").unwrap_or("opt_out");
                    validate_enum(reason, &SUPPRESSION_REASONS, "reason")?;
                    let key = idempotency_key(&args);
                    let mut event = json!({
                        "action": "suppressed",
                        "reason": reason,
                        "source": {
                            "system": "operator_console",
                            "record_id": format!("mcp:{key}")
                        },
                        "captured_at": now_iso(),
                        "actor": operator_actor(&ctx),
                        "note": note,
                        "idempotency_key": format!("mcp:{key}"),
                    });
                    if let Some(c) = channel {
                        event["channel"] = json!(c);
                    }
                    if let Some(p) = purpose {
                        event["purpose"] = json!(p);
                    }
                    let body = json!({ "subject": subject, "event": event });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        "/suppression-events",
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 7 ── record_consent_proof ───────────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_record_consent_proof",
                "Records proof that a person agreed, with the exact wording and the evidence \
                 reference. A suppressed person stays blocked (the answer carries \
                 still_suppressed).",
            )
            .schema(object_schema(
                {
                    let mut props = with_subject_properties(serde_json::Map::new());
                    props.insert(
                        "channel".to_string(),
                        json!({
                            "type": "string",
                            "enum": CHANNELS,
                            "description": "The channel this consent covers."
                        }),
                    );
                    props.insert(
                        "purpose".to_string(),
                        json!({
                            "type": "string",
                            "enum": PURPOSES,
                            "description": "The purpose this consent covers."
                        }),
                    );
                    props.insert(
                        "wording_version".to_string(),
                        json!({
                            "type": "string",
                            "description": "The version label of the wording shown."
                        }),
                    );
                    props.insert(
                        "wording_text".to_string(),
                        json!({
                            "type": "string",
                            "description": "The exact wording the person agreed to."
                        }),
                    );
                    props.insert(
                        "evidence_reference".to_string(),
                        json!({
                            "type": "string",
                            "description": "A reference to where the evidence of agreement \
                                is kept."
                        }),
                    );
                    props.insert(
                        "captured_at".to_string(),
                        json!({
                            "type": "string",
                            "description": "When the agreement happened, RFC3339 (default \
                                now)."
                        }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({
                            "type": "string",
                            "description": "An optional note about this grant."
                        }),
                    );
                    props.insert(
                        "idempotency_key".to_string(),
                        json!({
                            "type": "string",
                            "description": "A caller-supplied key to make a retried call \
                                safe; a fresh one is generated when omitted."
                        }),
                    );
                    props
                },
                &[
                    "channel",
                    "purpose",
                    "wording_version",
                    "wording_text",
                    "evidence_reference",
                ],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let subject = subject_from(&args)?;
                    let channel = req_str(&args, "channel")?;
                    validate_enum(channel, &CHANNELS, "channel")?;
                    let purpose = req_str(&args, "purpose")?;
                    validate_enum(purpose, &PURPOSES, "purpose")?;
                    let wording_version = req_str(&args, "wording_version")?;
                    let wording_text = req_str(&args, "wording_text")?;
                    let evidence_reference = req_str(&args, "evidence_reference")?;
                    let captured_at = match opt_str(&args, "captured_at") {
                        Some(s) => {
                            rfc3339("captured_at", s)?;
                            s.to_string()
                        }
                        None => now_iso(),
                    };
                    let key = idempotency_key(&args);
                    let mut event = json!({
                        "action": "granted",
                        "channel": channel,
                        "purpose": purpose,
                        "basis": "manual_with_evidence",
                        "source": {
                            "system": "operator_console",
                            "record_id": format!("mcp:{key}")
                        },
                        "wording": { "version": wording_version, "text": wording_text },
                        "captured_at": captured_at,
                        "actor": operator_actor(&ctx),
                        "evidence": { "reference": evidence_reference },
                        "idempotency_key": format!("mcp:{key}"),
                    });
                    if let Some(note) = opt_str(&args, "note") {
                        event["note"] = json!(note);
                    }
                    let body = json!({ "subject": subject, "event": event });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        "/consent-events",
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 8 ── lift_suppression (ADMIN ONLY) ──────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_lift_suppression",
                "Administrator action: lifts a suppression by a deliberate decision with \
                 evidence, so the person can be contacted again.",
            )
            .min_role(Role::Admin)
            .schema(object_schema(
                {
                    let mut props = with_subject_properties(serde_json::Map::new());
                    props.insert(
                        "supersedes".to_string(),
                        json!({
                            "type": "string",
                            "description": "The id of the suppression event this lifts."
                        }),
                    );
                    props.insert(
                        "lift".to_string(),
                        json!({
                            "type": "string",
                            "enum": LIFTS,
                            "description": "Why the suppression is being lifted."
                        }),
                    );
                    props.insert(
                        "evidence_reference".to_string(),
                        json!({
                            "type": "string",
                            "description": "A reference to where the evidence for the lift \
                                is kept."
                        }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({
                            "type": "string",
                            "description": "Why this lift is being recorded."
                        }),
                    );
                    props.insert(
                        "idempotency_key".to_string(),
                        json!({
                            "type": "string",
                            "description": "A caller-supplied key to make a retried call \
                                safe; a fresh one is generated when omitted."
                        }),
                    );
                    props
                },
                &["supersedes", "lift", "evidence_reference", "note"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let subject = subject_from(&args)?;
                    let supersedes = req_uuid(&args, "supersedes")?;
                    let lift = req_str(&args, "lift")?;
                    validate_enum(lift, &LIFTS, "lift")?;
                    let evidence_reference = req_str(&args, "evidence_reference")?;
                    let note = req_str(&args, "note")?;
                    let key = idempotency_key(&args);
                    let event = json!({
                        "action": "unsuppressed",
                        "lift": lift,
                        "supersedes": supersedes,
                        "evidence": { "reference": evidence_reference },
                        "note": note,
                        "source": {
                            "system": "operator_console",
                            "record_id": format!("mcp:{key}")
                        },
                        "actor": operator_actor(&ctx),
                        "captured_at": now_iso(),
                        "idempotency_key": format!("mcp:{key}"),
                    });
                    let body = json!({ "subject": subject, "event": event });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        "/suppression-events",
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 9 ── export_member_consent (ADMIN ONLY) ─────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::read(
                "incentiveswift_export_member_consent",
                "Administrator export of everything the consent registry holds about one \
                 member.",
            )
            .min_role(Role::Admin)
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "identity_id".to_string(),
                        json!({
                            "type": "string",
                            "description": "The member's identity id in the consent registry."
                        }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({
                            "type": "string",
                            "description": "The reason for this export, recorded in the \
                                audit trail."
                        }),
                    );
                    props
                },
                &["identity_id", "note"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let id = req_uuid(&args, "identity_id")?;
                    let note = req_str(&args, "note")?;
                    let body = json!({ "note": note });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        &format!("/identities/{id}/export"),
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 10 ── set_legal_hold (ADMIN ONLY) ────────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_set_legal_hold",
                "Administrator action: places a legal hold on one member, so their data cannot \
                 be erased while the hold is active.",
            )
            .min_role(Role::Admin)
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "identity_id".to_string(),
                        json!({
                            "type": "string",
                            "description": "The member's identity id in the consent registry."
                        }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({
                            "type": "string",
                            "description": "Why this hold is being placed."
                        }),
                    );
                    props
                },
                &["identity_id", "note"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let id = req_uuid(&args, "identity_id")?;
                    let note = req_str(&args, "note")?;
                    let body = json!({ "note": note });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        &format!("/identities/{id}/legal-holds"),
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 11 ── release_legal_hold (ADMIN ONLY) ────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_release_legal_hold",
                "Administrator action: releases a legal hold, so the member's data can be \
                 erased again once requested.",
            )
            .min_role(Role::Admin)
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "hold_id".to_string(),
                        json!({ "type": "string", "description": "The legal hold's id." }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({
                            "type": "string",
                            "description": "Why this hold is being released."
                        }),
                    );
                    props
                },
                &["hold_id", "note"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let id = req_uuid(&args, "hold_id")?;
                    let note = req_str(&args, "note")?;
                    let body = json!({ "note": note });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        &format!("/legal-holds/{id}/release"),
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 12 ── request_erasure (ADMIN ONLY) ───────────────────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::write(
                "incentiveswift_request_erasure",
                "Asks for a member's personal data to be erased. It does NOT erase by itself — \
                 a second administrator's credential must approve it.",
            )
            .min_role(Role::Admin)
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "identity_id".to_string(),
                        json!({
                            "type": "string",
                            "description": "The member's identity id in the consent registry."
                        }),
                    );
                    props.insert(
                        "note".to_string(),
                        json!({ "type": "string", "description": "Why this erasure is being requested." }),
                    );
                    props
                },
                &["identity_id", "note"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let id = req_uuid(&args, "identity_id")?;
                    let note = req_str(&args, "note")?;
                    let body = json!({ "note": note });
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Primary,
                        reqwest::Method::POST,
                        &format!("/identities/{id}/erasure-requests"),
                        None,
                        Some(&body),
                    )
                    .await
                })
            },
        );
    }

    // 13 ── approve_erasure (ADMIN ONLY, destructive) ─────────────────────────
    {
        let pool = pool.clone();
        reg = reg.with_fn(
            ToolSpec::destructive(
                "incentiveswift_approve_erasure",
                "ADMIN ONLY: approves a pending erasure with the workspace's second (approver) \
                 consent credential. The credential that requested it can never approve it. \
                 Erasure is irreversible.",
            )
            .min_role(Role::Admin)
            .schema(object_schema(
                {
                    let mut props = serde_json::Map::new();
                    props.insert(
                        "request_id".to_string(),
                        json!({ "type": "string", "description": "The erasure request's id." }),
                    );
                    props
                },
                &["request_id"],
            )),
            move |ctx, args| {
                let pool = pool.clone();
                Box::pin(async move {
                    let account = account_of(&ctx)?;
                    let request_id = req_uuid(&args, "request_id")?;
                    let Some(approver_token) = credential_in_slot(
                        &pool,
                        account,
                        CredentialSlot::Approver.tenant_settings_key(),
                    )
                    .await
                    else {
                        return Err(ToolError::Invalid(
                            CredentialSlot::Approver.missing_message(),
                        ));
                    };
                    let primary_token = credential_in_slot(
                        &pool,
                        account,
                        CredentialSlot::Primary.tenant_settings_key(),
                    )
                    .await;
                    if primary_token.as_deref() == Some(approver_token.as_str()) {
                        return Err(ToolError::Invalid(
                            "The approver credential must be a different consent credential \
                             from the one that records consent."
                                .into(),
                        ));
                    }
                    forward(
                        &pool,
                        account,
                        CredentialSlot::Approver,
                        reqwest::Method::POST,
                        &format!("/erasure-requests/{request_id}/approve"),
                        None,
                        None,
                    )
                    .await
                })
            },
        );
    }

    reg
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;

    #[test]
    fn map_upstream_translates_status_codes() {
        let ok = json!({ "identity_id": "abc" });
        assert_eq!(map_upstream(200, &ok).unwrap(), ok);

        assert_eq!(
            map_upstream(404, &json!({})).unwrap_err(),
            ToolError::NotFound
        );

        let forbidden =
            json!({ "error": { "code": "forbidden", "message": "Only an admin may do this." } });
        assert_eq!(
            map_upstream(403, &forbidden).unwrap_err(),
            ToolError::Forbidden("Only an admin may do this.".into())
        );

        let conflict =
            json!({ "error": { "code": "suppressed", "message": "The person opted out." } });
        assert_eq!(
            map_upstream(409, &conflict).unwrap_err(),
            ToolError::Invalid("The person opted out.".into())
        );

        let down = json!({ "error": { "code": "unavailable", "message": "Try again shortly." } });
        assert_eq!(
            map_upstream(503, &down).unwrap_err(),
            ToolError::Unavailable("Try again shortly.".into())
        );

        // A 500 that happens to look like a success body still refuses, with the fallback
        // sentence — a non-2xx answer must never become `Ok`.
        let looks_ok = json!({ "identity_id": "abc" });
        assert_eq!(
            map_upstream(500, &looks_ok).unwrap_err(),
            ToolError::Unavailable("The consent service refused the request.".into())
        );
    }

    #[test]
    fn subject_from_accepts_exactly_one_form() {
        let id = Uuid::new_v4();
        let by_id = subject_from(&json!({ "identity_id": id.to_string() })).unwrap();
        assert_eq!(by_id, json!({ "identity_id": id }));

        let by_kind = subject_from(&json!({ "kind": "email", "value": "a@b.com" })).unwrap();
        assert_eq!(
            by_kind,
            json!({ "identifier": { "kind": "email", "value": "a@b.com" } })
        );

        assert!(subject_from(&json!({
            "identity_id": id.to_string(),
            "kind": "email",
            "value": "a@b.com",
        }))
        .is_err());
        assert!(subject_from(&json!({})).is_err());
        assert!(subject_from(&json!({ "kind": "not_a_kind", "value": "x" })).is_err());
    }

    #[test]
    fn check_body_requires_channel_and_purpose_and_omits_absent_correlation_key() {
        let id = Uuid::new_v4();
        let body = check_body(&json!({
            "identity_id": id.to_string(),
            "channel": "email",
            "purpose": "marketing",
        }))
        .unwrap();
        assert_eq!(body["channel"], "email");
        assert_eq!(body["purpose"], "marketing");
        assert!(body.get("correlation_key").is_none());

        assert!(
            check_body(&json!({ "identity_id": id.to_string(), "purpose": "marketing" })).is_err()
        );
        assert!(check_body(&json!({ "identity_id": id.to_string(), "channel": "email" })).is_err());

        let with_key = check_body(&json!({
            "identity_id": id.to_string(),
            "channel": "email",
            "purpose": "marketing",
            "correlation_key": "abc",
        }))
        .unwrap();
        assert_eq!(with_key["correlation_key"], "abc");
    }

    /// A lazy pool with a well-formed URL is enough — nothing connects while the registry is
    /// built or its specs inspected (same trick as `mcp::tests::one_page_lists_every_tool`).
    fn test_state() -> AppState {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgresql://incentiveswift@localhost/incentiveswift")
            .expect("lazy pool");
        let config = std::sync::Arc::new(crate::config::AppConfig {
            database_url: String::new(),
            migration_database_url: String::new(),
            redis_url: String::new(),
            host: String::new(),
            port: 0,
            aes_encryption_key: String::new(),
            db_min_connections: 1,
            jwt_secret: String::new(),
            db_max_connections: 1,
            internal_sync_key: String::new(),
            coreswift_url: String::new(),
            funnelswift_url: String::new(),
            allowed_origins: vec![],
            body_read_deadline_secs: 30,
            stripe_webhook_tolerance_secs: 300,
            telnyx_public_key: None,
            telnyx_signature_tolerance_secs: 300,
        });
        AppState {
            db: pool.clone(),
            pool: pool.clone(),
            config,
            http_client: reqwest::Client::new(),
            login_throttle: crate::login_throttle::LoginThrottle::new(pool),
            r2: None,
        }
    }

    // `Registry::page` in this door's pinned `mcp-door` revision lists every tool regardless of
    // role (the role gate lives in the transport's `tools/call`, not in paging) — so the
    // admin-only boundary is asserted directly on each spec's `min_role` via `Registry::get`.
    #[tokio::test]
    async fn admin_only_tools_require_admin_role() {
        let reg = register(Registry::new(), &test_state());
        for name in [
            "incentiveswift_lift_suppression",
            "incentiveswift_export_member_consent",
            "incentiveswift_set_legal_hold",
            "incentiveswift_release_legal_hold",
            "incentiveswift_request_erasure",
            "incentiveswift_approve_erasure",
        ] {
            let spec = reg
                .get(name)
                .unwrap_or_else(|| panic!("{name} must be registered"))
                .spec();
            assert_eq!(spec.min_role, Role::Admin, "{name} must be admin-only");
        }
        for name in [
            "incentiveswift_find_member",
            "incentiveswift_get_member_consent",
            "incentiveswift_get_consent_timeline",
            "incentiveswift_check_contact_permission",
            "incentiveswift_check_contacts_batch",
            "incentiveswift_record_opt_out",
            "incentiveswift_record_consent_proof",
        ] {
            let spec = reg
                .get(name)
                .unwrap_or_else(|| panic!("{name} must be registered"))
                .spec();
            assert_eq!(
                spec.min_role,
                Role::Workspace,
                "{name} must not require admin"
            );
        }
    }
}
