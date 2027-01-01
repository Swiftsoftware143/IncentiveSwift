-- is96 — consent capture for contest entries (kanban t_b88ec374).
--
-- docs/04-integrations.md -> IncentiveSwift: "Entering a contest is a `contest_loyalty` grant with
-- the contest's wording. It does not cover marketing or a newsletter. Offer those as separate boxes."
--
-- ADDITIVE ONLY. The wording AND its version live in the database (admin_settings), never in code.
-- The entry handler copies the exact wording it used onto the entry row as evidence.
--
-- Entries gain the consent evidence columns. `*_event_id` is the shared consent service's
-- permission-event id (NULL until the service has accepted the event); `consent_sync_state` is
--   'pending' — evidence recorded on the entry, not yet accepted by the consent service
--   'sent'    — the consent service accepted the event(s)
--   'failed'  — the consent service refused or could not be reached (reason in consent_sync_error)

ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_form_id text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_contest_wording text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_contest_wording_version text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_contest_event_id uuid;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_marketing_wording text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_marketing_wording_version text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_marketing_event_id uuid;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_newsletter_wording text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_newsletter_wording_version text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_newsletter_event_id uuid;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_captured_at timestamp with time zone;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_sync_state text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS consent_sync_error text;

INSERT INTO public.admin_settings (key, value, description, updated_at) VALUES
  ('consent_wording_contest_loyalty',
   '{"version":"2027-01-01.1","text":"By entering, you agree that this business may contact you about this contest and its results. This is not a sign-up for marketing or a newsletter."}'::jsonb,
   'Consent wording shown on a contest entry form — a contest_loyalty grant (is96)',
   NOW()),
  ('consent_wording_marketing',
   '{"version":"2027-01-01.1","text":"Yes, send me offers and marketing messages from this business."}'::jsonb,
   'Label of the separate marketing checkbox on a contest entry form — its own grant (is96)',
   NOW()),
  ('consent_wording_newsletter',
   '{"version":"2027-01-01.1","text":"Yes, send me the newsletter from this business."}'::jsonb,
   'Label of the separate newsletter checkbox on a contest entry form — its own grant (is96)',
   NOW())
ON CONFLICT (key) DO NOTHING;
