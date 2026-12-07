-- 20261210_quiz_delivery_outbox.sql — quiz → CRM activation (ARCHITECTURE.md D3, card t_de9af479).
--
-- WHY: a quiz submission must never wait on somebody else's server. The request path writes the
-- session row and one delivery job, and a background worker posts it. The destination is a ROW, not
-- a constant in the source, so changing where leads go never needs a migration or a redeploy.
--
-- Two tables:
--   quiz_integrations     one config per quiz: destination, URLs, the sealed CoreSwift key, the
--                         field mapping (source key -> destination field), last test result.
--   quiz_delivery_jobs    one row per attempt chain: the frozen envelope, status, attempts, the next
--                         time it is due, and the last error in words.
-- Re-runnable: every statement is IF NOT EXISTS / OR REPLACE.

CREATE TABLE IF NOT EXISTS quiz_integrations (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id          uuid NOT NULL,
    quiz_id            uuid NOT NULL UNIQUE REFERENCES quizzes(id) ON DELETE CASCADE,
    -- off = nothing is sent (the deliberate switch). n8n and webhook both POST the envelope;
    -- core_crm posts the CoreSwift contact shape instead.
    destination        text NOT NULL DEFAULT 'off'
                       CHECK (destination IN ('off','n8n','webhook','core_crm')),
    destination_url    text,               -- webhook/n8n target (NULL = the fleet default below)
    core_crm_url       text,               -- e.g. https://coreswiftcrm.com
    core_crm_api_key   text,               -- SEALED (crate::secret_box) — never plaintext at rest
    webhook_secret     text,               -- SEALED; signs X-Quiz-Signature when present
    crm_mapping        jsonb NOT NULL DEFAULT '{}'::jsonb,
    last_test_at       timestamptz,
    last_test_ok       boolean,
    last_test_message  text,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS quiz_integrations_tenant_idx
    ON quiz_integrations (tenant_id, quiz_id);

CREATE TABLE IF NOT EXISTS quiz_delivery_jobs (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id        uuid NOT NULL,
    session_id       uuid NOT NULL REFERENCES quiz_sessions(id) ON DELETE CASCADE,
    kind             text NOT NULL CHECK (kind IN ('n8n','webhook','core_crm')),
    -- The idempotency key of the business event (contract §2). Unique per event, so a re-send is safe.
    event_id         uuid NOT NULL UNIQUE,
    destination      text NOT NULL,
    payload          jsonb NOT NULL,
    status           text NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending','sending','sent','dead')),
    attempts         integer NOT NULL DEFAULT 0,
    next_attempt_at  timestamptz NOT NULL DEFAULT now(),
    last_error       text,
    last_status_code integer,
    created_at       timestamptz NOT NULL DEFAULT now(),
    sent_at          timestamptz,
    -- One job per session per destination kind: a double-click cannot send a lead twice.
    UNIQUE (session_id, kind)
);

-- The worker's only query: due rows, oldest first.
CREATE INDEX IF NOT EXISTS quiz_delivery_jobs_due_idx
    ON quiz_delivery_jobs (next_attempt_at)
    WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS quiz_delivery_jobs_tenant_idx
    ON quiz_delivery_jobs (tenant_id, created_at DESC);
CREATE INDEX IF NOT EXISTS quiz_delivery_jobs_session_idx
    ON quiz_delivery_jobs (session_id);
