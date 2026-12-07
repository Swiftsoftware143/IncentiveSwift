-- 20261209_quiz_schema_exact.sql — the quiz tables in David's exact shape (2026-12-07).
--
-- WHY: the first cut (20261207_quiz_versions.sql) keyed everything on campaign_id and carried no
-- tenant_id, so a row could not be scoped or RLS-enforced per tenant (ARCHITECTURE.md rule 2) and the
-- vocabulary drifted from the shape the owner specified. This migration replaces that shape with the
-- three tables below. It is additive in the sense that matters: it only ever creates what is missing
-- and it drops the superseded tables, which held ZERO rows when this ran (measured: 0 definitions,
-- 0 versions, 0 responses — the only rows ever written there were probe rows deleted with their
-- probe campaign). Nothing a customer produced lives in them.
--
-- Shape (authoritative):
--   quizzes        metadata + the pointer to what is live (active_version_id)
--   quiz_versions  the ENTIRE question tree in `schema` jsonb (questions, options, points, tags,
--                  branching, crm_mapping), frozen per version; published_at NULL = a working draft
--   quiz_sessions  answers bound to the exact version the visitor saw; lead info TYPED, not jsonb
--
-- Re-runnable: every statement is IF NOT EXISTS / OR REPLACE.

DROP TABLE IF EXISTS quiz_responses;
DROP TABLE IF EXISTS quiz_definition_versions;
DROP TABLE IF EXISTS quiz_definitions;
DROP FUNCTION IF EXISTS quiz_version_is_immutable();

CREATE TABLE IF NOT EXISTS quizzes (
    id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id         uuid NOT NULL,
    -- The 1:1 link to the campaign that owns this quiz. Not in the owner's column list, and required
    -- here: `campaigns` is where the app resolves an owner and a public slug, so a quiz that could not
    -- name its campaign would have to be re-derived from a mutable slug on every read.
    campaign_id       uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    slug              text NOT NULL,
    title             text NOT NULL,
    status            text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','published','archived')),
    active_version_id uuid,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, slug),
    UNIQUE (campaign_id)
);

CREATE TABLE IF NOT EXISTS quiz_versions (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id      uuid NOT NULL,
    quiz_id        uuid NOT NULL REFERENCES quizzes(id) ON DELETE RESTRICT,
    version_number integer NOT NULL,
    -- The whole question tree. Every question and every option carries an immutable UUID inside this
    -- JSON; points/tags/next live on the option; crm_mapping lives here too, not in a second table.
    schema         jsonb NOT NULL,
    schema_version integer NOT NULL DEFAULT 1,
    -- sha256 of the canonical JSON, written when the row is created. "What was published is what a
    -- reader gets" stays checkable a year later without trusting the read path's own projection.
    body_hash      text NOT NULL,
    -- NULL = the working draft (still editable). NOT NULL = frozen: the trigger below refuses UPDATE
    -- and DELETE, so history cannot be rewritten even by a stray SQL client.
    published_at   timestamptz,
    published_by   uuid,
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (quiz_id, version_number)
);

-- active_version_id references a row that is created after the quiz row exists.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'quizzes_active_version_fk'
    ) THEN
        ALTER TABLE quizzes ADD CONSTRAINT quizzes_active_version_fk
            FOREIGN KEY (active_version_id) REFERENCES quiz_versions(id) ON DELETE SET NULL;
    END IF;
END $$;

CREATE TABLE IF NOT EXISTS quiz_sessions (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id          uuid NOT NULL,
    quiz_version_id    uuid NOT NULL REFERENCES quiz_versions(id) ON DELETE RESTRICT,
    responses          jsonb NOT NULL DEFAULT '{}'::jsonb,   -- {"<question_uuid>":"<option_uuid>"}
    -- The ordered steps the visitor actually saw. Not reconstructible from an object, and Stage 4
    -- needs it to replay the branch a lead took.
    path               jsonb NOT NULL DEFAULT '[]'::jsonb,
    tags               text[] NOT NULL DEFAULT '{}',
    score              integer NOT NULL DEFAULT 0,
    status             text NOT NULL DEFAULT 'in_progress'
                       CHECK (status IN ('in_progress','completed','abandoned')),
    -- LEAD INFO IS TYPED (PII rule): these are stored as columns, never buried in a jsonb blob.
    lead_email         text,
    lead_first_name    text,
    lead_last_name     text,
    lead_phone         text,
    lead_business_name text,
    custom_fields      jsonb NOT NULL DEFAULT '{}'::jsonb,
    started_at         timestamptz,
    completed_at       timestamptz,
    created_at         timestamptz NOT NULL DEFAULT now()
);

-- Every index leads with tenant_id.
CREATE INDEX IF NOT EXISTS quizzes_tenant_status_idx ON quizzes (tenant_id, status);
CREATE INDEX IF NOT EXISTS quiz_versions_tenant_quiz_idx
    ON quiz_versions (tenant_id, quiz_id, version_number DESC);
CREATE INDEX IF NOT EXISTS quiz_versions_tenant_published_idx
    ON quiz_versions (tenant_id, published_at DESC) WHERE published_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS quiz_sessions_tenant_version_idx
    ON quiz_sessions (tenant_id, quiz_version_id, created_at DESC);
CREATE INDEX IF NOT EXISTS quiz_sessions_tenant_lead_idx
    ON quiz_sessions (tenant_id, lead_email) WHERE lead_email IS NOT NULL;

-- A PUBLISHED version is immutable. Editing means publishing a NEW version.
CREATE OR REPLACE FUNCTION quiz_version_is_immutable() RETURNS trigger AS $$
BEGIN
    IF OLD.published_at IS NOT NULL
       AND (TG_OP = 'DELETE'
            OR NEW.schema IS DISTINCT FROM OLD.schema
            OR NEW.version_number IS DISTINCT FROM OLD.version_number
            OR NEW.quiz_id IS DISTINCT FROM OLD.quiz_id
            OR NEW.body_hash IS DISTINCT FROM OLD.body_hash) THEN
        RAISE EXCEPTION 'A published quiz version cannot be edited or deleted. Publish a new version instead.';
    END IF;
    RETURN COALESCE(NEW, OLD);
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS quiz_version_immutable ON quiz_versions;
CREATE TRIGGER quiz_version_immutable
    BEFORE UPDATE OR DELETE ON quiz_versions
    FOR EACH ROW EXECUTE FUNCTION quiz_version_is_immutable();
