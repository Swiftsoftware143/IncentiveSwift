-- 20261207_quiz_gate.sql — lead capture BEFORE the quiz, with standard fields mapped by name.
--
-- WHY (David 2026-12-07): a business often wants the email or phone BEFORE the quiz starts, so an
-- abandoned quiz still leaves a contact. And a field called "Email" should not have to be hand-wired
-- every time — the standard fields (first name, last name, email, phone, business name) are known to
-- the app, and a custom field is the only thing that needs a decision.
--
-- The gate itself lives inside the quiz document (D1: authoring shape is data), so no column for it.
-- What we store per response is the captured values and which of them we could NOT map — that list is
-- what the console shows as "needs mapping", and it is the honest record of a field nobody claimed.

ALTER TABLE quiz_responses
    ADD COLUMN IF NOT EXISTS lead jsonb NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS unmapped_fields text[] NOT NULL DEFAULT '{}';

-- A lead captured at the gate should be findable by the address the visitor typed, even if they
-- abandoned before finishing: email is already a column on quiz_responses.
CREATE INDEX IF NOT EXISTS quiz_responses_email_idx ON quiz_responses (lower(email)) WHERE email IS NOT NULL;
