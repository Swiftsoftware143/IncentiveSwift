//! SMTP email sender — tenant-aware, reads SMTP config from tenant_settings
//!
//! Each tenant can configure their own SMTP server (host, port, username, password, from address).
//! An account with NO mail server of its own rides the PLATFORM mail service — the app's ONE
//! system-mail path, `email_provider` (`admin_settings.email`, the row the admin Email panel and
//! its test-send use) — so "removed" really means "back on platform mail" (kanban t_2e9117a5).
//!
//!
//! # The recipient side (kanban t_f56f4a79)
//!
//! Both arms refuse a recipient that provably cannot receive mail — RFC 2606 `example.com`/`.net`/
//! `.org` (any subdomain) and the special-use TLDs `.invalid`/`.test`/`.example`/`.local`/
//! `.localhost`, plus a malformed address — BEFORE any socket is opened, via
//! [`crate::security::email_addr::refuse_undeliverable_recipient`] (the same guard
//! `email_provider::deliver` applies on the platform arm). The refusal is an ordinary `Err` whose
//! text starts `recipient-refused:`, so the Settings → Email pane, the queue's `last_error` and
//! the ticker's log line all name WHY instead of reporting a transport failure. Sending anyway is
//! not an option: those domains are reserved precisely so they can never deliver, so the only
//! outcomes are a wasted send and a bounce against the sending reputation.
//! The `smtp_password` scalar is a CREDENTIAL and is stored under this app's `enc:v1:` envelope
//! (kanban t_123b886b): the tenant settings writer seals it, [`open_smtp_password`] is the read
//! half used before lettre ever sees it, and [`seal_legacy_tenant_smtp_passwords`] is the boot half
//! that converges a row arriving plaintext from an older dump. An envelope this deployment cannot
//! open is NEVER handed to the transport — the tenant config is skipped so the send falls back to
//! the system provider instead of authenticating with the envelope.

use lettre::message::header::ContentType;
use lettre::{
    transport::smtp::authentication::Credentials, AsyncSmtpTransport, AsyncTransport, Message,
    Tokio1Executor,
};
use serde_json::Value;
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

/// The `tenant_settings` key carrying a tenant's SMTP password. It is a bare STRING, not a config
/// object, which is why the seal that covers `email_config`/`mailgun_config`/`smtp_config` never
/// covered it.
pub const SMTP_PASSWORD_KEY: &str = "smtp_password";

/// The `tenant_settings` key prefix of the tenant's own mail-server family: exactly the rows
/// [`load_smtp_config`] reads. "Remove my mail server" is therefore "delete my OWN rows under
/// this prefix" (kanban t_2e9117a5) — a purpose-scoped arm, so a removal can never touch an
/// unrelated setting and can never leave half a mail server behind.
pub const MAIL_KEY_PREFIX: &str = "smtp_";

/// SMTP configuration for a tenant
#[derive(Debug, Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub from_email: String,
    pub from_name: Option<String>,
}

/// Open a stored `smtp_password`: an `enc:v1:` value is decrypted with this deployment's master
/// key, a value without the envelope is a legacy plaintext row and passes through unchanged.
pub async fn open_smtp_password(
    pool: &PgPool,
    stored: &str,
) -> Result<String, crate::security::provider_key_crypto::CryptoError> {
    crate::security::provider_key_crypto::decrypt_from_storage(pool, stored).await
}

/// Seal every `tenant_settings.smtp_password` still sitting in the clear.
///
/// The write path seals before it stores, but a row can also arrive plaintext from a database
/// restored out of an older dump — or from a writer added later that forgets. Idempotent; returns
/// the number of rows it had to rewrite.
pub async fn seal_legacy_tenant_smtp_passwords(
    pool: &PgPool,
) -> Result<u64, crate::security::provider_key_crypto::CryptoError> {
    use crate::security::provider_key_crypto;
    let rows: Vec<(Uuid, Value)> =
        sqlx::query_as("SELECT tenant_id, value FROM tenant_settings WHERE key = $1")
            .bind(SMTP_PASSWORD_KEY)
            .fetch_all(pool)
            .await?;
    let mut sealed = 0u64;
    for (tenant_id, value) in rows {
        let Some(current) = value.as_str() else {
            continue;
        };
        if current.is_empty() || provider_key_crypto::is_encrypted(current) {
            continue;
        }
        let envelope = provider_key_crypto::encrypt_for_storage(pool, current).await?;
        sqlx::query(
            "UPDATE tenant_settings SET value = to_jsonb($1::text), updated_at = NOW()
              WHERE tenant_id = $2 AND key = $3",
        )
        .bind(&envelope)
        .bind(tenant_id)
        .bind(SMTP_PASSWORD_KEY)
        .execute(pool)
        .await?;
        sealed += 1;
    }
    Ok(sealed)
}

/// Load SMTP config for a specific tenant account.
///
/// The stored `smtp_password` is opened HERE, before it becomes a lettre credential. This is a LIVE
/// path (the pending-email ticker, lifecycle emails, entry emails and output actions all reach it),
/// so the open is what makes the seal on write safe.
pub async fn load_smtp_config(pool: &PgPool, account_id: Uuid) -> Option<SmtpConfig> {
    let rows = sqlx::query_as::<_, (String, Value)>(
        "SELECT key, value FROM tenant_settings WHERE tenant_id = $1 AND key LIKE 'smtp_%'",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await
    .ok()?;

    let mut config = std::collections::HashMap::new();
    for (key, value) in rows {
        config.insert(key, value);
    }

    let host = config.get("smtp_host")?.as_str()?.trim().to_string();
    if host.is_empty() {
        // A BLANK host is not a mail server (kanban t_2e9117a5). The write gate allows an empty
        // value, so a blank host could be STORED as a PRESENT config (`as_str()` succeeds) and
        // lettre then failed on it: the tenant's mail silently stopped instead of falling back to
        // the platform mailer. Treated as "no tenant mail server of its own" here so such a row
        // can never park a send; the writer refuses to store one in the first place.
        tracing::warn!(%account_id,
            "tenant smtp_host is blank — this send uses the platform mail service");
        return None;
    }
    let username = config.get("smtp_username")?.as_str()?.to_string();
    let stored_password = config.get(SMTP_PASSWORD_KEY)?.as_str()?.to_string();
    let password = match open_smtp_password(pool, &stored_password).await {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(
                error = %e,
                %account_id,
                "tenant smtp_password cannot be opened by this deployment — not handing the \
                 envelope to the SMTP transport (falling back to the system mail provider)"
            );
            return None;
        }
    };
    let from_email = config.get("smtp_from_email")?.as_str()?.to_string();
    let port = config
        .get("smtp_port")
        .and_then(|v| v.as_i64())
        .unwrap_or(587) as u16;
    let from_name = config
        .get("smtp_from_name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Some(SmtpConfig {
        host,
        port,
        username,
        password,
        from_email,
        from_name,
    })
}

// The `provider_keys`-based Mailgun SMTP fallback that used to live here was RETIRED (kanban
// t_2e9117a5): it read a row that does not exist on this app (0 `provider_keys` rows with
// provider='mailgun', measured 2026-10-02) and hardcoded this app's identity, while the LIVE
// system-mail row is `admin_settings.email`. An account with no mail server now rides the
// platform mail service through the app's ONE system-mail path (`email_provider`) instead of
// failing behind a dead source.

/// The transport half of a tenant send: gate the host, build the message, hand it to lettre.
///
/// Split out of [`send_email`] so that the PANEL's test-send (kanban t_ba200ddf) can exercise the
/// tenant's OWN configuration WITHOUT the silent platform fallback — a test that fell through to
/// the platform provider would report on a mail server the operator never configured.
async fn deliver_via(
    pool: &PgPool,
    config: &SmtpConfig,
    to: &str,
    subject: &str,
    body_html: &str,
) -> Result<(), String> {
    // THE RECIPIENT-SIDE GUARD (kanban t_f56f4a79) — the same seam as the platform arm's, on a
    // tenant's own mail server: a recipient that provably cannot receive mail is refused before
    // the dial (no socket is opened for a message that can never arrive).
    let to = crate::security::email_addr::refuse_undeliverable_recipient(to)?;

    // The host is TENANT-SETTABLE (`tenant_settings` keys `smtp_*`, written by
    // `PUT /api/v1/settings`), so it is gated before any socket is opened (kanban t_f3c75b2a):
    // a private/reserved host is refused unless it is the platform's own preset for `smtp`.
    crate::security::webhook_security::gate_provider_endpoint_host(pool, "smtp", &config.host)
        .await
        .map_err(|reason| format!("SMTP host refused by security policy: {}", reason))?;

    // Build the email
    let from_name = config
        .from_name
        .clone()
        .unwrap_or_else(|| "IncentiveSwift".to_string());
    let email = Message::builder()
        .from(
            format!("{} <{}>", from_name, config.from_email)
                .parse()
                .map_err(|e: lettre::address::AddressError| {
                    format!("Invalid from address: {}", e)
                })?,
        )
        .to(to.parse().map_err(|e: lettre::address::AddressError| {
            format!("{INVALID_RECIPIENT_PREFIX} {}", e)
        })?)
        .subject(subject)
        .header(ContentType::TEXT_HTML)
        .body(body_html.to_string())
        .map_err(|e| format!("Failed to build email: {}", e))?;

    // Connect via STARTTLS
    let creds = Credentials::new(config.username.clone(), config.password.clone());

    let label = format!("{}:{}", config.host, config.port);
    let mailer = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)
        .map_err(|e| format!("Invalid SMTP host: {}", e))?
        .port(config.port)
        .credentials(creds)
        // Bounds the TCP CONNECT. On lettre 0.11's tokio1 path this knob is used ONLY for the
        // connect (`client::async_net::try_connect` wraps `socket.connect(addr)` in
        // `tokio::time::timeout`); it does NOT set a read/write timeout on the async stream, so it
        // cannot bound a server that accepts the connection and then says nothing. That half is
        // [`send_with_deadline`]'s job.
        .timeout(Some(TENANT_SMTP_DEADLINE))
        .build();

    // Send, under the same deadline, so the WHOLE dial is bounded (kanban t_05b6efa2).
    send_with_deadline(mailer, email, &label, TENANT_SMTP_DEADLINE).await?;

    Ok(())
}

/// How long ONE tenant SMTP dial may take, end to end: TCP connect, STARTTLS handshake and the
/// SMTP dialogue (banner / EHLO / AUTH / MAIL / RCPT / DATA). The tenant's mail server is a
/// host:port the tenant types into Settings → Email that this box has no control over.
///
/// Why 10 s (kanban t_05b6efa2): it is this app's dominant outbound bound — `delivery/webhook.rs`,
/// `delivery/direct_api/*`, `handlers/sms_handler.rs` and `handlers/provider_keys_handler.rs` all
/// use 10 s; `delivery/output_actions.rs` and `state.rs` use 15 s; `email_provider.rs` 20 s. A mail
/// server that is up answers a banner in well under a second, so 10 s is generous for a real one
/// and is the difference between "the pane answers" and "the pane sits on Sending…".
///
/// Why it takes TWO bounds and not just lettre's `.timeout(...)` (read in the vendored lettre
/// 0.11.23 source): the builder's timeout reaches `AsyncSmtpTransportBuilder::info.timeout` →
/// `E::connect(server, timeout)` → `AsyncNetworkStream::connect_tokio1(..)`, which wraps ONLY
/// `socket.connect(addr)` in `tokio::time::timeout`. The async stream it then builds carries no
/// `set_read_timeout`/`set_write_timeout` (those exist on the SYNC path only, `client/net.rs`), so
/// the dialogue's `conn.read_response().await` is unbounded. The default is `Some(60 s)`
/// (`smtp::DEFAULT_TIMEOUT`): a BLACKHOLED SYN was therefore already answered at ~60 s, while a
/// server that ACCEPTS and then stays silent hung for ever — which is what the pane did (measured
/// pre-change: still pending at t+75 s against a silent sink).
pub const TENANT_SMTP_DEADLINE: Duration = Duration::from_secs(10);

/// Hand the message to lettre under `deadline`, so a server that never answers cannot park the
/// caller. `label` is `host:port`, named in the refusal so an operator — and the ticker's
/// `last_error`, and the console's "Not sent. …" line — reads WHICH server was abandoned.
///
/// Shared by BOTH mail arms — the tenant's own server ([`deliver_via`]) and the PLATFORM
/// `provider = smtp` arm ([`crate::smtp::send_via_smtp`], kanban t_578a587b) — so the two arms
/// cannot drift in wording or in behaviour: one helper, one refusal shape.
pub(crate) async fn send_with_deadline(
    mailer: AsyncSmtpTransport<Tokio1Executor>,
    email: Message,
    label: &str,
    deadline: Duration,
) -> Result<(), String> {
    match tokio::time::timeout(deadline, mailer.send(email)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(format!("SMTP send failed: {}", e)),
        Err(_elapsed) => Err(format!(
            "SMTP send failed: {} did not answer within {}s — the dial was abandoned at the bound \
             (TCP connect, STARTTLS or SMTP dialogue)",
            label,
            deadline.as_secs()
        )),
    }
}

/// Send an email through the account's OWN mail server — ONLY (David, 2026-01-02): with no
/// provider of its own the send is refused with [`NO_SENDING_PROVIDER`] and the queue holds it.
/// (Before this the arm fell back to the platform mail service, kanban t_2e9117a5.)
///
/// The platform arm is [`crate::email::send_email_request`], the app's ONE system-mail path: the
/// `admin_settings.email` row the admin Email settings panel edits and tests. Before this, the
/// fallback read `provider_keys` (`provider = 'mailgun'`) — a row that has never existed on this
/// app (0 rows, measured 2026-10-02) — so "no tenant mail server" did not mean platform mail, it
/// meant `No SMTP configuration found` and a failed send. That is why the panel could not offer a
/// removal (there was nothing to return the account TO) and why queued lifecycle mail was
/// failing. A tenant's own server is still preferred, and is still the only thing this app hands
/// a tenant credential to.
pub async fn send_email(
    pool: &PgPool,
    account_id: Uuid,
    to: &str,
    subject: &str,
    body_html: &str,
) -> Result<(), String> {
    // CAMPAIGN MAIL NEVER RIDES THE PLATFORM SENDER (David, 2026-01-02). A workspace's campaign,
    // lifecycle, winner and reward email leaves through the workspace's OWN provider only: the
    // shared platform sender is for account/system mail (`email::send_email_request`) and must not
    // build a shared sending reputation out of other people's campaigns. No provider -> the send
    // is HELD (email_queue parks the row) and the console says so in words.
    // SEND THROTTLE (David, 2027-01-02): a per-workspace and a per-recipient hourly cap — checked
    // BEFORE the dial, so a capped loop spends nothing. A refusal carries the throttle prefix and
    // the queue PARKS the row (attempts untouched).
    crate::email_throttle::check(pool, account_id, to).await?;
    if let Some(config) = load_smtp_config(pool, account_id).await {
        let result = deliver_via(pool, &config, to, subject, body_html).await;
        if result.is_ok() {
            crate::email_throttle::record(pool, account_id, to).await;
        }
        return result;
    }
    Err(NO_SENDING_PROVIDER.to_string())
}

/// The refusal every campaign-side send gives when the workspace has no sending provider of its
/// own. `email_queue::record_failure` recognises the prefix and PARKS the row (`status = 'held'`)
/// instead of burning its retry budget — the row is not the problem.
pub const NO_SENDING_PROVIDER_PREFIX: &str = "no-sending-provider: ";
pub const NO_SENDING_PROVIDER: &str = "no-sending-provider: this workspace has no email provider      connected — connect your own sending provider in Settings → Email. Nothing was sent from the      shared platform sender.";

/// The answer a tenant test-send gives when the account has no mail server of its own. It names
/// where to fix it, and deliberately says NOTHING about the platform provider: the platform
/// provider is not what this panel is testing (kanban t_ba200ddf).
pub const NO_TENANT_SMTP: &str = "No mail server saved for this account — fill in host, username, \
     from address and password in Settings → Email, save, then test again.";

/// Test the TENANT's OWN mail server, for real: load the tenant config and send one message
/// through it.
///
/// This is the arm `POST /api/v1/settings/email/test` drives (kanban t_ba200ddf). It deliberately
/// does NOT fall back to the platform provider: a test-send that silently used the platform's
/// mailer would answer `success` for a mail server the panel is not showing, which is the
/// "the panel lies" class this route exists to close. The [`SmtpConfig`] returned is the one that
/// ACKNOWLEDGED the message, so the caller can name the host it really used.
pub async fn test_tenant_smtp_config(
    pool: &PgPool,
    account_id: Uuid,
    to_email: &str,
) -> Result<SmtpConfig, String> {
    let config = load_smtp_config(pool, account_id)
        .await
        .ok_or_else(|| NO_TENANT_SMTP.to_string())?;
    deliver_via(
        pool,
        &config,
        to_email,
        "Test email from IncentiveSwift",
        "<h2>Your mail server works</h2><p>IncentiveSwift reached your SMTP server with the \
         credentials saved in Settings → Email and it accepted this message.</p>\
         <p>— IncentiveSwift</p>",
    )
    .await?;
    Ok(config)
}

/// Render {{key}} placeholders from a vars object.
///
/// Double braces ONLY — the vocabulary both admin surfaces advertise. `{{#if key}}…{{/if}}`
/// sections are resolved FIRST (kanban t_cdc24339: a shipped voucher promised a code it does not
/// always have), so copy can carry an optional clause. A leftover is logged by name
/// (`template_render::warn_unsubstituted`) rather than silently mailed: kanban t_e43521d2.
pub fn render_template(template: &str, vars: &serde_json::Value) -> String {
    let mut result = crate::template_render::resolve_sections(template, vars);
    if let Some(obj) = vars.as_object() {
        for (key, value) in obj {
            let placeholder = format!("{{{{{}}}}}", key);
            let replacement = match value {
                serde_json::Value::String(sv) => sv.clone(),
                other => other.to_string(),
            };
            result = result.replace(&placeholder, &replacement);
        }
    }
    crate::template_render::warn_unsubstituted(&result, "email template (sender)");
    result
}

/// The error text [`send_template_by_type`] returns when the row's `template_type` matches no
/// template. PUBLIC because it is one of the two pieces of vocabulary the ticker's fairness rule
/// classifies on (kanban t_96695538): a missing template is a property of the ROW, so it must not
/// defer the account's other rows. Kept as a const so the producer and the classifier cannot drift.
pub const NO_TEMPLATE_PREFIX: &str = "No email template found for type";

/// The error text [`deliver_via`] (and `crate::smtp::send_via_smtp`) returns for a recipient lettre
/// cannot parse. ROW-scoped for the same reason: the next row may be a perfectly good address.
pub const INVALID_RECIPIENT_PREFIX: &str = "Invalid to address:";

/// THE selection rule for "the template of this type, for this account" — the only
/// place in the app that decides it (kanban t_0fb81177).
///
/// Before this, the app had TWO answers to the same question and they disagreed:
/// * `delivery::sender` used the predicate below;
/// * `email::send_template_email` used `WHERE template_type = $1 AND (aid IS NULL OR
///   is_default = true) ORDER BY is_default ASC, created_at DESC` — it took NO account
///   argument at all, so every tenant's mail was rendered from one shared row.
///
/// MEASURED on the live DB (59 rows, all `aid IS NULL AND is_default = true`), by running both
/// predicates over the real `welcome` row UNIONed with the exact shapes
/// `POST /api/v1/email-templates` can create:
///
/// | row shape                              | old predicate    | new predicate (for tenant B) |
/// |----------------------------------------|------------------|------------------------------|
/// | `aid IS NULL, is_default = true`       | matches          | matches (fleet default)      |
/// | `aid = T,     is_default = false`      | EXCLUDED (dead)  | matches for T only           |
/// | `aid = T,     is_default = true`       | matches for ALL  | matches for T only           |
///
/// * the third row is the leak: with the account never consulted, tenant T's own
///   `is_default = true` row is selected for EVERY tenant (measured: asked for tenant B, the
///   old predicate answered `BBB-TENANT-A-FLAGGED-DEFAULT`), and `is_default ASC` put it
///   ahead of the fleet default.
/// * the second row is the same defect's other face: every template created through the
///   console lands `aid = <the tenant>, is_default = false` (the console never sends the
///   field), and the old predicate EXCLUDED it — so a tenant's own template was dead for
///   its own author as well.
///
/// `account_id = None` (a caller with no account in hand) therefore degrades to the
/// fleet-wide default, never to "whatever sorts first".
///
/// The ordering's first term is `aid IS NOT NULL AND aid = $2`, NOT `aid = $2`: for the
/// fleet-wide row `$2 = <a real account>` makes `aid = $2` NULL, and `ORDER BY ... DESC` puts
/// NULLs FIRST by default, so the fleet default would have outranked the account's OWN row
/// (measured: with `(aid = $2) DESC` the pick for the very tenant that owns the row was still
/// the fleet default). The `IS NOT NULL` guard makes the term a real boolean.
pub async fn load_template_by_type(
    pool: &PgPool,
    account_id: Option<Uuid>,
    template_type: &str,
) -> Result<Option<SelectedTemplate>, sqlx::Error> {
    sqlx::query_as::<_, SelectedTemplate>(
        "SELECT subject, body, html_body FROM email_templates
         WHERE template_type = $1 AND (aid = $2 OR (aid IS NULL AND is_default = true))
         ORDER BY (aid IS NOT NULL AND aid = $2) DESC, is_default DESC, created_at DESC
         LIMIT 1",
    )
    .bind(template_type)
    .bind(account_id)
    .fetch_optional(pool)
    .await
}

/// The three body columns of a selected template. `html_body` being present IS the
/// "this row is HTML" flag — `email_templates` has no `is_html` column.
#[derive(Debug, sqlx::FromRow)]
pub struct SelectedTemplate {
    pub subject: Option<String>,
    pub body: Option<String>,
    pub html_body: Option<String>,
}

/// Load an email template by type for the given account (account override first,
/// then global default), render vars, and send via the tenant's SMTP.
/// Returns Err if no template exists for that type OR no SMTP is configured.
///
/// # Branding (kanban t_bf8a2c58)
///
/// This is the QUEUED funnel: `email_queue::flush_account_batch` drains `pending_emails` through
/// it, and the entry/winner lifecycle mail reaches it directly. Until 2026-10-24 it rendered the
/// template row and handed the bytes straight to [`send_email`] — it never loaded
/// `crate::branding` and never painted a header — so a lifecycle or campaign message carried NO
/// logo and NO name for ANY account, not even one that had uploaded its own logo and name, while the
/// Email branding card promised the opposite ("your logo and name … on every message your customers
/// receive").
///
/// It now applies the SAME rule as the transactional funnel (`crate::email::send_template_email`)
/// through the SAME helpers in `crate::branding`, so the two cannot drift:
/// * the merge fields follow the account's STORED document (`logo_is_own`/`brand_is_own` answer
///   "no" for anything this app supplied);
/// * the header follows the stored document, or this app's own name and wordmark when the account
///   has configured none ([`crate::branding::effective_branding`]).
///
/// The tenant/transport resolution is untouched: [`send_email`] still prefers the account's own
/// mail server and falls back to the platform provider. This is the header bytes only.
pub async fn send_template_by_type(
    pool: &PgPool,
    account_id: Uuid,
    to: &str,
    template_type: &str,
    vars: &serde_json::Value,
) -> Result<(), String> {
    let row = load_template_by_type(pool, Some(account_id), template_type)
        .await
        .map_err(|e| format!("DB error loading template: {e}"))?
        .ok_or_else(|| format!("{NO_TEMPLATE_PREFIX} '{template_type}'"))?;

    // The account's stored branding decides the MERGE FIELDS; the header is painted with the stored
    // document or this app's own identity when there is none.
    let stored_branding = crate::branding::load(pool, account_id).await;
    let branding = crate::branding::effective_branding(stored_branding.clone());
    let mut vars = vars.clone();
    crate::email::bind_app_fields(&mut vars);
    crate::branding::bind_branding(&mut vars, stored_branding.as_ref());
    let vars = &vars;

    let subject = row
        .subject
        .unwrap_or_else(|| format!("IncentiveSwift: {}", template_type));
    // Prefer html_body, fall back to body
    let body = row.html_body.or(row.body).unwrap_or_default();
    let subject = render_template(&subject, vars);
    let body = render_template(&body, vars);
    // `{{terms}}` / `{{legal}}` merge fields resolve at render time through the ONE legal resolver
    // (account default -> pre-populated sample), keyed by the reward type the vars name.
    let rt_src = vars
        .get("reward_type")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| vars.get("prize_name").and_then(|v| v.as_str()))
        .or_else(|| vars.get("reward_name").and_then(|v| v.as_str()));
    let rt = rt_src.and_then(crate::rewards::terms::reward_type_of);
    let subject =
        crate::rewards::terms::resolve_legal_tokens(pool, Some(account_id), rt, &subject).await;
    let body = crate::rewards::terms::resolve_legal_tokens(pool, Some(account_id), rt, &body).await;

    // A queued row carries ONE body column and [`send_email`] puts it in both parts, so the header
    // is painted onto that body once and both parts of the message inherit it. An empty/body-less
    // row is turned into an escaped HTML block by the helper, so it can still carry the wordmark.
    let (_, body) = crate::branding::with_branding_header(Some(&branding), String::new(), body);

    send_email(pool, account_id, to, &subject, &body).await
}

#[cfg(test)]
mod queued_branding_tests {
    use super::*;

    /// The composition `send_template_by_type` uses, without a database: bind the app-wide fields,
    /// bind the branding merge fields from the STORED document, render, paint the header.
    fn render_queued(stored: Option<crate::branding::Branding>, template: &str) -> (String, Value) {
        let branding = crate::branding::effective_branding(stored.clone());
        let mut vars = serde_json::json!({ "first_name": "Ada" });
        crate::email::bind_app_fields(&mut vars);
        crate::branding::bind_branding(&mut vars, stored.as_ref());
        let body = render_template(template, &vars);
        let (_, body) = crate::branding::with_branding_header(Some(&branding), String::new(), body);
        (body, vars)
    }

    /// THE defect this card exists for (kanban t_bf8a2c58): the queued/lifecycle funnel handed the
    /// rendered template straight to `send_email`, so a lifecycle or campaign message carried NO
    /// header for ANY account — not even one with a logo of its own. An unbranded account must get
    /// this app's own wordmark, exactly as the transactional funnel does.
    #[test]
    fn a_queued_body_for_an_unbranded_account_opens_with_the_apps_wordmark() {
        let (body, vars) = render_queued(None, "<p>Hi {{first_name}}</p>");
        // The wordmark must OPEN the message body — it is no longer the first byte of the string,
        // because the header now sits INSIDE a real document (see `branding::place_header`, live
        // measurement 2026-11-01) instead of in front of a fragment. Assert the doc and the order.
        assert!(body.starts_with("<!DOCTYPE html>"), "{body}");
        let body_at = body.find("<body").expect("a document must carry a body");
        let mark_at = body
            .find("<div style=\"text-align:center")
            .expect("the app wordmark must be painted");
        assert!(
            mark_at > body_at,
            "the wordmark must be inside <body>: {body}"
        );
        assert!(
            body.contains("src=\"https://app.incentiveswift.com/logo.png\""),
            "the app wordmark must be absolute: {body}"
        );
        assert!(body.contains("alt=\"IncentiveSwift\""));
        assert!(body.contains("Hi Ada"));
        // the merge fields follow the STORED document: nothing of the account's own
        assert_eq!(vars["brand_is_own"], serde_json::json!("no"));
        assert_eq!(vars["logo_is_own"], serde_json::json!("no"));
        assert_eq!(vars["app_name"], serde_json::json!("IncentiveSwift"));
        assert_eq!(
            vars["login_url"],
            serde_json::json!("https://app.incentiveswift.com")
        );
    }

    /// The other direction: an account that HAS uploaded a logo gets ITS logo, name and colour in
    /// the queued mail — and the merge fields say the header is its own.
    #[test]
    fn a_queued_body_for_a_branded_account_carries_its_own_logo_and_name() {
        let stored = Some(crate::branding::Branding {
            brand_name: "Acme Rewards".to_string(),
            brand_color: "#0ea5e9".to_string(),
            logo_url: "/api/v1/branding/logo/abc?v=7".to_string(),
        });
        let (body, vars) = render_queued(
            stored,
            "<p>Hi {{first_name}} — {{brand_name}} / {{logo_is_own}} / {{brand_is_own}}</p>",
        );
        assert!(
            body.contains("https://app.incentiveswift.com/api/v1/branding/logo/abc?v=7"),
            "{body}"
        );
        assert!(body.contains("border-top:3px solid #0ea5e9"));
        assert!(body.contains("Acme Rewards / yes / yes"));
        assert!(!body.contains("https://app.incentiveswift.com/logo.png"));
        assert_eq!(vars["brand_is_own"], serde_json::json!("yes"));
    }

    /// A queued row whose template printed the app-wide fields must not mail braces
    /// (kanban t_2349e6ce on the transactional side; the same rule here).
    #[test]
    fn a_queued_template_can_print_the_app_wide_merge_fields() {
        let (body, _) = render_queued(None, "<a href=\"{{login_url}}\">{{app_name}}</a>");
        assert!(body.contains("href=\"https://app.incentiveswift.com\""));
        assert!(body.contains(">IncentiveSwift</a>"));
        assert!(!body.contains("{{"));
    }
}

#[cfg(test)]
mod smtp_deadline_tests {
    use super::*;
    use lettre::message::Mailbox;
    use tokio::net::TcpListener;

    /// The case the tenant dial had to be fixed for (kanban t_05b6efa2): a server that ACCEPTS the
    /// TCP connection and then sends nothing — no banner, no RST. lettre's own `.timeout(...)` does
    /// NOT bound that on the tokio1 path (it only bounds the connect), so without the wrapper in
    /// `send_with_deadline` this dial never returns. The sink is a real socket; the bound is
    /// shortened so the test stays fast.
    #[tokio::test]
    async fn a_silent_sink_is_abandoned_at_the_deadline() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        crate::db::spawn_service(async move {
            // Accept, hold the socket open, never write: the "accepts and says nothing" sink.
            if let Ok((stream, _)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(60)).await;
                drop(stream);
            }
        });

        let from: Mailbox = "probe@example.com".parse().unwrap();
        let to: Mailbox = "probe@example.com".parse().unwrap();
        let email = Message::builder()
            .from(from)
            .to(to)
            .subject("probe")
            .body("probe".to_string())
            .unwrap();
        let mailer = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
            .port(port)
            .timeout(Some(Duration::from_millis(200)))
            .build();

        let started = std::time::Instant::now();
        let err = send_with_deadline(
            mailer,
            email,
            "127.0.0.1:silent-sink",
            Duration::from_millis(400),
        )
        .await
        .expect_err("a silent sink is not a delivered message");
        assert!(
            err.contains("did not answer within"),
            "the refusal must name the bound, got: {err}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the dial was not bounded: {:?}",
            started.elapsed()
        );
    }
}
