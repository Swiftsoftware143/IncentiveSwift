-- ── tenant_id for DIRECT tables: the row's own account column, derived by the database ─────
--
-- WHY A TRIGGER AND NOT WRITER-SIDE BINDS (kanban t_7e78af3b; measured 2026-12-09 on live)
-- The 31 tables below are the generator's DIRECT class (scripts/arch/gen-tenant-isolation-sql.py):
-- the row names its account directly in `account_id`, so the rule this migration family already
-- states is  tenant_id := account_id  — the very expression zzzz_tenant_isolation.sql:257 uses to
-- backfill. But the NOT NULL that file SETs at line 349 has no writer-side counterpart: the census
-- of src/ found ~60 `INSERT INTO <these tables>` statements and NOT ONE of them passes tenant_id,
-- so every one raised `null value in column "tenant_id"`. Its live face was
-- `POST /api/v1/auth/register` -> HTTP 500 on the customer doorway (account_industries), with 0
-- accounts in the database.
--
-- Writer-side would be 60 edits with 60 places to forget again, and the next new writer silently
-- re-breaks the doorway. The tenant key is an INVARIANT of the row, not an argument: the DB already
-- derives it for the LEVEL1/LEVEL2 class (isw_set_tenant_id), and this is the same derivation with
-- the parent folded into the row's own account_id. A writer cannot choose a tenant — the value is
-- overwritten from account_id — and the tenant_isolation policy's WITH CHECK still evaluates the
-- final row, so a cross-tenant insert remains refused.
--
-- `inbound_messages` is deliberately NOT here: its tenant_id is nullable (legacy rows with a NULL
-- account_id stay unattributed and fail closed), so the column is not of this class.
--
-- A row whose account_id is NULL is left untouched: unchanged behaviour (NOT NULL refusal, or
-- invisible to every tenant), which is the fail-closed rule the migration family already states.
CREATE OR REPLACE FUNCTION public.isw_set_tenant_from_own_account() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    -- Never lets a writer choose a tenant: the row is attributed to the account that owns it.
    IF NEW.account_id IS NOT NULL THEN
        NEW.tenant_id := NEW.account_id;
    END IF;
    RETURN NEW;
END $$;
COMMENT ON FUNCTION public.isw_set_tenant_from_own_account() IS
    'BEFORE INSERT/UPDATE trigger for DIRECT tables: tenant_id := the row''s own account_id (the backfill rule). Never lets a writer choose a tenant.';

DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.account_erasures;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.account_erasures FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.account_industries;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.account_industries FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.api_credentials;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.api_credentials FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.campaigns;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.campaigns FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.chat_sessions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.chat_sessions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.checkout_sessions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.checkout_sessions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.contact_tenants;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.contact_tenants FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.coreswift_push_queue;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.coreswift_push_queue FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.credit_transactions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.credit_transactions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.earn_channels;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.earn_channels FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.email_changes;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.email_changes FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.integration_targets;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.integration_targets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.iqs_assets;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.iqs_assets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.iqs_funnels;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.iqs_funnels FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.loyalty_badges;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.loyalty_badges FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.loyalty_programs;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.loyalty_programs FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.member_badges;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.member_badges FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.password_resets;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.password_resets FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.payment_processor_settings;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.payment_processor_settings FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.payment_providers;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.payment_providers FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.payment_webhook_events;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.payment_webhook_events FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.pending_emails;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.pending_emails FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.portfolio_companies;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.portfolio_companies FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.provider_keys;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.provider_keys FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.referral_credits;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.referral_credits FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.referral_fraud_flags;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.referral_fraud_flags FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.stripe_checkout_sessions;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.stripe_checkout_sessions FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.surfaces;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.surfaces FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.tag_groups;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.tag_groups FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.tags;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.tags FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.verified_purchases;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id ON public.verified_purchases FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();
