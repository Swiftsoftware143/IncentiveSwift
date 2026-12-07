-- 20261212_quiz_tenant_scope.sql — every quiz row carries the tenant that owns it, and every index
-- leads with it (kanban t_1c2ae056).
--
-- WHY THIS SHAPE, NOT THE ONE THE CARD FIRST NAMED. The card asked for tenant_id on
-- `quiz_definitions`, `quiz_definition_versions` and `quiz_responses`, backfilled from
-- `campaigns.account_id`. Those three tables do not survive to this migration: 20261209 replaces them
-- with `quizzes` / `quiz_versions` / `quiz_sessions` (tenant_id NOT NULL on every row, tenant-led
-- indexes) and DROPs the superseded tables, which held no version and no response rows (1 probe
-- definition row only — `probe-door 170127`, written by a door probe). A migration that added a
-- column to the dropped tables would run after the DROP and fail the deploy. So this file hardens the
-- shape that survives, and gives a database that drifted from 20261209 exactly the repair the card
-- wanted: the column, the backfill from the owning campaign, and the NOT NULL.
--
-- Idempotent: ADD COLUMN IF NOT EXISTS, backfill only where NULL, SET NOT NULL is a no-op once set,
-- and every index is IF NOT EXISTS. Safe to re-run on every deploy.

-- ── quizzes: owner is the campaign's account ────────────────────────────────────────────────────
DO $$
BEGIN
    IF to_regclass('public.quizzes') IS NULL THEN
        RETURN;
    END IF;

    ALTER TABLE quizzes ADD COLUMN IF NOT EXISTS tenant_id uuid;

    UPDATE quizzes q
       SET tenant_id = c.account_id
      FROM campaigns c
     WHERE q.campaign_id = c.id
       AND q.tenant_id IS NULL;

    ALTER TABLE quizzes ALTER COLUMN tenant_id SET NOT NULL;
END $$;

-- ── quiz_versions: owner is its quiz's tenant (a version can never outlive its scope) ───────────
DO $$
BEGIN
    IF to_regclass('public.quiz_versions') IS NULL THEN
        RETURN;
    END IF;

    ALTER TABLE quiz_versions ADD COLUMN IF NOT EXISTS tenant_id uuid;

    UPDATE quiz_versions v
       SET tenant_id = q.tenant_id
      FROM quizzes q
     WHERE v.quiz_id = q.id
       AND v.tenant_id IS NULL;

    ALTER TABLE quiz_versions ALTER COLUMN tenant_id SET NOT NULL;
END $$;

-- ── quiz_sessions: owner is the version the visitor actually saw ────────────────────────────────
DO $$
BEGIN
    IF to_regclass('public.quiz_sessions') IS NULL THEN
        RETURN;
    END IF;

    ALTER TABLE quiz_sessions ADD COLUMN IF NOT EXISTS tenant_id uuid;

    UPDATE quiz_sessions s
       SET tenant_id = v.tenant_id
      FROM quiz_versions v
     WHERE s.quiz_version_id = v.id
       AND s.tenant_id IS NULL;

    ALTER TABLE quiz_sessions ALTER COLUMN tenant_id SET NOT NULL;
END $$;

-- ── every read path in src/quiz_defs.rs filters on tenant_id first ──────────────────────────────
-- Same names as 20261209 on purpose: IF NOT EXISTS makes them a no-op there, and gives a drifted
-- database the ordinary tenant-led access path instead of a sequential scan per read.
CREATE INDEX IF NOT EXISTS quizzes_tenant_status_idx ON quizzes (tenant_id, status);
CREATE INDEX IF NOT EXISTS quizzes_tenant_campaign_idx ON quizzes (tenant_id, campaign_id);
CREATE INDEX IF NOT EXISTS quiz_versions_tenant_quiz_idx
    ON quiz_versions (tenant_id, quiz_id, version_number DESC);
CREATE INDEX IF NOT EXISTS quiz_versions_tenant_published_idx
    ON quiz_versions (tenant_id, published_at DESC) WHERE published_at IS NOT NULL;
-- The working draft is read on every authoring page: (tenant, quiz) with published_at IS NULL.
CREATE INDEX IF NOT EXISTS quiz_versions_tenant_draft_idx
    ON quiz_versions (tenant_id, quiz_id) WHERE published_at IS NULL;
CREATE INDEX IF NOT EXISTS quiz_sessions_tenant_version_idx
    ON quiz_sessions (tenant_id, quiz_version_id, created_at DESC);
CREATE INDEX IF NOT EXISTS quiz_sessions_tenant_lead_idx
    ON quiz_sessions (tenant_id, lead_email) WHERE lead_email IS NOT NULL;
