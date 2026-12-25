# IncentiveSwift case studies — claim provenance and real-data plan

Task: kanban t_24e5ff41 (Muse question, bus seq 9413: trace removed claims source; restore cited if
legit, else a real case-study plan from our own data, no invented numbers).

## 1. Verdict on the claims removed on 2026-12-25 (commit c20f06e5)

| # | Claim (former site copy) | Cited source | What the source actually says | Verdict |
|---|---|---|---|---|
| 1 | Homepage hero stat "3.2x avg referral rate increase" | none — no link, no doc, no comment | Nothing. Not present in the pre-repo VPS snapshot (commit e0a9eb19, 2026-08-01); first appears in the bulk feature commit 2980f94f (2026-08-06). No supporting number in any repo doc or the fleet docs. | **FABRICATED — stays removed** |
| 2 | "Guthrie & Sons" case study: regional HVAC provider, "$250 / $250 symmetric payout", replaced aggregator commissions | hvacsoftwarehub.com/hvac/guides/hvac-referral-program/ | Page is a generic HVAC referral-program guide (HTTP 200, 41 KB). Zero occurrences of "Guthrie", "$250" or the claimed figures. No Guthrie workspace exists in the IncentiveSwift DB. | **FABRICATED — stays removed** (case-study-1 remains a generic playbook with no customer named, no numbers) |
| 3 | Harry's: 100,000 pre-launch signups in 7 days, 77% from referrals | waitlister.me/growth-hub/case-studies/harrys-waitlist | Source states 100,000+ email signups in one week (~85,000 valid addresses), 77% of signups from referrals, 60% viral coefficient, shoestring budget. | **LEGITIMATE third-party citation — restored, with attribution** |
| 4 | November Bicycles: 1,170% ROI, 488% list growth, 30 days | marketingsherpa.com/article/case-study/viral-marketing-month-long-sweepstakes | Published MarketingSherpa case study (18 April 2013, David Kirkpatrick): 488% increase in email subscriber list, 1,170% ROI, month-long sweepstakes. | **LEGITIMATE third-party citation — restored, with attribution** |
| 5 | "tracked via certified digital advertising metrics indices" / "Verifiable Industry Source" boilerplate on the case pages | none | No such programme exists on the cited pages or elsewhere. This sentence was invented and laundered third-party content as "certified". | **FABRICATED — stays removed** |

Also removed earlier and not restored: "with no ad spend" (the waitlister source says "shoestring
budget", it does not say zero ad spend) and "custom carbon wheelsets" (the MarketingSherpa article
calls November Bicycles a specialty bicycle retailer; it does not mention carbon wheelsets).

## 2. What was restored (2026-12-25, app repo 47162950, served via frontends commit 6683167)

- `/cases/case-study-2.html` — Harry's / Waitlister. The cited numbers are back, the page is
  labelled **Third-Party Case Study**, and the top and the source block both say plainly that this
  is an external write-up, not an IncentiveSwift customer result, with the article title, dates and
  link.
- `/cases/case-study-3.html` — November Bicycles / MarketingSherpa. Same treatment; the invented
  "certified indices" line is replaced by a plain citation (title, author, date, link).
- `/` — section heading is now "Referral Playbooks & Case Studies"; the two cards carry the
  third-party case-study labels, the real published numbers, and the "not an IncentiveSwift
  customer result" note. `pricing.html` and the playbook page nav read "Case Studies".
- `/cases/case-study-1.html` stays a playbook: no customer name, no payout numbers (Guthrie & Sons
  was not a customer and the cited source never named them).

Live verification: 12/12 URLs (apex + www, index, pricing, all three case pages) serve the
published bytes at the edge; served text carries the citation strings and contains none of
"3.2x", "Guthrie", "certified digital", "Verifiable Industry", "no ad spend" or "carbon wheelset".

## 3. Real case study from IncentiveSwift's own data — measured baseline (2026-12-25)

Nothing can be published from our own data today. Measured read-only from the live `incentiveswift`
database:

- workspaces: 8 (Demo, Giraudy Capital, Xride Drivers, ZaarHub, SwiftImpact Solutions, BV Premiere
  Products, VA Seat, David J Giraudy); users: 1
- campaigns: 3 (ZaarHub Rewards, Demo — Spin to Win, Demo — Fitness Goal Quiz)
- campaign_referrals: 109 rows (108 not converted, 1 converted flag), overwhelmingly demo/participant
  data; range 2026-10-02 .. 2026-12-25
- reward_claims: 0 · reward_deliveries: 0 · point_redemptions: 0
- loyalty_members: 0 · loyalty_enrollments: 0 · loyalty_checkins: 0 · entries: 0 · leads: 0
- campaign_action_completions: 0 · campaign_daily_stats: 0

There is no customer with a measured outcome. Publishing anything with numbers today would be
invented. No customer case study is to be written until the bar below is met.

## 4. The bar a real case study must pass (own data only)

1. **Real customer workspace** — not Demo, not a SwiftSoftware-owned workspace (ZaarHub,
   SwiftImpact, Giraudy entities, David's), not a probe/test workspace.
2. **Live at least 30 days** with genuine participants, not seed rows.
3. **Numbers come from a dated, read-only SQL snapshot** of the app's own tables (at least
   campaigns, campaign_referrals, reward_claims, point_redemptions, contacts). The snapshot and the
   query are archived with the case study. No number is typed from memory or estimated.
4. **Metric definitions fixed before reading**: participants, referrals started, referral conversion
   rate, rewards issued / claimed, repeat activity. Only report what the tables actually measure.
5. **Written customer consent** to be named, kept with the case study. Without it the case study is
   anonymised ("a specialty retailer in Florida") — never a made-up company name.
6. **No borrowed labels**: no "certified", no "industry average", no implied endorsement. Third-party
   published studies (like the two restored above) stay labelled third-party and never become
   "our" results.

## 5. What has to be instrumented first so the data exists

- `campaign_daily_stats` has 0 rows and `campaign_action_completions` has 0 rows: the app records
  very little outcome data today. Before any case study, the IncentiveSwift lane needs:
  1. daily/aggregate campaign stats writers (participants, referrals, conversions per campaign per
     day) populated by the live request path, not a backfill script;
  2. reward claim/redemption rows on the real claim flow (currently 0 reward_claims and 0
     point_redemptions);
  3. a read-only case-study snapshot query (`case_study_snapshot`) that returns the workspace's
     measured numbers for a date range, so the case study is written from one query's output.

## 6. When a case study can be written

A snapshot query returns a real customer workspace with a campaign live ≥ 30 days and non-zero
measured outcomes, and consent is on file. Then: run the snapshot at publish time, write the page
from those numbers only, cite the snapshot date, and label it "IncentiveSwift customer case study".
Until then the only case studies on the site are the two cited third-party ones.
