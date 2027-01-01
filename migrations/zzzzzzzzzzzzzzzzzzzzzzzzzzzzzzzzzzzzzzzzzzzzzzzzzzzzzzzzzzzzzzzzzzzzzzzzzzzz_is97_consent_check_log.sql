-- is97 — shadow consent-check decision log (kanban t_ab6d547f).
-- Two checks per send: point 'queue' (before queueing) and point 'send' (again before sending).
-- outcome 'allowed' | 'denied' | 'error'. allowed is false for every error — never recorded as allowed.
CREATE TABLE IF NOT EXISTS public.consent_check_log (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  tenant_id uuid NOT NULL,
  account_id uuid NOT NULL,
  point text NOT NULL CHECK (point IN ('queue', 'send')),
  channel text NOT NULL CHECK (channel IN ('email', 'sms')),
  purpose text NOT NULL,
  identifier_kind text NOT NULL,
  address text NOT NULL,
  correlation_key text NOT NULL,
  template_type text,
  outcome text NOT NULL CHECK (outcome IN ('allowed', 'denied', 'error')),
  allowed boolean NOT NULL,
  decision_id uuid,
  code text,
  reason text,
  enforcement_mode text,
  must_block boolean NOT NULL DEFAULT false,
  enforced boolean NOT NULL DEFAULT false,
  error text,
  created_at timestamp with time zone NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_consent_check_log_account_address
  ON public.consent_check_log (account_id, address, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_consent_check_log_correlation
  ON public.consent_check_log (correlation_key);

DROP TRIGGER IF EXISTS set_tenant_id_from_account ON public.consent_check_log;
CREATE TRIGGER set_tenant_id_from_account BEFORE INSERT OR UPDATE OF account_id
  ON public.consent_check_log FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_from_own_account();

ALTER TABLE public.consent_check_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.consent_check_log FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS tenant_isolation ON public.consent_check_log;
CREATE POLICY tenant_isolation ON public.consent_check_log FOR ALL
  USING ((tenant_id = (NULLIF(current_setting('app.tenant_id', true), ''))::uuid) OR (current_setting('app.service', true) = 'on'))
  WITH CHECK ((tenant_id = (NULLIF(current_setting('app.tenant_id', true), ''))::uuid) OR (current_setting('app.service', true) = 'on'));

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_incentiveswift') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.consent_check_log TO app_incentiveswift;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'mcp_reader') THEN
        GRANT SELECT ON public.consent_check_log TO mcp_reader;
    END IF;
END $$;
