#!/usr/bin/env python3
"""Stage 1a proof — versioned quiz definitions against the LIVE app and the LIVE database.

Proofs the card asks for, each printed with the value actually read (never inferred):
  1. publish writes a NEW version row: editing the draft and publishing again creates v2 and leaves
     the v1 row byte-for-byte untouched (checksum read before and after).
  2. read returns the EXACT stored JSON: the authenticated version read serves the stored document,
     its recomputed checksum equals the checksum written at publish time, and that document is the
     document that was submitted. The PUBLIC read is the deliberate answer-free projection of the
     same row (no points / tags / crm_field leak), stable across two reads, ETag = version id.
  3. a valid submit writes a quiz_responses row bound to the CURRENT version_id, scored from the
     document.
  4. an unknown option uuid is refused with 422 in a sentence and writes NO row.
  5. a submit carrying a stale version_id is refused in words (409) instead of being scored.

Rows are named probe-qv2a-* so the fleet sweep can find them. Exits non-zero on any FAIL.
"""
import hashlib, json, subprocess, sys, time, urllib.error, urllib.request, uuid

BASE = "https://app.incentiveswift.com/api/v1"
REPO = "/opt/swift/apps/IncentiveSwift"
TS = time.strftime("%H%M%S")
UID = lambda: str(uuid.uuid4())
results = []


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
    results.append(bool(cond))
    print(("PASS  " if cond else "FAIL  ") + label + (f"  [{detail}]" if detail else ""))
    return cond


def sql(query):
    url = next(l.split("=", 1)[1].strip() for l in open(f"{REPO}/.env") if l.startswith("DATABASE_URL="))
    out = subprocess.run(["psql", url, "-tAc", query], capture_output=True, text=True)
    if out.returncode != 0:
        raise RuntimeError(out.stderr.strip()[:400])
    return out.stdout.strip()


def canon(v):
    return json.dumps(v, sort_keys=True, separators=(",", ":"))


def main():
    email = f"probe-qv2a-{TS}@probe.invalid"
    lead = f"probe-qv2a-lead-{TS}@probe.invalid"
    bad = f"probe-qv2a-bad-{TS}@probe.invalid"

    st, body, _ = call("POST", "/auth/register",
                       {"email": email, "password": "ProbePass!2026x", "name": "QV2a Probe"})
    token = (json.loads(body).get("data") or {}).get("token") or json.loads(body).get("token")
    if not ok("register probe account", st == 200 and bool(token), f"HTTP {st} {body[:90]}"):
        return

    st, body, _ = call("POST", "/campaigns",
                       {"name": f"probe-qv2a {TS}", "type": "quiz", "tag_namespace": f"pqv2a{TS[-4:]}"},
                       token=token)
    camp = json.loads(body).get("campaign") or (json.loads(body).get("data") or {}).get("campaign") or {}
    slug, camp_id = camp.get("slug"), camp.get("id")
    if not ok("create probe quiz campaign", st == 200 and bool(slug), f"HTTP {st} slug={slug}"):
        return

    q1, q2, o1, o2, o3 = UID(), UID(), UID(), UID(), UID()
    doc = {
        "start": q1,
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

    # --- PROOF 1: publish writes a NEW version row -------------------------
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    pub = json.loads(body) if st < 300 else {}
    v1, v1_ck = pub.get("version_id"), pub.get("checksum")
    if not ok("publish v1", st == 200 and pub.get("version_no") == 1 and bool(v1),
              f"HTTP {st} v{pub.get('version_no')} {body[:70]}"):
        return

    # --- PROOF 2: read returns the EXACT stored JSON -----------------------
    st, body, hdrs = call("GET", f"/campaigns/{slug}/quiz-versions/{v1}", token=token)
    vers = json.loads(body) if st < 300 else {}
    stored_db = sql(f"select document::text from quiz_definition_versions where id='{v1}'")
    ok("authenticated version read serves the stored document",
       st == 200 and canon(vers.get("document")) == canon(json.loads(stored_db)),
       f"HTTP {st} served_sha={hashlib.sha256(canon(vers.get('document')).encode()).hexdigest()[:16]} "
       f"db_sha={hashlib.sha256(canon(json.loads(stored_db)).encode()).hexdigest()[:16]}")
    ok("that document is the document that was submitted",
       canon(vers.get("document")) == canon(doc), "step ids, points and tags all survived")
    ok("recomputed checksum == publish-time checksum",
       vers.get("checksum_now") == v1_ck and vers.get("unchanged") is True,
       f"stored={str(v1_ck)[:16]} now={str(vers.get('checksum_now'))[:16]}")

    st, pub_body, phdrs = call("GET", f"/quizzes/{slug}/version")
    public = json.loads(pub_body) if st < 300 else {}
    st2, pub_body2, _ = call("GET", f"/quizzes/{slug}/version")
    ok("public read is answer-free", "points" not in pub_body and "crm_field" not in pub_body
       and "goal:weight_loss" not in pub_body, "no weights / tags leak to the player")
    ok("public read is stable across reads", pub_body == pub_body2, f"ETag={phdrs.get('ETag')}")
    ok("public ETag is the version id", phdrs.get("ETag", "").strip('"') == v1, f"{phdrs.get('ETag')}")

    # --- PROOF 1b: editing the draft publishes v2, v1 row untouched --------
    doc2 = json.loads(json.dumps(doc))
    doc2["steps"][q2]["text"] = "How often do you train?"
    call("PUT", f"/campaigns/{slug}/quiz-draft", {"draft": doc2}, token=token)
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    pub2 = json.loads(body) if st < 300 else {}
    v2 = pub2.get("version_id")
    nver = sql(f"select count(*) from quiz_definition_versions where campaign_id='{camp_id}'")
    v1_ck_after = sql(f"select checksum from quiz_definition_versions where id='{v1}'")
    ok("second publish creates v2 as a NEW row", st == 200 and pub2.get("version_no") == 2
       and v2 and v2 != v1, f"v{pub2.get('version_no')} rows_in_table={nver}")
    ok("the v1 row was not updated", v1_ck_after == v1_ck, f"ck {str(v1_ck)[:16]} -> {v1_ck_after[:16]}")
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    ok("publishing an unchanged draft is refused, not duplicated",
       st == 409 and "identical to version" in body, f"HTTP {st}")

    # --- PROOF 3: valid submit writes a row bound to the current version ---
    st, body, _ = call("GET", f"/quizzes/{slug}/version")
    live_vid = json.loads(body).get("version_id") if st < 300 else None
    before = sql(f"select count(*) from quiz_responses where email='{lead}'")
    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"version_id": live_vid, "answers": {q1: o1, q2: o3},
                        "first_name": "Probe", "email": lead})
    good = json.loads(body) if st < 300 else {}
    row = sql(f"select version_id, score, array_to_string(tags,'|'), answers::text "
              f"from quiz_responses where email='{lead}'")
    parts = row.split("|") if row else []
    ok("valid submit scored from the document", st == 200 and good.get("score") == 30
       and "goal:weight_loss" in (good.get("tags") or []),
       f"HTTP {st} score={good.get('score')} tags={good.get('tags')}")
    ok("a quiz_responses row was WRITTEN", before == "0" and bool(row), f"before={before}")
    ok("row is bound to the CURRENT version_id", bool(row) and parts[0] == live_vid == v2,
       f"row.version_id={parts[0] if parts else None} live={live_vid} v2={v2}")
    ok("row persisted the same score", len(parts) > 1 and parts[1] == "30",
       f"score={parts[1] if len(parts) > 1 else None}")
    ok("row persisted the same tags", "goal:weight_loss" in row and "freq:3x" in row, "")
    ok("row persisted the answers given", o1 in row and o3 in row, "")

    # --- PROOF 4: unknown option uuid -> 422 sentence, NO row --------------
    before_bad = sql(f"select count(*) from quiz_responses where email='{bad}'")
    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"answers": {q1: UID()}, "email": bad})
    after_bad = sql(f"select count(*) from quiz_responses where email='{bad}'")
    ok("unknown option refused with 422", st == 422, f"HTTP {st}")
    ok("refusal is a sentence, not a code", "not an option of the question" in body, body[:110])
    ok("no row written for the refused submit", before_bad == "0" and after_bad == "0",
       f"before={before_bad} after={after_bad}")

    # --- PROOF 5: a stale version_id is refused, not scored ----------------
    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"version_id": v1, "answers": {q1: o1, q2: o3}, "email": f"{bad}-stale"})
    ok("stale version_id refused (409 + sentence)", st == 409 and "Reload" in body, f"HTTP {st}")

    ev = {"ts": TS, "campaign_slug": slug, "campaign_id": camp_id, "v1": v1, "v2": v2,
          "live_version": live_vid, "v1_checksum": v1_ck, "response_row": row,
          "passed": sum(results), "total": len(results)}
    open(f"{REPO}/docs/quiz-v2-stage1a-proof.json", "w").write(json.dumps(ev, indent=2))
    print(f"\n{sum(results)}/{len(results)} checks passed")


if __name__ == "__main__":
    main()
    sys.exit(0 if all(results) else 1)
