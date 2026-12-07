-- 20261207_quiz_versions.sql — versioned quiz definitions (ARCHITECTURE.md D1 + D2).
--
-- WHY: today a quiz is `questions` rows edited in place. Editing a question silently rewrites history:
-- a score a customer disputed last month cannot be reproduced, and a logic link breaks the moment a
-- question is re-ordered. D2: published definitions are immutable snapshots; runtime rows bind a
-- version id. D1: the authoring shape (questions, options, branching, weights) is a JSONB document;
-- anything we query/join/sort is promoted to a column and the JSON stops being authoritative for it.
--
-- Re-runnable on purpose: the runner applies a file once by filename, but every statement here is also
-- `IF NOT EXISTS` / `OR REPLACE` so a rehearsal applied by hand against a live database leaves no
-- collision for the boot that follows it (this file WAS rehearsed that way on 2026-12-07).

CREATE TABLE IF NOT EXISTS quiz_definitions (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    campaign_id  uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    name         text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    -- the working draft (mutable). Publishing copies it into quiz_definition_versions and freezes it.
    draft        jsonb NOT NULL DEFAULT '{"start":"","steps":{}}'::jsonb,
    draft_updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (campaign_id)
);

CREATE TABLE IF NOT EXISTS quiz_definition_versions (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    definition_id uuid NOT NULL REFERENCES quiz_definitions(id) ON DELETE CASCADE,
    campaign_id   uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,  -- promoted: we join on it
    version_no    integer NOT NULL,
    document      jsonb NOT NULL,          -- the exact JSON served, frozen
    -- SHA-256 of the canonical JSON, written at publish time. This is how "publish -> read -> identical
    -- JSON" stays checkable a year later without trusting the read path's own projection.
    checksum      text NOT NULL DEFAULT '',
    published_at  timestamptz NOT NULL DEFAULT now(),
    published_by  uuid,
    -- Nothing may edit a published snapshot. A trigger refuses UPDATE of document/version_no so the
    -- rule holds even against a stray SQL client, not only against our own handlers (D2).
    UNIQUE (definition_id, version_no)
);

-- Additive for a rehearsal that created the table before `checksum` existed.
ALTER TABLE quiz_definition_versions
    ADD COLUMN IF NOT EXISTS checksum text NOT NULL DEFAULT '';

CREATE TABLE IF NOT EXISTS quiz_responses (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    version_id    uuid NOT NULL REFERENCES quiz_definition_versions(id) ON DELETE RESTRICT,
    campaign_id   uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    session_id    uuid NOT NULL,
    contact_id    uuid REFERENCES contacts(id) ON DELETE SET NULL,
    -- the address the visitor gave on the opt-in step. Stage 4 turns it into a CRM contact; until then
    -- it is stored here so a lead is never lost between the player and the delivery worker.
    email         text,
    answers       jsonb NOT NULL,          -- {step_uuid: option_uuid | [option_uuid...] | "free text"}
    path          jsonb NOT NULL,          -- ordered [step_uuid...] the visitor actually saw
    score         integer NOT NULL DEFAULT 0,
    tags          text[] NOT NULL DEFAULT '{}',
    completed_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (version_id, session_id)
);

ALTER TABLE quiz_responses
    ADD COLUMN IF NOT EXISTS email text;

CREATE INDEX IF NOT EXISTS quiz_responses_version_idx ON quiz_responses (version_id);
CREATE INDEX IF NOT EXISTS quiz_responses_campaign_idx ON quiz_responses (campaign_id, completed_at DESC);
CREATE INDEX IF NOT EXISTS quiz_versions_campaign_idx
    ON quiz_definition_versions (campaign_id, version_no DESC);

-- A published snapshot is immutable. Editing means publishing a NEW version.
CREATE OR REPLACE FUNCTION quiz_version_is_immutable() RETURNS trigger AS $$
BEGIN
    IF NEW.document IS DISTINCT FROM OLD.document OR NEW.version_no IS DISTINCT FROM OLD.version_no
       OR NEW.definition_id IS DISTINCT FROM OLD.definition_id
       OR NEW.checksum IS DISTINCT FROM OLD.checksum THEN
        RAISE EXCEPTION 'A published quiz version cannot be edited. Publish a new version instead.';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS quiz_version_immutable ON quiz_definition_versions;
CREATE TRIGGER quiz_version_immutable
    BEFORE UPDATE ON quiz_definition_versions
    FOR EACH ROW EXECUTE FUNCTION quiz_version_is_immutable();
