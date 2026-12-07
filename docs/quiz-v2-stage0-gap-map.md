# IncentiveSwift quiz v2 — Stage 0 gap map (read-only audit)

**Date:** 2026-12-07 · **Lane:** prime · **Card:** t_3a932ff2 · **Stage 0 of 7 — READ ONLY**

Nothing in this stage changed the schema, the code, the deploy or any customer data. Every
line below is either a file:line in the repo or a query result from the live database.

**What was inspected**

| Thing | Value |
|---|---|
| Repo | `/opt/swift/apps/IncentiveSwift` @ `b9e803bb` (main, clean tree) |
| Live container | `incentiveswift` — image-baked binary, sha256 `7ce41a90738c4451c0eabebb5f1333696975f5e6763e6d33be74f48da6223b7e` |
| Live DB | `incentiveswift` on `swift-postgres` (read via `/opt/swift/bin/fleet-sql.sh`) |
| Last quiz-code commit | `fa2fc633` 2026-12-02 (`src/handlers/quiz_handler.rs`, `src/db/questions_answers.rs`) — inside the deployed build |
| Migrations | 162 files; quiz-relevant: `00018_quiz_correct_answers.sql`, `00016_iqs_campaign_link.sql`, `00022_iqs_funnels.sql`, `20260926_quiz_mechanic_entitlement.sql`, `20261002_quiz_followup_promises_the_score.sql` |

**Measured row counts (live, 2026-12-07)**

```
campaigns 2   questions 0   answers 0   entries 0   contacts 7   accounts 7
iqs_funnels 0   iqs_questions 0   iqs_submissions 0
tags 87   contact_tags 0   campaign_crm_mapping 0   calendar_events 0
```

**The two live campaigns — and what they actually are**

| slug | type | status | config |
|---|---|---|---|
| `demo-spin-to-win-de17ae96` | `spin_wheel` | active | `prize_pool.prizes[2]`, weights 70/25 |
| `zaarhub-rewards-entry` | `spin_wheel` | active | `{}` |

Both are **spin wheels, not quizzes**, and `questions` is empty. So "the 2 live campaigns are the
migration test material" means: they are the **behaviour-preservation witnesses** — nothing may
change about how they play. There is **no live quiz data anywhere in the database**, which is the
single most important fact in this audit (see §4).

---

## 1. Table-by-table map

### 1.1 DEFINITION — where the quiz is authored (five parallel shapes today)

| Where | Columns / keys | Read by |
|---|---|---|
| **`questions`** (quiz / trivia, 0 rows) | `id uuid`, `campaign_id uuid → campaigns ON DELETE CASCADE`, `question_key text NOT NULL`, `question_text`, `question_type` (single/multiple/text/numeric), `sort_order int`, `correct_answer text`, `score_weight int = 1`, `options jsonb` (comment says "JSON array of strings"), `crm_field`, `crm_field_type`. **No `updated_at`, no `deleted_at`, no unique `(campaign_id, question_key)`.** | `db::questions_answers::get_campaign_questions` (authoring, includes `correct_answer`) and `get_campaign_questions_public` (public, no `correct_answer`); `score_quiz_submission` |
| **`campaigns.config.questions`** | JSON array. Personality: `{question, options[2]}` or `{question,a,b}` — *first option = "a", second = "b"*. Chat: `chat_flow[]` / `questions[]` of strings | `handlers/surface_handler.rs:728` (play payload), `www-app/play.html:419`, `handlers/chat_handler.rs:44-70`, `mechanics/scoring.rs::calculate_personality` |
| **`campaigns.config.rules` + `config.outcomes`** (long_form_qualifier) | `rules[{question:<question_key string>, answer:<expected text>, score, outcome, tag}]`; `outcomes[{min_score,label,tag,redirect_url}]` | `handlers/long_form_qualifier_handler.rs:94-184` |
| **`iqs_questions`** (IQS funnel — the mature one, 0 rows) | `id uuid`, `funnel_id`, `question_key`, `question_text`, `question_type`, `sort_order`, `required bool`, `options jsonb` = `[{label,value,score,tag}]`, `config jsonb` = `{show_if:{depends_on:<question_key>,operator:equals\|not_equals\|contains,value}}`, `crm_field`, `crm_field_type` | `handlers/iqs_handler.rs:669-703` (public play), `:706-1090` (submit scoring), builder UI `www-app/iqs.html:281-460` |
| **`iqs_funnels.config`** | `passing_score` (default 70), `classification_ranges[{label,min,tag}]`, `max_attempts` (default 1), `redirect_url`; column `source_tag` | `handlers/iqs_handler.rs:896-954` |
| **`campaigns.outcome_tags`** (jsonb) | **Two incompatible vocabularies in one column**: (a) ARRAY `[{label,min_score,max_score,tag}]` read by `determine_persona` (`db/questions_answers.rs:268`); (b) OBJECT `{winner_threshold,winner,runner_up_threshold,runner_up}` read by the generic entry path (`handlers/entries.rs:807-838`) | quiz submit and generic entries |
| **`campaigns.config.passing_score`** | float, default 70.0 | `handlers/quiz_handler.rs:214-218` |

> A quiz therefore has **no single definition document**. The same quiz concept is expressed as
> table rows (shape A), an array inside a campaign blob (B, C), a second table pair (D) and a
> third blob column with two shapes (E). Editing one does not update the other.

### 1.2 RESPONSE — what a submission records today

| Where | Columns | Written by |
|---|---|---|
| **`entries`** (0 rows — the app's real "lead" in IncentiveSwift, `src/features.rs`) | `id`, `contact_id`, `campaign_id`, `answers jsonb`, `score int`, `outcome text`, `tags_applied text[]`, `delivered`, `delivered_at`, `delivery_attempts`, `created_at`, `utm_source/medium/campaign`, `referrer_url`, `page_url`, `user_agent`, `ip_address` | `handlers/quiz_handler.rs:325` (direct INSERT), `db/entries.rs::create_entry:55` (long_form, spin, generic) |
| **`answers`** (0 rows) | `id`, `entry_id → entries ON DELETE CASCADE`, `question_id → questions **ON DELETE CASCADE**`, `value text`, `raw_value jsonb`, `created_at` | `questions_answers::create_answer`, called per answer at `quiz_handler.rs:354` |
| **`iqs_submissions`** (0 rows) | `id`, `funnel_id`, `contact_id`, `answers jsonb` (array of `{question_id,question_key,value,score,skipped?}`), `total_score`, `outcome` (qualified/disqualified), `tags_applied text[]`, `source jsonb`, `classification` (Hot/Warm/Cold), `created_at` | `iqs_handler.rs:964` |
| **`contacts.notes2`** | comma-joined tag string | `long_form_qualifier_handler.rs:187` |

Quiz submit writes: one `entries` row whose `answers` JSON is **only**
`{persona, persona_tag, crm_fields}` — **the raw answers are not in the entry** — plus one
`answers` row per answered question. There is **no session id and no definition/version id on any
row**:

- `entries` has no `version_id`, `session_id`, `definition_id`.
- `answers` points at `questions.id`, which **mutates on edit and cascades the answer rows away on
  delete**.
- `iqs_submissions` points at `iqs_questions.id` only by value inside JSON, and at `funnel_id`.

### 1.3 ACTIVATION — what carries tags / score to the CRM

| Where | Columns | Notes |
|---|---|---|
| `entries.tags_applied text[]` | the tag string(s) applied by the play | Quiz writes exactly one: the persona tag, else `<tag_namespace>_entrant` (`quiz_handler.rs:313-319`) |
| `contact_tags` (`contact_id`,`tag_id`,`source`) + `tags` (87 rows) | the **real** CRM tag store | Written by `db::contacts::assign_contact_tag` / `ensure_tag_named`. **Only IQS submit and the manual contacts API call it** — the quiz path and `entries::create_entry` do not (`grep ensure_tag_named src/` → contacts.rs, iqs_handler.rs only) |
| `contacts.notes2` | comma-joined tags | long_form path only — a third place tags live |
| `campaign_crm_mapping` (0 rows) | `campaign_id`, `source_field`, `crm_system`, `crm_field_type`, `crm_field_key` | Campaign-level CRM field config. **No writer in the quiz path; no console UI wiring found** |
| `questions.crm_field` / `crm_field_type` | per-question CRM key | Quiz builds `crm_fields{"<type>_<field>":"<answer>"}` plus `quiz_score/max_score/percentage/persona/passed` (`quiz_handler.rs:238-262`), stored **inside `entries.answers`** and passed to the delivery hub |
| Delivery | `campaigns.delivery_config` → `delivery::integration_hub::execute_delivery` (email / webhook targets / redirect / autoresponder), `delivery::coreswift_external::push_entry_to_coreswift` / `push_iqs_submission_to_coreswift` | Fires for quiz (`quiz_handler.rs:365-430`), with CRM field mapping for IQS (`iqs_handler.rs:1068-1090`) |
| Calendar | `calendar_events` (`tenant_id`, `campaign_id`, `contact_id`, `title`, `starts_at`, …) — 0 rows | Generic authenticated tenant calendar CRUD at `/api/v1/calendar-events` (`main.rs:1163-1171`). **No band field, no public booking route, nothing a quiz result reaches** |

---

## 2. Gap list against the three layers

Status legend: **HAVE** = present and load-bearing today · **PARTIAL** = something exists but is
not the shape the model needs · **MISSING** = nothing.

### Layer 1 — versioned JSON/DAG definition

| # | Requirement | Status | Evidence |
|---|---|---|---|
| 1.1 | One definition document per quiz | **MISSING** | five parallel shapes (§1.1); no `quiz_*` table exists (`information_schema` search for `version\|snapshot\|revision\|publish` → 0 rows) |
| 1.2 | Immutable id per question | **HAVE** | `questions.id uuid`, `iqs_questions.id uuid`; answers key on it |
| 1.3 | Immutable id per answer option | **MISSING** | quiz `options` are bare strings (or the builder's `{values:[…]}`); IQS options are `{label,value,score,tag}` with **no id**; `answers.value` stores the option **text**, so renaming an option orphans every historical answer |
| 1.4 | Branching / `next_step` per option | **PARTIAL** | IQS `config.show_if{depends_on:<question_key>,operator,value}` (conditional *showing*, evaluated after the fact in `iqs_handler.rs:789-812`); long_form `config.rules`; quiz/personality are strictly linear by `sort_order`. No option→next-question edge, no jump-to-result, no opt-in node |
| 1.5 | Points per option | **PARTIAL** | IQS `options[].score` (HAVE, enforced `iqs_handler.rs:854-869`); quiz has only per-*question* `score_weight` and equality against `correct_answer`, and the console hardcodes `score_weight:1` (`public/index.html:2380`) |
| 1.6 | Tags per option | **PARTIAL** | IQS `options[].tag` + `funnel.source_tag` + `classification_ranges[].tag` → real `contact_tags` rows. Quiz has one campaign-level persona tag only |
| 1.7 | Frozen published version (`version_no`, `published_at`, exact JSON, read-only) | **MISSING** | no table, no column, no route. `campaigns.status` (draft/active) is a switch, not a snapshot: editing a live campaign changes what the next visitor sees and how past answers are interpreted |
| 1.8 | Draft vs published separation | **PARTIAL** | `campaigns.status` gates play (`quiz_handler.rs:200`) but there is no draft copy; the console edits the live rows in place |
| 1.9 | Public read of a published version, cacheable at the edge | **MISSING** | public reads exist (`GET /api/v1/play/:campaign_id/questions`, `GET /api/v1/iqs/play/:slug`) but carry no version and **no `Cache-Control` anywhere in `src/`** (`grep -i cache-control` → 0 hits) |
| 1.10 | Submit validates the path against the version | **PARTIAL** | unknown `question_id` is refused (`iqs_handler.rs:815`); but nothing ties the submitted set to what the visitor was served — a client may post any subset of the campaign's questions, in any order, any number of times |

### Layer 2 — session/response bound to the version

| # | Requirement | Status | Evidence |
|---|---|---|---|
| 2.1 | Session id per play | **MISSING** | no session concept; `entries.id` is created *at the end* of the flow |
| 2.2 | Response row carries `version_id` | **MISSING** | no such column on `entries`, `answers`, `iqs_submissions` |
| 2.3 | Answers map as submitted (including skips) | **PARTIAL** | IQS keeps `skipped:true` records; quiz keeps one `answers` row per answered question but **`entries.answers` omits the raw answers entirely** |
| 2.4 | Computed score preserved | **HAVE** | `entries.score`, `iqs_submissions.total_score` (+ `percentage` recomputable) |
| 2.5 | Collected tags preserved | **HAVE** | `entries.tags_applied`, `iqs_submissions.tags_applied` |
| 2.6 | Timestamps | **HAVE** | `created_at` on all three |
| 2.7 | History survives later edits/deletes | **MISSING** | `answers.question_id` **ON DELETE CASCADE** — deleting a question deletes its history; editing `question_text`/`options` silently rewrites what the stored `value` meant; no `updated_at` on `questions` |
| 2.8 | Attempt/session cap enforced | **MISSING** | `iqs_funnels.config.max_attempts` is written by the builder (`iqs_handler.rs:289`) and **read by nothing** (`grep max_attempts src/` → only the CoreSwift retry column) |

### Layer 3 — CRM / lead activation

| # | Requirement | Status | Evidence |
|---|---|---|---|
| 3.1 | Clean tags written to the contact | **PARTIAL** | IQS → `contact_tags` (with `source='iqs_submission'`) HAVE; **quiz → `entries.tags_applied` only**, no `contact_tags` row, so a quiz tag is invisible to segments/CRM; long_form → `contacts.notes2` string |
| 3.2 | Zero-party payload (Q/A + score + band) delivered | **PARTIAL** | `crm_fields` built from `questions.crm_field` and shipped to the delivery hub + CoreSwift; but the quiz entry's own `answers` JSON drops the raw answers, and the CRM payload carries no band label |
| 3.3 | CRM field mapping | **HAVE** | `campaign_crm_mapping` + `questions.crm_field/crm_field_type` + `tier → crm_field` mapping in `iqs_handler.rs:1068`; note 0 rows and the console only ever emits `custom_field` |
| 3.4 | Band → next action | **PARTIAL** | bands carry `tag` and `redirect_url` (long_form `config.outcomes`, IQS `config.redirect_url`); `outcome_tags` (quiz) carries **no** action key at all |
| 3.5 | Per-band booking calendar | **MISSING** | `calendar_events` is a generic authenticated CRUD with no band, no quiz link and no public booking endpoint |

### Defects noticed while auditing (not fixed here — this stage is read-only)

1. **Options shape drift breaks the quiz player.** The console saves `options:{values:[…]}`
   (`public/index.html:2379`), but the served player only accepts a bare array —
   `var opts = Array.isArray(q.options) ? q.options : []` (`www-app/play.html:489`) — so a quiz
   authored in the console renders as **free-text inputs** instead of choice rows, and scoring
   becomes typed-string equality against `correct_answer`.
2. **Deleting a question destroys its history** (cascade, §2.7).
3. **The public IQS read leaks the scoring rulebook**: `GET /api/v1/iqs/play/:slug` returns
   `questions` wholesale (including `options[].score` and `options[].tag`) **and** `funnel.config`
   (including `passing_score` and `classification_ranges`) — `iqs_handler.rs:669-703`.
4. **The long-form qualifier leaks its answer key**: the play payload ships
   `config` (only `marketing_boost` is filtered — `security/public_projection.rs:45`) which
   contains `config.rules[].answer`, i.e. the expected answer text.
5. **`PublicQuestion` exposes `score_weight`** to anonymous callers (`db/questions_answers.rs:33`).
6. **No quiz tests at all** — `tests/` holds `entries`, `feature_gate`, `payload_contract`,
   `raffle_draw`, `treasury_rule`; `grep -ril quiz tests/` → nothing.
7. **No band → calendar exists to migrate**: nothing links a score band to a bookable slot.

---

## 3. Recommendation: add a versioned JSONB layer **alongside** the tables

**Evidence for "alongside", not "migrate now":**

- The only live definition rows are `questions` = 0 and `iqs_questions` = 0. There is **nothing to
  migrate and nothing to lose**, so the usual argument for a big-bang migration (avoiding a
  half-migrated state) does not apply — but the argument against it does:
- **Six code paths read the existing shapes**: `score_quiz_submission` / `get_campaign_questions`
  (`db/questions_answers.rs`), the public play feed and submit (`handlers/quiz_handler.rs`), the
  play payload (`handlers/surface_handler.rs:690-760`), the console question editor
  (`public/index.html:2278-2400`), the IQS play/submit pair (`handlers/iqs_handler.rs`), and the
  CoreSwift push which resolves `question_id → question_text` out of `questions`
  (`iqs_handler.rs:1068`). A destructive migration must rewrite all of them in one deploy, and
  `answers.question_id` + `iqs_questions` FKs must be repointed under CASCADE — a mistake there is
  unrecoverable, since the FK already deletes history.
- **The deploy gate is from-zero.** Every migration in this repo must apply to an empty database
  (`161 migrations, 140/140 tables` on the last verified from-zero run). Dropping/altering columns
  that earlier migrations create (00018 adds `options`, `correct_answer`, `score_weight`; the IQS
  chain adds `show_if` semantics) means either editing shipped migrations or shipping a
  compensating migration — both are risk taken for zero data gain today.

**Shape to add (Stage 1's job — recorded here so the decision is on the record):**

```
quiz_definitions(id, account_id, campaign_id, slug, title, status, created_at, updated_at)
quiz_versions(id, definition_id, version_no int, published_at, published_by,
              definition jsonb,          -- the frozen DAG: questions[] + options[] each with uuid,
              checksum text,             -- next_step, points, tags[]; bands[] with min/max/tag/action
              UNIQUE(definition_id, version_no))   -- INSERT-only; UPDATE/DELETE refused in code
quiz_responses(id, version_id, definition_id, campaign_id, session_id uuid,
               contact_id, entry_id, answers jsonb, score int, max_score int, band text,
               tags text[], started_at, completed_at)
```

**What breaks in each case**

| | Add alongside (recommended) | Migrate the tables |
|---|---|---|
| Existing quiz play | untouched — old reader keeps serving `questions` | must rewrite play feed + submit + scoring + console editor in one deploy |
| `answers` history | untouched | FK repoint + cascade risk; historical `value` text means nothing after `options` gain ids |
| Live spin campaigns | untouched (they read none of this) | still untouched, but the blast radius of the deploy now includes the shared `campaigns.config` and `entries` writers |
| Console | keeps writing the old tables until Stage 6 (Stage 1 must state the precedence: new UI → new tables, old UI → old tables, never both) | console must ship in the same deploy or operators silently edit a dead store |
| Rollback | delete the new tables; nothing observed them | no rollback without a data restore |
| Cost | temporary duplication + a parity test | one large, destructive, unrollbackable change |
| Gate risk | new migration only adds tables (from-zero safe) | edits to existing migrations / column drops threaten the from-zero gate |

**The one thing that must be written down in Stage 1** (otherwise add-alongside becomes drift):
the read precedence and a **parity test** that the backfilled v1 JSON reproduces today's
`questions` rows byte-for-byte in meaning (key, text, type, order, options, correct answer,
weight, crm_field) — run before any behaviour can diverge.

---

## 4. Migration risk for the 2 existing campaigns + what a v1 backfill must preserve

**Risk: LOW, and measurable.** Both live campaigns are `spin_wheel` and none of the quiz tables
has a single row (`questions 0 · answers 0 · entries 0 · iqs_* 0`). So:

- A backfill of "the 2 campaigns into a v1 definition" has **no quiz content to convert** — it
  produces 0 quiz versions today. The work is the *shape*, not the data.
- The real risk is **behavioural**, not data loss: `campaigns`, `entries`, `contacts` and the
  delivery hub are shared by spin. Stage 1 must prove the spin wheel did not move, with a before/
  after diff of `GET /api/v1/play/<slug>` for both live slugs (same keys, same values) and a spin
  entry probe on the scratch DB — **not** on live customer rows.
- `outcome_tags` is `{}` on both live campaigns, so neither shape (array vs object) is exercised
  today. Any consolidation of that column must keep **both** readers working for existing rows.

**What a v1 backfill has to preserve, per quiz**

1. **Questions** — id (so existing `answers.question_id` keeps pointing at something), `question_key`,
   `question_text`, `question_type`, `sort_order`.
2. **Options** — exact strings/values in exact order; and, once options gain uuids, a mapping that
   keeps the old `value` text scorable against `correct_answer`.
3. **Branching** — none in the quiz type today; the v1 DAG must still be able to express IQS's
   `show_if{depends_on:<question_key>,operator,value}` semantics, because that is the only
   branch-like behaviour shipped and it is keyed on `question_key`, not on an id.
4. **Points** — `score_weight` per question (default 1, hardcoded by the console) and, for IQS,
   `options[].score`; the scoring rule that "only questions present in the submission count toward
   `max_score`" (`score_quiz_submission`) must be restated, or historical percentages change.
5. **Tags** — `tag_namespace` prefixing (`<namespace>_<tag>`, `long_form_qualifier_handler.rs:143`),
   the persona tag fallback `<namespace>_entrant`, `funnel.source_tag`, `options[].tag`,
   `classification_ranges[].tag`.
6. **Band → calendar mapping** — **nothing exists to preserve**. The band model today is
   `outcome_tags` array `[{label,min_score,max_score,tag}]` (semantics: *first* match wins,
   inclusive both ends, default "General") plus `determine_persona`'s fallback ladder at
   80/60/40 %, and separately `config.outcomes[{min_score,label,tag,redirect_url}]` with
   *highest* `min_score` wins. A v1 band list must therefore carry, per band: `min`, `max`, `label`,
   `tag`, and an **empty** `action`/calendar slot that Stage 4 fills. Do not invent a calendar
   during the backfill.
7. **Pass mark** — `config.passing_score` (default 70.0) and the `passed` boolean derived from it.
8. **The public/private split** — `correct_answer` must never appear on a public payload. Today
   that is guaranteed only by two separate endpoints (`list_campaign_questions` authenticated vs
   `play_campaign_questions` public). The versioned public read must keep that guarantee explicitly
   rather than relying on "the JSON just doesn't include it".

---

## 5. Already built — do not rebuild in Stage 1

| Existing piece | Where | Reuse as |
|---|---|---|
| UUID identity on questions + per-answer rows | `questions.id`, `answers(entry_id, question_id, value, raw_value)` | the identity scheme the DAG needs; extend to options |
| Per-option points **and** tags, enforced server-side | `iqs_handler.rs:854-885`, builder `www-app/iqs.html:424-425` | the scoring/tag semantics of the new DAG |
| Conditional branching (`show_if`) + its builder | `iqs_handler.rs:780-812`, `www-app/iqs.html:359-395` | the branch node semantics (currently keyed by `question_key` — convert to uuid) |
| Scoring bands with tags | `iqs_funnels.config.classification_ranges` + `iqs_handler.rs:931-954`; `outcome_tags` array + `determine_persona`; long_form `resolve_outcome` (highest `min_score` wins — the fix for "80 points came back Cold") | the band model and its resolver |
| Pass mark + qualified/disqualified outcome | `iqs_handler.rs:895-929`, `quiz_handler.rs:214-228` | version scoring contract |
| Real CRM tags | `db::contacts::ensure_tag_named` / `assign_contact_tag`, `tags` (87 rows), `contact_tags` | layer 3 writes — **the quiz path should simply call what IQS already calls** |
| CRM field mapping → payload | `questions.crm_field`, `campaign_crm_mapping`, `iqs_handler.rs:1068-1090`, `delivery::coreswift_external` | the zero-party payload |
| Delivery fan-out | `delivery::integration_hub::execute_delivery` (email / webhooks / redirect / autoresponder) | band → action wiring without new transport |
| Public read without the answer key | `GET /api/v1/play/:id/questions` vs authenticated `GET /api/v1/campaigns/:slug/questions` | the pattern the version read must follow |
| Plan gate on the mechanic | `access::feature_gate::enforce_mechanic_feature` on play **and** submit | gate the version read + submit identically |
| Public-door hardening | `anti_fraud::guard_capture`, body deadline, paused-campaign refusal, daily cap | the versioned submit must inherit these, not reinvent them |

**Not to reuse:** `calendar_events` as the booking surface (it is an internal, authenticated,
tenant-wide calendar with no band semantics); `contacts.notes2` as a tag store (a string, not a
relation — IQS already showed the correct way).

---

## 6. The plain-English answer

> **Can a published quiz be frozen as an immutable version without changing how today's quizzes
> behave?**

**Yes — because you add the frozen thing, you don't freeze the live thing.**

Today's quiz has nothing immutable to point at: the questions are ordinary rows that can be edited
in place, they have no `updated_at`, and deleting one **cascades away every answer given against
it**. So "make the current quiz immutable" is not a switch you can flip on the existing tables —
any attempt to do it *in place* changes how editing, scoring and history behave.

What works, and what keeps today's behaviour identical: **publish writes a new read-only snapshot
row** (`quiz_versions.definition` = the exact JSON served, with `version_no` and `published_at`),
and every submission records that `version_id`. The existing reader keeps serving `questions`
exactly as it does now, so the 2 live campaigns and the current quiz player are untouched; the new
version is an additional artefact nobody is forced to read yet. Editing afterwards creates
**version 2** instead of mutating version 1, which is what makes history (and every report) stable.

Two caveats worth saying plainly:

1. It is immutable **by construction and by refusal**, not by hope: the version table must be
   INSERT-only (no UPDATE/DELETE route, and a DB-level guard), or "immutable" is just a comment.
2. Right now there is **no live quiz data to freeze** — `questions`, `answers`, `entries` and the
   IQS tables are all empty. That makes this the cheapest possible moment to add the layer: nothing
   to backfill, nothing to break, and the only behaviour to protect is the two live spin wheels.

---

## 7. Handoff to Stage 1 (decisions this audit settles)

1. **Add alongside.** New tables `quiz_definitions` / `quiz_versions` / `quiz_responses`; the old
   `questions` reader keeps serving until Stage 6.
2. **Version = INSERT-only row** holding the exact JSON served, plus `version_no` and
   `published_at`; edits create version n+1.
3. **Response binds `version_id`**; `answers` (the table) stays for the legacy path, but a v2
   response must not depend on `questions.id` surviving.
4. **Options and questions get uuids**; branches reference the uuid, never `question_key` text.
5. **Bands carry `min/max/label/tag/action`**, `action` empty until Stage 4 (booking). Preserve the
   two existing band resolvers' semantics during backfill.
6. **Public read must be answer-free and cacheable** — carry over the `correct_answer` split from
   today, and add `Cache-Control` (none exists in `src/` today), plus strip `options[].score`,
   `options[].tag` and `passing_score`/`classification_ranges` from any public payload (they leak
   today on the IQS route).
7. **Every new endpoint needs a screen** (David's rule, 2026-11-04) and the three guides
   (`www-app/guide.html`, `docs/admin-guide.md`, `docs/inline-api-reference.md`) must name the new
   flow — all three mention quiz today.
8. **Parity test before behaviour change**: backfilled v1 JSON must reproduce today's `questions`
   rows exactly; and a before/after diff of `GET /api/v1/play/<slug>` for both live campaigns.

---

### Appendix — queries used (read-only)

```sql
-- tables in play
SELECT table_name FROM information_schema.tables WHERE table_schema='public'
  AND table_name ~* 'quiz|campaign|question|response|answer|submission|lead|tag|band|slot|booking|calendar|mechanic';

-- columns relied on
SELECT table_name, column_name, data_type FROM information_schema.columns
 WHERE table_schema='public' AND table_name IN ('campaigns','questions','answers','entries','tags','contact_tags','campaign_crm_mapping','iqs_funnels','iqs_questions','iqs_submissions','calendar_events');

-- the counts in the header
SELECT (SELECT count(*) FROM contacts), (SELECT count(*) FROM accounts), (SELECT count(*) FROM entries),
       (SELECT count(*) FROM campaigns), (SELECT count(*) FROM questions), (SELECT count(*) FROM iqs_funnels);

-- the CASCADE that makes history fragile
SELECT conrelid::regclass, conname, pg_get_constraintdef(oid) FROM pg_constraint
 WHERE conrelid::regclass::text IN ('questions','answers','entries','iqs_questions','iqs_submissions','campaigns');
```
