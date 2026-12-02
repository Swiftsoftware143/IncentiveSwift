-- zzz_is41_referral_fraud_clear_audit.sql
--
-- kanban t_585dced4 (David's module rule, 2026-12-02). ADDITIVE ONLY and re-run safe.
--
-- WHY: `referral_fraud_flags` records that a reward was refused and `cleared_at` records that it was
-- looked at, but NOT who cleared it or why — an operator clearing fifty flags left fifty indistinguishable
-- `cleared_at` stamps with no reviewer and no reason. The Referral fraud screen asks for an audit note on
-- every clear, and the MCP clear tool names the credential that cleared it, so the row has to carry both.
--
-- `cleared_by` is text on purpose: the console records the operator's e-mail, the MCP door records the
-- key subject, and a future door records whatever identity it actually has. A uuid FK would silently be
-- NULL for every API-key caller, which is the same as recording nothing.
ALTER TABLE referral_fraud_flags
    ADD COLUMN IF NOT EXISTS cleared_by text,
    ADD COLUMN IF NOT EXISTS cleared_via text,
    ADD COLUMN IF NOT EXISTS clear_note text;
