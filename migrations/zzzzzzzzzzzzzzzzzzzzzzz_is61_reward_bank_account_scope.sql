-- Reward bank is ACCOUNT-scoped, not workspace-scoped (David, 2026-12-12).
--
-- "These integrations are per account because they specialize with the admin account and the
--  portfolio account... There should only be four hotel cards and four dining vouchers in each
--  account." — so a reward belongs to the ACCOUNT; campaigns live in workspaces inside that
--  account and draw from the account's bank. A workspace-level reward list must not exist.
--
-- What this does (one transaction, run once through the app's migration runner):
--   1. adds `rewards.account_id` (the owning account) and backfills it from `tenant_id`, which is
--      already the account id on every existing reward row;
--   2. makes `tenant_id` FOLLOW `account_id` (the same `isw_set_tenant_from_own_account` trigger
--      every other account-scoped table uses) and drops the workspace-derived trigger map row;
--   3. drops `rewards.workspace_id` and its index — no workspace-scoped reward row can exist;
--   4. one name per account (unique index on account_id + lower(name)) so the eight standard
--      rewards can never be duplicated inside an account.


-- 1. The owning account.
ALTER TABLE public.rewards ADD COLUMN IF NOT EXISTS account_id uuid;
UPDATE public.rewards SET account_id = tenant_id WHERE account_id IS NULL;
ALTER TABLE public.rewards ALTER COLUMN account_id SET NOT NULL;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'rewards_account_id_fkey'
    ) THEN
        ALTER TABLE public.rewards
            ADD CONSTRAINT rewards_account_id_fkey
                FOREIGN KEY (account_id) REFERENCES public.accounts(id) ON DELETE CASCADE;
    END IF;
END $$;

-- 2. Tenant attribution follows the account (never the workspace, which is going away).
DELETE FROM public.tenant_scope_map WHERE child_table = 'rewards';
DROP TRIGGER IF EXISTS set_tenant_id ON public.rewards;
DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.rewards;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE ON public.rewards
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();

-- 3. Workspace ownership is removed outright.
DROP INDEX IF EXISTS public.rewards_workspace_idx;
ALTER TABLE public.rewards DROP COLUMN IF EXISTS workspace_id;

-- 4. One reward of a given name per account (case-insensitive).
CREATE UNIQUE INDEX IF NOT EXISTS rewards_account_name_uidx
    ON public.rewards (account_id, lower(name));

-- 5. Account-scoped lookup index for the bank screen.
CREATE INDEX IF NOT EXISTS rewards_account_idx
    ON public.rewards (account_id, is_active, lower(name));

