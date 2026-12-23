-- is81 — a contact may be a NAME ONLY (kanban t_5952bfee).
--
-- WHY: the public photo-contest entry form asks for a name (required) and an email (optional),
-- and David's rule for the automatic participation reward is "a submission without an email still
-- counts, just no automatic reward". The shared contacts table, however, carried
--   CHECK (email IS NOT NULL OR phone IS NOT NULL)
-- so a name-only photo entry died with a 500 from `upsert_contact` and the entry was never stored
-- (measured live 2026-12-23: "new row for relation \"contacts\" violates check constraint
-- \"contacts_email_or_phone\""). An entrant who chooses not to give an email could not enter at all.
--
-- The rule is WIDENED, never narrowed: a contact is still valid with an email or a phone, and now
-- also valid with a non-blank first name (a name-only entrant — no dedup key, so each such entry
-- is its own contact and nothing is merged by a blank field). No existing row changes.
--
-- Idempotent: the old constraint is dropped only if present and the wider one is re-created.

ALTER TABLE public.contacts DROP CONSTRAINT IF EXISTS contacts_email_or_phone;
ALTER TABLE public.contacts ADD CONSTRAINT contacts_email_or_phone
    CHECK (email IS NOT NULL OR phone IS NOT NULL
           OR (first_name IS NOT NULL AND btrim(first_name) <> ''));
