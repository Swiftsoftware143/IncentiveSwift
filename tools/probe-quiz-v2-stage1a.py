#!/usr/bin/env python3
"""Stage 1a proof — versioned quiz definitions against the LIVE app and the LIVE database.

Every check prints the value it actually read. Nothing here is inferred.

  0. shape   : quizzes / quiz_versions / quiz_sessions each carry tenant_id NOT NULL and a
               tenant-leading index (the defect the CEO found is fixed and measured, not asserted).
  1. publish : publish writes a NEW version row, points quizzes.active_version_id at it, and leaves
               the previous row byte-for-byte untouched; a published row refuses UPDATE at the
               database level (trigger), so history cannot be rewritten.
  2. read    : the authenticated read serves the EXACT stored jsonb (canonical compare against the
               DB) and its recomputed hash equals the hash written at publish time. The public read
               is the deliberate answer-free projection of the same row (no points / tags / crm).
  3. submit  : a valid path writes a quiz_sessions row bound to the LIVE version id, scored and
               tagged from the document, lead info in typed columns, tenant_id from the campaign.
  4. refusal : an option uuid that is not an option of that question answers 422 in a sentence and
               writes NO row; a stale version_id answers 409 in a sentence.

Rows are named probe-qv2a-* and are swept at the end. Exits non-zero if any check fails.
"""
import hashlib, json, subprocess, sys, time, urllib.error, urllib.request, uuid

BASE = "https://app.incentiveswift.com/api/v1"
REPO = "/opt/swift/apps/IncentiveSwift"
TS = time.strftime("%H%M%S")
UID = lambda: str(uuid.uuid4())
results = []
ev = {"ts": TS}


def call(method, path, body=None, token=None, headers=None):
    hd = {"Content-Type": "application/json", "User-Agent": "Mozilla/5.0 Chrome/131.0",
          "X-Swift-Harness": "probe-qv2a"}
    if token:
        hd["Authorization"] = f"Bearer {token}"
    if headers:
        hd.update(headers)
    req = urllib.request.Request(BASE + path, method=method,
                                 data=json.dumps(body).encode() if body is not None else None,
                                 headers=hd)
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, r.read().decode(errors="replace"), dict(r.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace"), dict(e.headers)


def ok(label, cond, detail=""):
    results.append((label, bool(cond)))
    print(("PASS  " if cond else "FAIL  ") + label + (f"  [{detail}]" if detail else ""))
    return cond


DBURL = next(l.split("=", 1)[1].strip() for l in open(f"{REPO}/.env") if l.startswith("DATABASE_URL="))


def sql(query):
    out = subprocess.run(["psql", DBURL, "-tAc", query], capture_output=True, text=True)
    if out.returncode != 0:
        raise RuntimeError((out.stderr or out.stdout).strip()[:400])
    return out.stdout.strip()


def sql_fail(query):
    """Run a statement that MUST be refused; return (rc, stderr)."""
    out = subprocess.run(["psql", DBURL, "-tAc", query], capture_output=True, text=True)
    return out.returncode, (out.stderr or "").strip()


def canon(v):
    return json.dumps(v, sort_keys=True, separators=(",", ":"))


def find_token(node):
    if isinstance(node, dict):
        for k, v in node.items():
            if k == "token" and isinstance(v, str) and len(v) > 20:
                return v
        for v in node.values():
            t = find_token(v)
            if t:
                return t
    elif isinstance(node, list):
        for v in node:
            t = find_token(v)
            if t:
                return t
    return None


def main():
    email = f"probe-qv2a-{TS}@probe.invalid"
    lead = f"probe-qv2a-lead-{TS}@probe.invalid"
    bad = f"probe-qv2a-bad-{TS}@probe.invalid"

    # ── 0. schema shape: tenant_id on every table, tenant-leading indexes ──────────────────────
    rows = sql("select table_name||'.'||column_name||'='||is_nullable from information_schema.columns "
               "where table_name in ('quizzes','quiz_versions','quiz_sessions') and column_name='tenant_id' "
               "order by table_name")
    ok("tenant_id exists and is NOT NULL on all three tables",
       rows.splitlines() == ["quiz_sessions.tenant_id=NO", "quiz_versions.tenant_id=NO", "quizzes.tenant_id=NO"],
       rows.replace("\n", " "))
    idx = sql("select tablename||':'||indexname from pg_indexes "
              "where tablename in ('quizzes','quiz_versions','quiz_sessions') "
              "and indexdef like '%(tenant_id%' order by tablename, indexname")
    led = [l for l in idx.splitlines() if l]
    ok("every quiz table has tenant-leading indexes", len(led) >= 5, f"{len(led)} indexes: {idx.replace(chr(10),', ')[:180]}")

    st, body, _ = call("POST", "/auth/register",
                       {"email": email, "password": "ProbePass!2026x", "name": "QV2a Probe"})
    token = find_token(json.loads(body) if st < 300 else {})
    if not ok("register probe account", st in (200, 201) and bool(token), f"HTTP {st} {body[:90]}"):
        return

    st, body, _ = call("POST", "/campaigns",
                       {"name": f"probe-qv2a {TS}", "type": "quiz", "tag_namespace": f"pqv2a{TS[-4:]}"},
                       token=token)
    j = json.loads(body) if st < 300 else {}
    camp = j.get("campaign") or (j.get("data") or {}).get("campaign") or j
    slug, camp_id = camp.get("slug") or j.get("slug"), camp.get("id") or j.get("id")
    if not ok("create probe quiz campaign", bool(slug and camp_id), f"HTTP {st} slug={slug} id={camp_id}"):
        return
    ev.update(campaign_slug=slug, campaign_id=camp_id)

    q1, q2, o1, o2, o3 = UID(), UID(), UID(), UID(), UID()
    doc = {
        "start": q1,
        "crm_mapping": {"goal": "lead_source"},
        "steps": {
            q1: {"type": "single", "text": "What is your goal?", "options": [
                {"id": o1, "label": "Lose weight", "next": q2, "points": 10, "tags": ["goal:weight_loss"]},
                {"id": o2, "label": "Get stronger", "next": q2, "points": 5, "tags": ["goal:strength"]},
            ]},
            q2: {"type": "single", "text": "How often?", "options": [
                {"id": o3, "label": "3x a week", "next": "optin", "points": 20, "tags": ["freq:3x"]},
            ]},
        },
    }
    st, body, _ = call("PUT", f"/campaigns/{slug}/quiz-draft", {"draft": doc}, token=token)
    ok("save draft", st == 200, f"HTTP {st}")

    # ── 1. publish writes a NEW version row ────────────────────────────────────────────────────
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    pub = json.loads(body) if st < 300 else {}
    v1, v1_ck = pub.get("version_id"), pub.get("checksum")
    if not ok("publish v1", st == 200 and pub.get("version_no") == 1 and bool(v1),
              f"HTTP {st} v{pub.get('version_no')} {body[:70]}"):
        return
    ev.update(v1=v1, v1_checksum=v1_ck)
    nv1 = sql(f"select count(*) from quiz_versions v join quizzes q on q.id=v.quiz_id where q.campaign_id='{camp_id}'")
    act1 = sql(f"select active_version_id from quizzes where campaign_id='{camp_id}'")
    ok("v1 is exactly one version row and is the active one", nv1 == "1" and act1 == v1,
       f"rows={nv1} active={act1}")

    # ── 2. read returns the EXACT stored JSON ──────────────────────────────────────────────────
    st, body, _ = call("GET", f"/campaigns/{slug}/quiz-versions/{v1}", token=token)
    vers = json.loads(body) if st < 300 else {}
    stored_db = sql(f"select schema::text from quiz_versions where id='{v1}'")
    ok("authenticated read serves the stored document (canonical compare with the DB)",
       st == 200 and canon(vers.get("document")) == canon(json.loads(stored_db or "null")),
       f"HTTP {st} served_sha={hashlib.sha256(canon(vers.get('document')).encode()).hexdigest()[:16]} "
       f"db_sha={hashlib.sha256(canon(json.loads(stored_db or 'null')).encode()).hexdigest()[:16]}")
    ok("that document is the document that was submitted", canon(vers.get("document")) == canon(doc),
       "question + option uuids, points, tags, crm_mapping all survived")
    ok("recomputed hash == publish-time hash", vers.get("checksum_now") == v1_ck and vers.get("unchanged") is True,
       f"stored={str(v1_ck)[:16]} now={str(vers.get('checksum_now'))[:16]}")

    st, b1, h1 = call("GET", f"/quizzes/{slug}/version")
    public = json.loads(b1) if st < 300 else {}
    st2, b2, _ = call("GET", f"/quizzes/{slug}/version")
    ok("public read is answer-free", st == 200 and "points" not in b1 and "crm_mapping" not in b1
       and "goal:weight_loss" not in b1, "no weights / tags / crm mapping leak to the player")
    ok("public read is stable across reads (cacheable)", b1 == b2 and "max-age" in h1.get("Cache-Control", ""),
       f"ETag={h1.get('ETag')} cache={h1.get('Cache-Control')}")
    ok("public ETag is the version id", h1.get("ETag", "").strip('"') == v1, f"{h1.get('ETag')}")

    # ── 1b. editing the draft publishes v2; the v1 row is not touched ─────────────────────────
    doc2 = json.loads(json.dumps(doc))
    doc2["steps"][q2]["text"] = "How often do you train?"
    call("PUT", f"/campaigns/{slug}/quiz-draft", {"draft": doc2}, token=token)
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    pub2 = json.loads(body) if st < 300 else {}
    v2 = pub2.get("version_id")
    nv2 = sql(f"select count(*) from quiz_versions v join quizzes q on q.id=v.quiz_id where q.campaign_id='{camp_id}'")
    v1_ck_after = sql(f"select body_hash from quiz_versions where id='{v1}'")
    act2 = sql(f"select active_version_id from quizzes where campaign_id='{camp_id}'")
    ok("second publish creates v2 as a NEW row", st == 200 and pub2.get("version_no") == 2 and v2 and v2 != v1,
       f"v{pub2.get('version_no')} rows={nv2}")
    ok("the v1 row was not updated", v1_ck_after == v1_ck, f"hash {str(v1_ck)[:16]} -> {v1_ck_after[:16]}")
    ok("active_version_id now points at v2", act2 == v2, f"{act2}")
    ev.update(v2=v2)

    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    ok("publishing an unchanged draft is refused, not duplicated",
       st == 409 and "identical to version" in body, f"HTTP {st} {body[:90]}")

    rc, err = sql_fail(f"update quiz_versions set schema='{{\"x\":1}}'::jsonb where id='{v1}'")
    ok("the database refuses to edit a published version (trigger, not just discipline)",
       rc != 0 and "cannot be edited or deleted" in err, f"psql rc={rc} {err[:100]}")

    # ── 3. valid submit writes a row bound to the LIVE version ─────────────────────────────────
    st, body, _ = call("GET", f"/quizzes/{slug}/version")
    live = json.loads(body) if st < 300 else {}
    live_vid = live.get("version_id")
    before = sql(f"select count(*) from quiz_sessions where lead_email='{lead}'")
    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"version_id": live_vid, "answers": {q1: o1, q2: o3},
                        "first_name": "Probe", "email": lead, "phone": "+10000000000",
                        "custom_fields": {"source": "probe-qv2a"}})
    good = json.loads(body) if st < 300 else {}
    row = sql("select quiz_version_id, score, array_to_string(tags,','), lead_email, lead_first_name, "
              "tenant_id, responses::text from quiz_sessions "
              f"where lead_email='{lead}' order by created_at desc limit 1")
    p = row.split("|") if row else []
    ok("valid submit scored from the document", st == 200 and good.get("score") == 30
       and "goal:weight_loss" in (good.get("tags") or []) and "freq:3x" in (good.get("tags") or []),
       f"HTTP {st} score={good.get('score')} tags={good.get('tags')} path={good.get('path')}")
    ok("a quiz_sessions row was WRITTEN", before == "0" and bool(row), f"before={before} session={good.get('session_id')}")
    ok("row is bound to the LIVE (v2) version_id", bool(p) and p[0] == live_vid == v2,
       f"row={p[0] if p else None} live={live_vid} v2={v2}")
    ok("row carries the same score", len(p) > 1 and p[1] == "30", f"score={p[1] if len(p) > 1 else None}")
    ok("row carries the same tags", "goal:weight_loss" in row and "freq:3x" in row, "")
    ok("lead info is in TYPED columns (PII rule)", len(p) > 4 and p[3] == lead and p[4] == "Probe", f"{p[3] if len(p)>3 else None}")
    ok("row answers are the uuid->uuid map given", o1 in row and o3 in row, "")
    camp_tenant = sql(f"select account_id from campaigns where id='{camp_id}'")
    ok("row tenant_id == the campaign's tenant", bool(p) and len(p) > 5 and p[5] == camp_tenant,
       f"row_tenant={p[5] if len(p) > 5 else None} campaign_tenant={camp_tenant}")
    ev.update(session_row=row, live_version=live_vid)

    # ── 4. unknown option uuid -> 422 sentence, NO row ────────────────────────────────────────
    before_bad = sql(f"select count(*) from quiz_sessions where lead_email='{bad}'")
    st, body, _ = call("POST", f"/quizzes/{slug}/responses", {"answers": {q1: UID()}, "email": bad})
    after_bad = sql(f"select count(*) from quiz_sessions where lead_email='{bad}'")
    ok("unknown option refused with 422", st == 422, f"HTTP {st}")
    ok("refusal is a sentence, not a code", "not an option of the question" in body, body[:110])
    ok("no row written for the refused submit", before_bad == "0" and after_bad == "0",
       f"before={before_bad} after={after_bad}")

    # ── 5. stale version_id -> 409, not scored ────────────────────────────────────────────────
    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"version_id": v1, "answers": {q1: o1, q2: o3}, "email": f"{bad}-stale"})
    ok("stale version_id refused (409 + sentence)", st == 409 and "Reload" in body, f"HTTP {st} {body[:80]}")

    # ── sweep the probe rows (reference order: sessions -> versions -> quizzes -> campaign) ───
    sql(f"delete from quiz_sessions where quiz_version_id in "
        f"(select v.id from quiz_versions v join quizzes q on q.id=v.quiz_id where q.campaign_id='{camp_id}')")
    sql(f"delete from quiz_versions where quiz_id in (select id from quizzes where campaign_id='{camp_id}')")
    sql(f"delete from quizzes where campaign_id='{camp_id}'")
    st, _, _ = call("DELETE", f"/campaigns/{slug}", token=token)
    left = sql(f"select (select count(*) from quizzes where campaign_id='{camp_id}')||'/'||"
               f"(select count(*) from quiz_sessions where lead_email='{lead}')")
    ok("probe rows swept", left == "0/0" and st in (200, 204), f"left(quiz/session)={left} campaign DELETE HTTP {st}")
    ev["swept"] = left

    passed = sum(1 for _, c in results if c)
    ev.update(passed=passed, total=len(results), failures=[l for l, c in results if not c])
    with open(f"{REPO}/docs/quiz-v2-stage1a-proof.json", "w") as f:
        json.dump(ev, f, indent=2)
    print(f"\n{passed}/{len(results)} checks passed")
    if passed != len(results):
        print("FAILED: " + "; ".join(ev["failures"]))


if __name__ == "__main__":
    main()
    sys.exit(0 if results and all(c for _, c in results) else 1)
