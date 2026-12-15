-- is69 — the LEGAL LIBRARY resolver (CEO rule, bus seq 6129): plumbing, not a paste-per-surface
-- store.
--
-- The chain every consumer evaluates at RUNTIME is: surface -> item override -> account default ->
-- pre-populated sample. A surface stores a REFERENCE (its item_key) or an explicit override, never
-- its own pasted copy of the text; the one resolver (`rewards::terms::load_terms_for`) reads the
-- account default here and falls through to the pre-populated sample (`reward_terms`, seeded by
-- is68) when the account has not set its own text.
--
-- Editing an account default here changes EVERY surface that reads that item — the reward result
-- page, the /legal page, the reward email — with no redeploy, which is the acceptance test this
-- table exists to pass.

CREATE TABLE IF NOT EXISTS legal_defaults (
    account_id uuid    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    item_key   text    NOT NULL,
    -- The same field shape as a reward_terms row; any present key overrides the sample.
    content    jsonb   NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, item_key)
);
