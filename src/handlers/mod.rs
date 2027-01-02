//! Handlers for each API endpoint.

pub mod campaigns;
pub mod delivery;
pub mod entries;
pub mod health;
pub mod knowledge_base_handler;
pub mod loyalty;
pub mod raffles;
/// Shared tri-state request-field deserializer (`absent` / JSON `null` / value).
pub(crate) mod tri_state;
pub use loyalty::*;
pub mod loyalty_v2;
pub use loyalty_v2::*;
pub mod account_export;
/// Generic action -> reward model, atomic coupon pools, abuse review and the signed embed
/// snippet (kanban t_570d3193).
pub mod actions_handler;
pub mod admin_handler;
pub mod api_keys;
pub mod auth_handler;
pub mod branding_handler;
pub mod contacts;
pub mod email_templates_handler;
pub mod integration_target_handler;
/// Account-scoped internal campaign list for a sibling app (kanban t_28ecf461).
pub mod internal_campaigns;
pub mod plans_handler;
pub mod portfolio_handler;
pub mod portfolio_sync_handler;
pub mod prize_pool_handler;
pub mod subdomain_handler;
pub mod surface_handler;

pub mod analytics_handler;
pub mod billing_settings_handler;
pub mod campaign_integrations;
pub mod campaign_redirects_handler;
pub mod campaign_secret_codes;
pub mod chat_handler;
pub mod countdown_handler;
pub mod custom_fields_handler;
pub mod dashboard_handler;
pub mod email_settings_handler;
pub mod float_rule;
pub mod form_sections;
pub mod industries_handler;
pub mod iqs_handler;
pub mod long_form_qualifier_handler;
pub mod marketing_boost_handler;
pub mod mechanic_common;
pub mod milestone_handler;
pub mod mystery_handler;
pub mod poll_handler;
pub mod provider_keys_handler;
pub mod quiz_handler;
pub mod referral_credits_handler;
pub mod referral_loyalty_handler;
pub mod score_reveal_handler;
pub mod scratch_handler;
pub mod secret_codes_handler;
pub mod settings_handler;
pub mod site_handler;
pub mod spin_handler;
pub mod surfaces_handler;
pub mod tier_handler;
pub mod viral_handler;

pub mod sms_credits_handler;
pub mod sms_handler;
pub mod sms_numbers_handler;

pub mod business_handler;
pub mod calendar_events;
pub mod clearinghouse_config_handler;
pub mod credits_handler;
pub mod loyalty_badges;
pub mod loyalty_plans;
pub mod offers_handler;
pub mod point_expiry_handler;
pub mod reviews;
pub mod stripe_webhook;
pub mod supplier_handler;
pub mod support_tickets;
pub mod tag_provision_handler;
pub mod tags_handler;
pub mod tracking_handler;
pub mod treasury_engine_handler;
pub mod treasury_handler;

pub mod consent_handler;
pub mod team_handler;
