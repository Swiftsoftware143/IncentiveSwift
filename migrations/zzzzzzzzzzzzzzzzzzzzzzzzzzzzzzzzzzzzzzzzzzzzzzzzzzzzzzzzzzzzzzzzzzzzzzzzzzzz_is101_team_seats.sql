-- TEAM SEATS (David, 2027-01-02): an account owner invites people into the workspace with a ROLE
-- and per-member LIMITS. A member is an ordinary accounts row (so it can sign in and claim a
-- password through the one account_claim link) plus a team_members row that says which workspace
-- it belongs to, what role it carries and what limits apply.
--
-- tenant_id = the OWNER account (the workspace). A member's session is minted with that owner as
-- its tenant, so every existing tenant-scoped query and RLS policy works unchanged; the member's
-- own identity rides in the token as an extra claim and is what the role guard and the limits read.
CREATE TABLE IF NOT EXISTS team_members (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   uuid NOT NULL,                     -- the workspace (owner account id)
    account_id  uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    email       text NOT NULL,
    role        text NOT NULL DEFAULT 'editor',    -- 'admin' | 'editor' | 'viewer'
    limits      jsonb NOT NULL DEFAULT '{}'::jsonb,-- {"max_campaigns": N, "monthly_credits": N}
    status      text NOT NULL DEFAULT 'invited',   -- 'invited' | 'active'
    invited_by  uuid,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, email),
    UNIQUE (account_id)
);
CREATE INDEX IF NOT EXISTS idx_team_members_tenant ON team_members (tenant_id);

-- The tier entitlement: how many seats a plan includes. tier_features.limit_value carries the
-- NUMBER of seats; 0 / no row = no team seats on that plan.
INSERT INTO features (id, key, label, category, description)
SELECT gen_random_uuid(), 'team_seats', 'Team seats', 'workspace', 'How many team members this plan may invite (limit on the tier)'
WHERE NOT EXISTS (SELECT 1 FROM features WHERE key = 'team_seats');

-- Who created a campaign (a team member's own campaigns are what max_campaigns counts).
ALTER TABLE campaigns ADD COLUMN IF NOT EXISTS created_by uuid;
CREATE INDEX IF NOT EXISTS idx_campaigns_created_by ON campaigns (created_by);

-- Which team member spent a text-message credit (a member's monthly_credits limit counts these).
ALTER TABLE credit_transactions ADD COLUMN IF NOT EXISTS member_id uuid;
CREATE INDEX IF NOT EXISTS idx_credit_transactions_member ON credit_transactions (member_id, created_at);
