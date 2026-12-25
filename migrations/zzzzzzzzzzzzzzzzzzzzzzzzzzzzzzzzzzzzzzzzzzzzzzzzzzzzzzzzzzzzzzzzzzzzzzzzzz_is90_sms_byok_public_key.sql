-- is90 — BYO-Telnyx-key inbound: the workspace's own Telnyx account public key (kanban t_09bcb6fd).
--
-- A workspace in own_key mode texts from its OWN Telnyx account; Telnyx signs that account's
-- inbound webhook deliveries with the TENANT's account Ed25519 key, not the deployment's. The
-- public key is stored in `provider_keys.metadata.public_key` on the workspace's active
-- `telnyx_sms` row (beside `metadata.from_number`, the workspace's own number) — no new table or
-- column, so no tenant-isolation re-classification.
--
-- This migration makes the Integrations -> Telnyx SMS connect card ask for that key: the card
-- renders one input per entry in `available_providers.requires_metadata` (data-driven, the same
-- way it already renders `from_number`). The Texting screen's "Webhook signing key" field edits
-- the same metadata value through PUT /api/v1/sms/webhook-key.
--
-- Idempotent: re-running sets the same array.

UPDATE public.available_providers
   SET requires_metadata = '["from_number","public_key"]'::jsonb
 WHERE key = 'telnyx_sms';
