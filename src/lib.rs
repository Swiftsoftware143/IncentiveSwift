//! This library serves as the main crate for IncentiveSwift.
#![allow(unused_variables, dead_code)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::redundant_locals)]
#![allow(clippy::doc_lazy_continuation)]
#![allow(clippy::if_same_then_else)]
#![allow(clippy::collapsible_match)]
#![allow(clippy::needless_borrows_for_generic_args)]
#![allow(clippy::type_complexity)]
#![allow(clippy::incompatible_msrv)]
#![allow(non_snake_case)]
//!
//! Integration tests use `incentiveswift_api::*` to access public types and functions.
//! Keep the module structure identical to main.rs so tests can reference everything.

pub mod access;
/// The fleet-standard auth boundary the canonical `integration_schema` module reads (`AuthUser`
/// with `is_admin`, accepting an admin session OR the admin's API key).
pub mod auth;

/// The describe config for `GET /api/v1/integration/schema` (CoreSwift data-mapping spec
/// 2026-11-13 §2). This is the ONE app-specific datum the byte-identical
/// `crate::integration_schema` module reads.
pub const SCHEMA: &integration_schema::AppSchema = &integration_schema::AppSchema {
    app: "incentiveswift",
    version: 1,
    entities: &[
        integration_schema::EntityConfig {
            key: "contacts",
            label: "Contacts",
            table: "contacts",
        },
        integration_schema::EntityConfig {
            key: "members",
            label: "Members",
            table: "loyalty_members",
        },
        integration_schema::EntityConfig {
            key: "entries",
            label: "Campaign entries",
            table: "entries",
        },
    ],
};
// The ONE mint of a self-serve signup unit (kanban t_3724204f): the signup door and the FunnelSwift
// tag door both call `account_mint::mint_account`.
pub mod account_claim;
pub mod account_mint;
// The FunnelSwift affiliate receiver and the upgrade event it pays (kanban t_0349df76,
// /opt/swift/docs/affiliate-target-app-integration-20261211.md). Behind `account_mint` because a
// provisioned account is minted by that ONE writer, exactly as the signup door mints one.
pub mod affiliate_provision;
// Billing is also compiled into the LIB since 2026-10-01: the self-signup handler lives in
// `handlers` (a lib module) and now MINTS a credential with `billing::webhooks::generate_temp_password`
// — one generator, not a second copy of the charset. It was previously declared only in `main.rs`, so
// the lib could not see it and `cargo check` said "cannot find `billing` in `crate`".
pub mod actions;
pub mod anti_fraud;
pub mod billing;
pub mod body_deadline;
pub mod campaign_clock;
pub mod campaign_emails;
pub mod campaign_gallery;
pub mod campaign_gallery_page;
pub mod campaign_gallery_photo;
/// Automatic participation reward for a judged photo contest (kanban t_5952bfee).
pub mod campaign_participation;
pub mod campaign_path;
pub mod campaign_paths;
pub mod campaign_redirects;
pub mod campaign_rules;
pub mod captcha;
pub mod consent_capture;
pub mod consent_check;
pub mod consent_push;
pub mod module_registry;
/// The branded page a PAUSED campaign's public link answers instead of a dead end
/// (kanban t_3afd8d6a).
pub mod paused_page;
pub mod play_page;
pub mod private_email;
pub mod public_badge;
pub mod quiz_defs;
pub mod quiz_delivery;
pub mod quiz_fields;
pub mod quiz_player;
pub mod r2_storage;
pub mod referral_engine;
pub mod referral_vesting;
pub mod short_paths;

pub mod branding;
pub mod compliance;
pub mod config;
/// The consent/suppression/identity tool set for `mcp`'s door (kanban t_be0695a8). Declared here
/// as well as in `main.rs` so the lib and bin carry the same module tree.
pub mod consent_mcp;
pub mod custom_site;
pub mod db;
pub mod delivery;
mod email;
mod email_provider;
mod email_queue;
pub mod embed;
pub mod error;
pub mod features;
pub mod handlers;
pub mod image_store;
/// Fleet-canonical `GET /api/v1/integration/schema` describe module (CoreSwift data-mapping spec
/// 2026-11-13 §2). Byte-identical across every SwiftSoftware app; only the `EntitySpec` list in
/// `handlers::integration_schema` and the route registration in `main.rs` are app-specific.
pub mod integration_schema;
pub mod iqs_validation;
/// The in-store tablet kiosk (kanban t_3afd8d6a). Declared here as well as in `main.rs` so the lib
/// and bin carry the same module tree — the MCP door's `list_tablets` tool calls its shared read.
pub mod kiosk;
/// Account-level LIBRARY BANKS (kanban t_86868d36): questions, media, messages, destinations,
/// plus the sender identity. Declared here as well as in `main.rs` so the lib and bin carry the
/// same module tree — the MCP door's library tools call the same functions.
pub mod library;
mod lifecycle_emails;
mod login_throttle;
/// The shared Mailgun account cap guard (fleet rule 2026-12-29): the rolling-hour ceiling and the
/// provider-STOP pause that keep one app from spending the account-wide 100/hour budget.
pub mod mail_cap;
/// The MCP door (10 read-only tools over the customer's own data, scoped to the account that owns
/// the key). Declared here as well as in `main.rs` so the lib and bin carry the same module tree.
pub mod mcp;
pub mod mechanics;
/// Three selectable payment-processor slots + one active per workspace (kanban t_0ad5f2d3).
pub mod payment_processors;
// Attribution for a workspace a test harness mints through the public signup
// (`X-Swift-Harness`, kanban t_4a744754). Declared here as well as in `main.rs` because the
// integration tests build the LIB, and the module structure of the two must stay identical.
pub mod probe_harness;
// Declared here as well as in `main.rs` for the same reason: the lib and the bin must carry the
// same module tree.
mod credential_watch;
pub mod email_throttle;
/// The workspace reward bank: define a reward and its delivery ONCE, reference it from campaigns
/// (kanban t_bdb1eb18).
pub mod rewards;
pub mod secret_box;
pub mod security;
/// BYO-Telnyx-key inbound: the workspace's own account public key (webhook signing key)
/// (kanban t_09bcb6fd).
pub mod sms_byok;
/// SMS opt-out handling: STOP / START / HELP keywords and the do-not-text list (kanban t_2953aded).
pub mod sms_opt_out;
/// The SMS credit wallet: one credit per text, monthly plan grant, rollover cap, BYO Telnyx key
/// (kanban t_3695b751).
pub mod sms_wallet;
mod smtp;
pub mod state;
pub mod subdomains;
pub mod team_ctx;
mod template_render;
pub mod template_types;
pub mod theme;
pub mod workspace_host;
pub mod workspace_redirect;
