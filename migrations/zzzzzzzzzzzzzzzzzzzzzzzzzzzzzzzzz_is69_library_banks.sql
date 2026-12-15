-- is69 — ACCOUNT-LEVEL LIBRARY BANKS (David 2026-12-15, kanban t_86868d36).
--
-- "anything typed more than once lives in an account-level bank and is PICKED, not retyped."
-- Four banks + the account's own legal documents, all keyed on the ACCOUNT (accounts.id) exactly
-- like the reward bank (is61), so a workspace inside the account draws from the account's library
-- and nothing is copy-pasted between campaigns, rewards or workspaces:
--
--   library_questions     reusable quiz questions WITH their scoring (options carry points + tags)
--   library_media         reward art, logos, banners — the bytes live in the database (reward_images
--                         precedent, is68) and one item can be swapped in one place
--   library_messages      reward messages, email subjects, SMS wording
--   library_destinations  named destination URLs (redirect, claim, review, booking)
--   legal_documents       the account's legal text stored ONCE per doc kind (campaign_rules,
--                         privacy_policy, reward_terms, …) with its acknowledgement line
--
-- Every statement is idempotent (CREATE TABLE IF NOT EXISTS / IF NOT EXISTS index / guarded ledger
-- rows) because this app's filename-keyed runner re-runs a file whose ledger row could not be
-- written. RLS: tenant_id follows account_id through isw_set_tenant_from_own_account() and every
-- table is ENABLE + FORCE ROW LEVEL SECURITY with the fleet policy, plus a ledger row in
-- tenant_protected_tables — the boot gate refuses to serve an unclassified public table.

-- ── 1) Question bank ────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS public.library_questions (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id    uuid NOT NULL REFERENCES public.accounts(id) ON DELETE CASCADE,
    tenant_id     uuid NOT NULL,
    label         text NOT NULL DEFAULT '',
    question_text text NOT NULL,
    question_type text NOT NULL DEFAULT 'single',
    options       jsonb NOT NULL DEFAULT '[]'::jsonb,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS library_questions_account_idx
    ON public.library_questions (account_id, lower(label), created_at);

-- ── 2) Media bank ───────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS public.library_media (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id   uuid NOT NULL REFERENCES public.accounts(id) ON DELETE CASCADE,
    tenant_id    uuid NOT NULL,
    name         text NOT NULL,
    kind         text NOT NULL DEFAULT 'general',
    alt_text     text NOT NULL DEFAULT '',
    content_type varchar(100) NOT NULL,
    bytes        bytea NOT NULL,
    byte_size    integer NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS library_media_account_idx
    ON public.library_media (account_id, kind, lower(name));

-- ── 3) Message bank ─────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS public.library_messages (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id uuid NOT NULL REFERENCES public.accounts(id) ON DELETE CASCADE,
    tenant_id  uuid NOT NULL,
    name       text NOT NULL,
    kind       text NOT NULL DEFAULT 'general',
    subject    text NOT NULL DEFAULT '',
    body       text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS library_messages_account_idx
    ON public.library_messages (account_id, kind, lower(name));

-- ── 4) Destination presets ──────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS public.library_destinations (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id uuid NOT NULL REFERENCES public.accounts(id) ON DELETE CASCADE,
    tenant_id  uuid NOT NULL,
    name       text NOT NULL,
    kind       text NOT NULL DEFAULT 'url',
    url        text NOT NULL,
    notes      text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS library_destinations_account_idx
    ON public.library_destinations (account_id, lower(name));

-- ── 5) Legal documents (one row per account + doc kind) ─────────────────────────────────────────
CREATE TABLE IF NOT EXISTS public.legal_documents (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id uuid NOT NULL REFERENCES public.accounts(id) ON DELETE CASCADE,
    tenant_id  uuid NOT NULL,
    doc_key    text NOT NULL,
    title      text NOT NULL DEFAULT '',
    body       text NOT NULL DEFAULT '',
    ack_line   text NOT NULL DEFAULT '',
    version    integer NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS legal_documents_account_key_uidx
    ON public.legal_documents (account_id, doc_key);

-- ── Tenant attribution follows the account (the is61 reward-bank pattern) ──────────────────────
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['library_questions','library_media','library_messages','library_destinations','legal_documents']
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS set_tenant_id ON public.%I', t);
        EXECUTE format('DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.%I', t);
        EXECUTE format(
            'CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE ON public.%I
             FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account()', t);
    END LOOP;
END $$;

-- ── Row level security: ENABLE + FORCE + the fleet policy, one per table ────────────────────────
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['library_questions','library_media','library_messages','library_destinations','legal_documents']
    LOOP
        EXECUTE format('ALTER TABLE public.%I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE public.%I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format('DROP POLICY IF EXISTS tenant_isolation ON public.%I', t);
        EXECUTE format(
            'CREATE POLICY tenant_isolation ON public.%I FOR ALL
               USING (tenant_id = nullif(current_setting(''app.tenant_id'', true), '''')::uuid)
               WITH CHECK (tenant_id = nullif(current_setting(''app.tenant_id'', true), '''')::uuid)', t);
    END LOOP;
END $$;

-- ── Ledger: classify every table for the boot gate ──────────────────────────────────────────────
INSERT INTO public.tenant_protected_tables (table_name, class, note) VALUES
    ('library_questions',    'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_media',        'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_messages',     'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('library_destinations', 'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id'),
    ('legal_documents',      'DIRECT', 'tenant_id = current_setting(app.tenant_id); accounts keyed on id')
ON CONFLICT (table_name) DO NOTHING;
