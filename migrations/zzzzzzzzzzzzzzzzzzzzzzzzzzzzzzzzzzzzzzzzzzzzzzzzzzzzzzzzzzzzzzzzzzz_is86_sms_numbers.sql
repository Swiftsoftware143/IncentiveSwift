-- is86 — per-account SMS numbers (number pass-over, kanban t_3695b751 add-on, David 2026-12-25).
--
-- The operator buys numbers on the fleet Telnyx account and ASSIGNS one to a workspace. The number
-- is the workspace's sender identity when it texts with IncentiveSwift credits, and inbound replies
-- route to the account that owns the RECEIVING number (looked up by number, never by key). Numbers
-- are passed at cost: this table carries no price — nothing here (or in code) prices a number.
--
-- Idempotent: IF NOT EXISTS.

CREATE TABLE IF NOT EXISTS public.sms_numbers (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id UUID NOT NULL REFERENCES public.accounts(id) ON DELETE CASCADE,
    number TEXT NOT NULL UNIQUE,
    messaging_profile_id TEXT,
    label TEXT,
    active BOOLEAN NOT NULL DEFAULT true,
    assigned_by UUID REFERENCES public.accounts(id),
    assigned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_sms_numbers_account ON public.sms_numbers(account_id);
CREATE INDEX IF NOT EXISTS idx_sms_numbers_number ON public.sms_numbers(number);

COMMENT ON TABLE public.sms_numbers IS
    'A phone number the operator bought on the fleet Telnyx account and assigned to a workspace (number pass-over). The workspace texts FROM it in credits mode; inbound replies route to its account_id. No price lives here — numbers are passed at cost.';
