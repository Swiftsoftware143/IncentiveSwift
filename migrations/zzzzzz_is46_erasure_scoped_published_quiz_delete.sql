-- Published quiz versions are erasable only inside an account erasure (2026-12-10, kanban
-- t_ae8157f1).
--
-- Until now `quiz_version_is_immutable()` refused EVERY delete of a published version. That is
-- right for day-to-day use — editing a live quiz means publishing a NEW version — but it also
-- refused the one delete the fleet erasure standard requires: a customer (or a probe tenant) whose
-- account is being erased could not be erased at all. `quiz_versions.quiz_id` is ON DELETE
-- RESTRICT, so the account delete cascades into `quizzes` and stops dead on the published version
-- (measured live 2026-12-10 on probe-addr-1796884112@swiftsoftware.net: five sweep rounds failed
-- with "A published quiz version cannot be edited or deleted").
--
-- The exemption is deliberately as narrow as the audit trail already is: a published version may
-- be DELETEd only in the SAME TRANSACTION that records the erasure of its own account in
-- `account_erasures` (the row the erasure path writes FIRST, before it deletes anything). The
-- `erased_at = current_timestamp` comparison is transaction-stable on both sides — `now()` is the
-- transaction start — so an erasure recorded by an EARLIER transaction never licenses a later
-- delete. UPDATE stays immutable unconditionally: a published version can still never be edited.
--
-- The erasure path itself must still clear the RESTRICT chain before deleting the account
-- (quiz_sessions -> quizzes.active_version_id -> quiz_versions -> quizzes); this function only
-- removes the trigger from that path's way.
--
-- Idempotent on purpose (CREATE OR REPLACE): the live database may carry this function from a
-- hand-applied run, and the filename-keyed runner re-runs any file it has no `_migrations` row for.
CREATE OR REPLACE FUNCTION quiz_version_is_immutable() RETURNS trigger AS $$
DECLARE
    erasing boolean := false;
BEGIN
    IF OLD.published_at IS NOT NULL THEN
        IF TG_OP = 'DELETE' THEN
            IF OLD.tenant_id IS NOT NULL THEN
                SELECT EXISTS (
                    SELECT 1 FROM public.account_erasures e
                     WHERE e.account_id = OLD.tenant_id
                       AND e.erased_at = current_timestamp
                ) INTO erasing;
            END IF;
            IF erasing THEN
                RETURN OLD;   -- the account's erasure is being recorded in THIS transaction
            END IF;
        ELSIF NEW.schema IS NOT DISTINCT FROM OLD.schema
          AND NEW.version_number IS NOT DISTINCT FROM OLD.version_number
          AND NEW.quiz_id IS NOT DISTINCT FROM OLD.quiz_id
          AND NEW.body_hash IS NOT DISTINCT FROM OLD.body_hash THEN
            RETURN NEW;       -- an UPDATE that touches none of the immutable fields (e.g. unpublish)
        END IF;
        RAISE EXCEPTION 'A published quiz version cannot be edited or deleted. Publish a new version instead.';
    END IF;
    RETURN COALESCE(NEW, OLD);
END;
$$ LANGUAGE plpgsql;
