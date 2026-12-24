-- is82 — SMS opt-out compliance: the do-not-text list, the seeded wording, and the consent
-- sentence recorded with an entry (kanban t_2953aded).
--
-- WHY: the inbound SMS webhook had no STOP / HELP handling at all (0 hits for STOP in
-- src/handlers/sms_handler.rs) and every outbound path (campaign `sms` output action, chat-funnel
-- reply) sent with no list to consult. Carriers and the TCPA require a STOP reply to bind the
-- sender permanently until START, and HELP to be answered with the program wording.
--
-- ONE LIST FOR THE SENDER. This app texts from one Telnyx identity, so a phone that replied STOP
-- is suppressed for the sender — the unique key is the PHONE, not (account, phone). tenant_id +
-- account_id are attribution: the account whose campaign received the STOP, or the platform
-- tenant (…0001, the same id email compliance uses) when no campaign is known.
-- Row level security for this table is emitted by the generated tenant-isolation migration
-- (scripts/arch/gen-tenant-isolation-sql.py, EXISTING_TENANT) which sorts after this file.
--
-- Idempotent: every statement is IF NOT EXISTS / ON CONFLICT guarded.

CREATE TABLE IF NOT EXISTS public.sms_suppressions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    account_id uuid REFERENCES public.accounts(id) ON DELETE SET NULL,
    phone text NOT NULL,
    reason text NOT NULL DEFAULT 'stop',
    keyword text,
    source text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sms_suppressions_phone_not_blank CHECK (btrim(phone) <> '')
);

COMMENT ON TABLE public.sms_suppressions IS
    'Do-not-text list. One row per phone that replied STOP (or was suppressed by an operator); a sender never texts a number listed here.';
COMMENT ON COLUMN public.sms_suppressions.phone IS
    'Digits only (no +). Matched against the number and its 10-digit US form (src/sms_opt_out.rs).';

CREATE UNIQUE INDEX IF NOT EXISTS sms_suppressions_phone_uidx
    ON public.sms_suppressions (phone);
CREATE INDEX IF NOT EXISTS idx_sms_suppressions_tenant
    ON public.sms_suppressions (tenant_id);
CREATE INDEX IF NOT EXISTS idx_sms_suppressions_account
    ON public.sms_suppressions (account_id);

GRANT SELECT, INSERT, UPDATE, DELETE ON public.sms_suppressions TO app_incentiveswift;
GRANT SELECT ON public.sms_suppressions TO mcp_reader;

-- The consent sentence is recorded WITH the entry (what the person agreed to when they entered).
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS sms_consent_text text;
ALTER TABLE public.entries ADD COLUMN IF NOT EXISTS sms_consent_at timestamptz;
COMMENT ON COLUMN public.entries.sms_consent_text IS
    'The SMS consent wording that applied to this entry (a campaign with an sms action), recorded at entry time. NULL when the campaign never texts.';

-- ── the wording, in the database so an operator can reword it without a deploy ─────────────
INSERT INTO public.admin_settings (key, value, description)
VALUES (
    'sms_compliance',
    $json${
      "program_name": "IncentiveSwift",
      "consent_line": "By providing your number you agree to receive recurring automated texts from {program}. Message frequency varies (typically up to 4 messages per month). Message and data rates may apply. Reply STOP to opt out, HELP for help.",
      "stop_reply": "You have been unsubscribed from {program} texts and will not receive any further messages. Reply START to resubscribe.",
      "help_reply": "{program}: automated text messages about contests, rewards and offers. Message frequency varies (typically up to 4 messages per month). Message and data rates may apply. Reply STOP to opt out, HELP for help.",
      "start_reply": "You are resubscribed to {program} texts. Reply STOP to opt out, HELP for help."
    }$json$::jsonb,
    'SMS opt-out wording: consent line and the STOP / HELP / START replies. {program} is replaced with program_name. Edit here; no deploy needed.'
)
ON CONFLICT (key) DO NOTHING;

-- ── seed the consent line onto campaigns that text ─────────────────────────────────────────
-- Every campaign whose config carries an `sms` output action gets the app-wide consent line in
-- config.sms_consent_line (which the entry records and the console can reword per campaign).
UPDATE public.campaigns c
SET config = jsonb_set(c.config, '{sms_consent_line}', to_jsonb(s.value ->> 'consent_line'), true)
FROM public.admin_settings s
WHERE s.key = 'sms_compliance'
  AND COALESCE(c.config -> 'output_actions', '[]'::jsonb) @> '[{"action_type":"sms"}]'::jsonb
  AND NOT (c.config ? 'sms_consent_line');

-- …and any consent checkbox on a funnel owned by such a campaign carries the SMS wording. A label
-- that already mentions STOP is left exactly as the customer wrote it.
UPDATE public.iqs_questions q
SET config = jsonb_set(
        COALESCE(q.config, '{}'::jsonb),
        '{consent_label}',
        to_jsonb(trim(s.value ->> 'consent_line') || ' ' || COALESCE(q.config ->> 'consent_label', '')),
        true
    )
FROM public.campaigns c, public.admin_settings s
WHERE s.key = 'sms_compliance'
  AND c.iqs_funnel_id = q.funnel_id::text
  AND COALESCE(c.config -> 'output_actions', '[]'::jsonb) @> '[{"action_type":"sms"}]'::jsonb
  AND q.question_type = 'field_consent'
  AND COALESCE(q.config ->> 'consent_label', '') NOT ILIKE '%STOP%';
