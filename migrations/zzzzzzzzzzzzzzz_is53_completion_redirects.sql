-- LOGIC-BASED COMPLETION REDIRECTS (kanban t_0e525c6f, David 2026-12-12).
--
-- David: "The option at completing a spin the wheel or a quiz to redirect. It should be a logic-based
-- redirect: if they answer the question a certain way they get redirected one way or the other. With
-- spin the wheel ... when they land on a win give them two different types of wins ... whichever one
-- they land on, they get redirected to a particular place."
--
-- WHY A TABLE AND NOT campaign.config: the destination is per RULE, not per campaign. A quiz needs
-- one destination per answer, a score band needs its own, a wheel needs one per winning segment, and
-- "after N plays" needs a fifth. Storing that in the config jsonb would make every reader re-implement
-- the matching and the ordering, and the console could not list what is configured.
--
-- The engine that reads this table is `src/campaign_redirects.rs`; the ONE writer is
-- `handlers::campaign_redirects_handler::replace_redirects` (the console's Redirects panel). The play
-- doors (`quiz_handler::submit_quiz`, `spin_handler::spin`) resolve rules AFTER the entry, score,
-- tags, lead and prize are stored, so a redirect can never cost a lead.
--
-- rule_kind + match_rule shape (validated in Rust before the write, so a typo answers a sentence
-- instead of a rule that silently never fires):
--   answer      {"question_id": "<uuid>", "value": "<the option string the play page posts>"}
--   segment     {"segment_id": "<prize id>"}          -- the wheel segment the visitor landed on
--   score       {"min": 0, "max": 59}                 -- percentage, the number the console shows
--   outcome     {"outcome": "qualified|disqualified|won|lost"}
--   spins       {"max_spins": 3}                      -- fires when total_spins >= max_spins
--
-- The unique index is the DB backstop under concurrency: two ACTIVE rules that claim the same trigger
-- would make the answer depend on row order, so the second one is refused by the database as well as
-- by the writer. An inactive twin is allowed (that is what the on/off switch stores).

CREATE TABLE IF NOT EXISTS public.campaign_redirects (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   uuid NOT NULL,
    campaign_id uuid NOT NULL REFERENCES public.campaigns(id) ON DELETE CASCADE,
    rule_kind   text NOT NULL
                CHECK (rule_kind IN ('answer', 'segment', 'score', 'outcome', 'spins')),
    -- `match` is reserved in SQL; the column is `match_rule` and the API/console field is `match`.
    match_rule  jsonb NOT NULL DEFAULT '{}'::jsonb,
    url         text NOT NULL CHECK (btrim(url) <> ''),
    priority    integer NOT NULL DEFAULT 100,
    is_active   boolean NOT NULL DEFAULT true,
    created_at  timestamp with time zone NOT NULL DEFAULT now(),
    updated_at  timestamp with time zone NOT NULL DEFAULT now()
);

-- The read the play doors make on every completion, and the console's list, are both by campaign.
CREATE INDEX IF NOT EXISTS campaign_redirects_campaign_idx
    ON public.campaign_redirects (campaign_id, priority);

CREATE UNIQUE INDEX IF NOT EXISTS campaign_redirects_trigger_uidx
    ON public.campaign_redirects (campaign_id, rule_kind, match_rule, is_active);

-- Tenant isolation exactly as every other campaign-scoped table in this app (see is52).
DROP TRIGGER IF EXISTS isw_set_tenant_id ON public.campaign_redirects;
CREATE TRIGGER isw_set_tenant_id BEFORE INSERT OR UPDATE ON public.campaign_redirects
    FOR EACH ROW EXECUTE FUNCTION public.isw_set_tenant_id();

ALTER TABLE public.campaign_redirects ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.campaign_redirects FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON public.campaign_redirects;
CREATE POLICY tenant_isolation ON public.campaign_redirects FOR ALL
    USING (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on')
    WITH CHECK (tenant_id = nullif(current_setting('app.tenant_id', true), '')::uuid
                           OR current_setting('app.service', true) = 'on');

COMMENT ON TABLE public.campaign_redirects IS
    'Logic-based completion destinations: one row per trigger (answer, wheel segment, score band, outcome, N spins). Read by src/campaign_redirects.rs on every quiz/spin completion; written by the console Redirects panel.';
COMMENT ON COLUMN public.campaign_redirects.match_rule IS
    'The trigger this rule answers, per rule_kind (see the migration header). API field: "match".';
