-- Reward bank: define a reward ONCE per workspace, deliver it everywhere (kanban t_bdb1eb18).
--
-- David's model (2026-12-12): a reward is defined ONCE in a workspace-level bank — name, value,
-- stock and HOW IT IS DELIVERED (destination + mapping + message) — and every campaign refers to
-- that reward by id. Delivery is implemented and tested ONCE per reward, not once per campaign, so
-- editing a campaign can never break delivery.
--
-- ADDITIVE ONLY: no existing row, column or table is changed in a destructive way.
--   * `campaign_reward_tiers.reward_id` is NULLABLE — a tier with no reward_id behaves exactly as
--     it did before this file (coupon_pool / manual / static_code delivery).
--   * `campaign_prize_inventory.reward_id` is NULLABLE — a wheel segment with no reward_id keeps
--     its old per-campaign delivery path.
--
-- `reward_deliveries` is the ONE outbox job for a reward win. Approval flips the SAME row from
-- `awaiting_approval` to `queued` — it never creates a second job — and exactly one worker
-- (`src/rewards/delivery.rs`) drains it. The row is also the audit trail: what was rendered, which
-- integration it went to, the claim link the provider returned, and why it failed if it did.

CREATE TABLE IF NOT EXISTS public.rewards (
    id                     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id              uuid NOT NULL,
    workspace_id           uuid NOT NULL REFERENCES public.workspaces(id) ON DELETE CASCADE,
    name                   text NOT NULL CHECK (btrim(name) <> ''),
    kind                   text NOT NULL DEFAULT 'certificate'
                           CHECK (kind IN ('certificate', 'coupon', 'points', 'custom')),
    value_cents            integer NOT NULL DEFAULT 0 CHECK (value_cents >= 0),
    -- How this reward reaches the winner. 'email' mails the rendered message + code/claim link;
    -- 'claim_link' calls the provider to mint a link (shown on screen, mailed if there is an
    -- address); 'webhook' POSTs the win to an Integration Center target; 'none' shows it on screen
    -- only (the code is still stored on the delivery row).
    delivery_kind          text NOT NULL DEFAULT 'none'
                           CHECK (delivery_kind IN ('email', 'claim_link', 'webhook', 'none')),
    delivery_integration_id uuid REFERENCES public.integration_targets(id) ON DELETE SET NULL,
    delivery_template_id   uuid REFERENCES public.email_templates(id) ON DELETE SET NULL,
    -- Custom copy for THIS reward, stored in the database (never in source). Blank means "use the
    -- account's `reward_delivery` template", which is seeded below and editable in Settings.
    delivery_subject       text,
    delivery_body          text,
    -- Where the provider's claim link sits in its JSON answer (dot path, e.g. `data.claim_url`).
    -- Blank means `claim_url` at the top level.
    claim_link_path        text,
    -- Stock across EVERY campaign that uses this reward (NULL = unlimited).
    inventory_cap          integer CHECK (inventory_cap IS NULL OR inventory_cap >= 0),
    inventory_used         integer NOT NULL DEFAULT 0 CHECK (inventory_used >= 0),
    -- Per-reward override of the workspace rule: false = always ask the owner before sending.
    auto_deliver           boolean NOT NULL DEFAULT true,
    is_active              boolean NOT NULL DEFAULT true,
    created_at             timestamptz NOT NULL DEFAULT now(),
    updated_at             timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS rewards_workspace_idx
    ON public.rewards (workspace_id, is_active, lower(name));

CREATE TABLE IF NOT EXISTS public.reward_deliveries (
    id                uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id         uuid NOT NULL,
    workspace_id      uuid NOT NULL REFERENCES public.workspaces(id) ON DELETE CASCADE,
    reward_id         uuid NOT NULL REFERENCES public.rewards(id) ON DELETE CASCADE,
    campaign_id       uuid REFERENCES public.campaigns(id) ON DELETE SET NULL,
    contact_id        uuid REFERENCES public.contacts(id) ON DELETE SET NULL,
    entry_id          uuid,
    -- The reward's value at issue time (a later edit of the reward never rewrites history).
    value_cents       integer NOT NULL DEFAULT 0,
    code              text NOT NULL,
    recipient_email   text,
    -- awaiting_approval -> queued (approval flips THIS row) -> sent | failed | suppressed
    -- denied          -> the owner refused it (terminal)
    -- out_of_stock    -> the bank's stock was gone at issue time (terminal, never sent)
    status            text NOT NULL DEFAULT 'queued'
                      CHECK (status IN ('awaiting_approval', 'queued', 'sent', 'failed',
                                        'suppressed', 'denied', 'out_of_stock')),
    requires_approval boolean NOT NULL DEFAULT false,
    approved_at       timestamptz,
    approved_by       text,
    claim_url         text,
    -- What was actually rendered/handed over, for the operator (subject, body, destination).
    rendered          jsonb NOT NULL DEFAULT '{}'::jsonb,
    attempts          integer NOT NULL DEFAULT 0,
    last_error        text,
    sent_at           timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS reward_deliveries_bank_idx
    ON public.reward_deliveries (workspace_id, created_at DESC);
CREATE INDEX IF NOT EXISTS reward_deliveries_queue_idx
    ON public.reward_deliveries (status, created_at)
    WHERE status = 'queued';

-- One workspace setting: rewards worth MORE than this need the owner's approval before sending.
-- 0 (the default) = everything is instant.
ALTER TABLE public.workspaces
    ADD COLUMN IF NOT EXISTS reward_approval_threshold_cents integer NOT NULL DEFAULT 0;

-- Reward references: nullable and additive. An old row is untouched.
ALTER TABLE public.campaign_reward_tiers
    ADD COLUMN IF NOT EXISTS reward_id uuid REFERENCES public.rewards(id) ON DELETE SET NULL;
ALTER TABLE public.campaign_prize_inventory
    ADD COLUMN IF NOT EXISTS reward_id uuid REFERENCES public.rewards(id) ON DELETE SET NULL;

-- Tenant derivation + isolation, exactly like every other workspace/campaign-scoped table
-- (see zzzzzzzzzzzzzzz_is53_completion_redirects.sql): the trigger reads the parent workspace and
-- the policy fails closed when no scope is set.
INSERT INTO public.tenant_scope_map (child_table, parent_table, parent_column, note)
VALUES
    ('rewards', 'workspaces', 'workspace_id', 'reward bank row — tenant from its workspace'),
    ('reward_deliveries', 'workspaces', 'workspace_id', 'reward outbox row — tenant from its workspace')
ON CONFLICT (child_table) DO NOTHING;

DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.rewards;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.rewards
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.reward_deliveries;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.reward_deliveries
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();

ALTER TABLE public.rewards ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.rewards FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.rewards;
CREATE POLICY tenant_isolation ON public.rewards FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

ALTER TABLE public.reward_deliveries ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.reward_deliveries FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.reward_deliveries;
CREATE POLICY tenant_isolation ON public.reward_deliveries FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'app_incentiveswift') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.rewards TO app_incentiveswift;
        GRANT SELECT, INSERT, UPDATE, DELETE ON public.reward_deliveries TO app_incentiveswift;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'mcp_reader') THEN
        GRANT SELECT ON public.rewards TO mcp_reader;
    END IF;
END $$;

-- The ONE default message a reward uses when it carries no copy of its own. Editable in the app
-- (Settings → Email templates); nothing here lives in source at send time.
INSERT INTO public.email_templates (template_type, name, subject, body, html_body, is_default, aid)
SELECT 'reward_delivery',
       'Reward delivery',
       'Your reward from {{workspace_name}}: {{reward_name}}',
       'Hi {{first_name}},

You won {{reward_name}} ({{reward_value}}) in {{campaign_name}}.

Your reward code: {{reward_code}}
{{#if claim_link}}Claim your reward here: {{claim_link}}
{{/if}}
Keep this message — it is how you claim your reward.',
       '<p>Hi {{first_name}},</p>
<p>You won <strong>{{reward_name}}</strong> ({{reward_value}}) in {{campaign_name}}.</p>
<p>Your reward code: <strong>{{reward_code}}</strong></p>
{{#if claim_link}}<p>Claim your reward here: <a href="{{claim_link}}">{{claim_link}}</a></p>
{{/if}}
<p>Keep this message — it is how you claim your reward.</p>',
       true,
       NULL
WHERE NOT EXISTS (
    SELECT 1 FROM public.email_templates WHERE template_type = 'reward_delivery' AND is_default = true
);

-- Told to the owner when a reward over their approval threshold is waiting. Sent through the same
-- durable queue (`pending_emails`) as every other transactional message.
INSERT INTO public.email_templates (template_type, name, subject, body, html_body, is_default, aid)
SELECT 'reward_approval_needed',
       'Reward needs your approval',
       'A {{reward_value}} reward is waiting for your approval',
       'Hi,

A winner in "{{campaign_name}}" earned {{reward_name}} ({{reward_value}}), which is over your approval threshold of {{threshold}}.

Nothing has been sent yet. Open Rewards → Pending approvals to approve or decline it:
{{console_url}}

— {{workspace_name}}',
       '<p>A winner in <strong>{{campaign_name}}</strong> earned <strong>{{reward_name}}</strong> ({{reward_value}}), which is over your approval threshold of <strong>{{threshold}}</strong>.</p>
<p>Nothing has been sent yet. Open <a href="{{console_url}}">Rewards → Pending approvals</a> to approve or decline it.</p>',
       true,
       NULL
WHERE NOT EXISTS (
    SELECT 1 FROM public.email_templates WHERE template_type = 'reward_approval_needed' AND is_default = true
);

COMMENT ON TABLE public.rewards IS
    'Workspace reward bank: define a reward and its delivery ONCE, reference it from any campaign (kanban t_bdb1eb18).';
COMMENT ON TABLE public.reward_deliveries IS
    'The ONE outbox job per reward win: approval flips this row queued, one worker sends it (kanban t_bdb1eb18).';
