-- zzz_is43_login_throttle_durable.sql — the sign-in lockout counter becomes a TABLE
-- (kanban t_13e61c81; fleet standard t_3c249820, already shipped in ADASwift migrations/044 and
-- missedcallrespondr migrations/000077).
--
-- WHY THIS EXISTS
--   `src/login_throttle.rs` kept its counters in `Arc<Mutex<HashMap<String, Entry>>>` — process
--   memory only. Two consequences, both measured as defects against the fleet standard:
--     * a restart (deploy, `docker restart`, crash-loop) cleared EVERY lock, and a restart is
--       exactly when a retrying attacker knocks;
--     * two processes could not share a count, so a second replica enforced half the standard.
--   The counter is now a row. Nothing else about the rule changes: 5 failures per account and per
--   address inside 15 min, then 15/30/60/120/240 minutes (capped at 4 h), offence forgotten after
--   24 h of quiet, refusal sentence + `Retry-After` unchanged.
--
-- WHAT IS STORED
--   login_attempts  ONE ROW PER (door, key_kind, key_value): the current burst's attempt count,
--                   when that burst's window opened, and when the key last failed. `key_value`
--                   holds ONLY a digest or a client address — `sha256(lower(trim(email)))` for an
--                   account, the reset-token digest for the reset door's account arm, the client
--                   address for the address arm — so this table is not a list of customer emails.
--                   The row is reset to 0 when a lock is taken (the failures that paid for the
--                   lock are spent) and DELETEd on a success.
--   login_lockouts  one row per LOCK EVENT. `locked_until` is the deadline the refusal reads, so a
--                   live lock survives a restart; `level` records the backoff rung (derived from
--                   the locks this key took in the previous 24 h); `failures` records what tripped
--                   it. A lock is a DEADLINE — hammering never inserts a second row, it only
--                   shrinks the remaining wait.
--
-- NOTE ON `door`: 'login', 'forgot' and 'reset' are counted SEPARATELY on purpose. A sign-in lock
--   must not refuse the password-reset door (the refusal sentence tells the customer to reset), and
--   hammering the reset door must never spend the sign-in allowance. 'forgot' (a reset REQUEST) is
--   distinct from 'reset' (the token being spent) for the same reason.
--
-- Idempotent by construction: every statement is IF NOT EXISTS, so a fresh install and a re-run
-- both land the same schema and neither touches existing rows.

CREATE TABLE IF NOT EXISTS login_attempts (
    door              TEXT        NOT NULL CHECK (door IN ('login', 'forgot', 'reset')),
    -- 'acct' (email digest), 'token' (reset-token digest) or 'ip' (client address).
    key_kind          TEXT        NOT NULL CHECK (key_kind IN ('acct', 'token', 'ip')),
    key_value         TEXT        NOT NULL,
    -- Failed attempts in the CURRENT window. Reset to 0 when this key takes a lock.
    attempts          INTEGER     NOT NULL DEFAULT 0,
    window_started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_attempt_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (door, key_kind, key_value)
);

-- The prune reads this; the limiter itself reads by primary key.
CREATE INDEX IF NOT EXISTS idx_login_attempts_age ON login_attempts (last_attempt_at);

CREATE TABLE IF NOT EXISTS login_lockouts (
    id            BIGSERIAL PRIMARY KEY,
    door          TEXT        NOT NULL CHECK (door IN ('login', 'forgot', 'reset')),
    key_kind      TEXT        NOT NULL CHECK (key_kind IN ('acct', 'token', 'ip')),
    key_value     TEXT        NOT NULL,
    locked_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The deadline a refusal reads: `SELECT ... WHERE locked_until > now()`.
    locked_until  TIMESTAMPTZ NOT NULL,
    -- Attempts counted when the lock was taken (what tripped it, for the audit line).
    failures      INTEGER     NOT NULL,
    lock_seconds  INTEGER     NOT NULL,
    -- Backoff rung, 0-based: 0 = 15 min, 1 = 30, 2 = 60, 3 = 120, 4 = 240.
    level         INTEGER     NOT NULL
);

-- The one read on the hot path: "is there a live lock for this door's account or address arm?"
CREATE INDEX IF NOT EXISTS idx_login_lockouts_active
    ON login_lockouts (door, key_kind, key_value, locked_until DESC);
CREATE INDEX IF NOT EXISTS idx_login_lockouts_age
    ON login_lockouts (locked_at);
