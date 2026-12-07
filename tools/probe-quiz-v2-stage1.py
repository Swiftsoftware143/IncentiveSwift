#!/usr/bin/env python3
"""Stage 1 proof: versioned quiz definitions, end to end, against the running app.

Refuses to claim anything it did not see: every check prints PASS/FAIL with the value it read.
Probe rows are named probe-qv2-* so the sweep can find them.
"""
import json, time, urllib.request, urllib.error, subprocess, uuid

B = "https://app.incentiveswift.com/api/v1"
TS = time.strftime("%H%M%S")
UID = lambda: str(uuid.uuid4())


def call(method, path, body=None, token=None, base=B, headers=None):
    hd = {"Content-Type": "application/json", "User-Agent": "Mozilla/5.0 Chrome/131.0",
          "X-Swift-Harness": "probe-qv2"}
    if token:
        hd["Authorization"] = f"Bearer {token}"
    if headers:
        hd.update(headers)
    req = urllib.request.Request(base + path, method=method,
                                 data=json.dumps(body).encode() if body is not None else None,
                                 headers=hd)
    try:
        with urllib.request.urlopen(req, timeout=25) as r:
            return r.status, r.read().decode(errors="replace"), dict(r.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace"), dict(e.headers)


def ok(label, cond, detail=""):
    print(("PASS  " if cond else "FAIL  ") + label + (f"  [{detail}]" if detail else ""))
    return cond


def main():
    results = []
    email = f"probe-qv2-{TS}@probe.invalid"
    st, body, _ = call("POST", "/auth/register",
                       {"email": email, "password": "ProbePass!2026x", "name": "QV2 Probe"})
    token = (json.loads(body).get("data") or {}).get("token") or json.loads(body).get("token")
    results.append(ok("register probe account", st == 200 and bool(token), f"HTTP {st}"))

    st, body, _ = call("POST", "/campaigns",
                       {"name": f"probe-qv2 {TS}", "type": "quiz", "tag_namespace": f"pqv2{TS[-4:]}"},
                       token=token)
    camp = (json.loads(body).get("campaign") or (json.loads(body).get("data") or {}).get("campaign") or {})
    slug = camp.get("slug")
    results.append(ok("create probe quiz campaign", st == 200 and bool(slug), f"HTTP {st} slug={slug}"))
    if not slug:
        return results

    q1, q2, o1, o2, o3 = UID(), UID(), UID(), UID(), UID()
    doc = {
        "start": q1,
        "steps": {
            q1: {"type": "single", "text": "What is your goal?",
                 "options": [
                     {"id": o1, "label": "Lose weight", "next": q2, "points": 10, "tags": ["goal:weight_loss"]},
                     {"id": o2, "label": "Get stronger", "next": q2, "points": 5, "tags": ["goal:strength"]},
                 ]},
            q2: {"type": "single", "text": "How often?",
                 "options": [
                     {"id": o3, "label": "3x a week", "next": "optin", "points": 20, "tags": ["freq:3x"]},
                 ]},
        },
    }

    st, body, _ = call("PUT", f"/campaigns/{slug}/quiz-draft", {"draft": doc}, token=token)
    results.append(ok("save draft", st == 200, f"HTTP {st} {body[:80]}"))

    # A draft that breaks the DAG must be refused in words.
    st, body, _ = call("PUT", f"/campaigns/{slug}/quiz-draft",
                       {"draft": {"start": q1, "steps": {q1: {"type": "single", "text": "x",
                                                              "options": [{"id": UID(), "label": "y", "next": "nowhere"}]}}}},
                       token=token)
    results.append(ok("bad branch refused", st == 400 and "not a step" in body, f"HTTP {st}"))

    st, body, _ = call("PUT", f"/campaigns/{slug}/quiz-draft", {"draft": doc}, token=token)
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    pub = json.loads(body) if st < 300 else {}
    vid, vno = pub.get("version_id"), pub.get("version_no")
    results.append(ok("publish v1", st == 200 and bool(vid), f"HTTP {st} v{vno}"))

    st, body, hdrs = call("GET", f"/quizzes/{slug}/version")
    served = json.loads(body) if st < 300 else {}
    results.append(ok("public read of published version", st == 200 and served.get("version_id") == vid,
                      f"HTTP {st} etag={hdrs.get('ETag')}"))
    # The public projection DELIBERATELY strips the scoring key (points/tags/crm mappings) so a player
    # cannot read the answer weights out of the page. The invariant is therefore "same questions,
    # no hidden weights" — not byte identity with the authoring draft.
    pub_opts = [o for st in (served.get("quiz") or {}).get("steps", {}).values() for o in st.get("options", [])]
    leaked = [k for o in pub_opts for k in ("points", "tags", "crm_field", "crm_mapping") if k in o]
    same_questions = (served.get("quiz") or {}).get("start") == doc["start"] and len(pub_opts) == 3
    results.append(ok("public projection serves the questions but withholds the scoring key",
                      same_questions and not leaked, f"leaked={leaked}"))

    # Publishing an IDENTICAL draft must be refused: a version that changes nothing is noise in the
    # history a dispute would be judged against.
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    results.append(ok("identical re-publish refused in words", st == 409 and "nothing to publish" in body.lower(),
                      f"HTTP {st}"))

    # A REAL edit publishes v2.
    doc2 = json.loads(json.dumps(doc))
    doc2["steps"][q1]["text"] = "What is your main goal right now?"
    call("PUT", f"/campaigns/{slug}/quiz-draft", {"draft": doc2}, token=token)
    st, body, _ = call("POST", f"/campaigns/{slug}/quiz-publish", {}, token=token)
    pub2 = json.loads(body) if st < 300 else {}
    results.append(ok("edited draft publishes v2", st == 200 and pub2.get("version_no") == 2,
                      f"v{pub2.get('version_no')}"))

    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"version_id": vid, "answers": {q1: o1, q2: o3},
                        "first_name": "Probe", "email": f"probe-qv2-lead-{TS}@example.com"})
    resp = json.loads(body) if st < 300 else {}
    results.append(ok("stale version refused in words", st == 409 and "Reload" in body, f"HTTP {st}"))

    st, body, _ = call("GET", f"/quizzes/{slug}/version")
    live_vid = json.loads(body).get("version_id") if st < 300 else None

    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"version_id": live_vid, "answers": {q1: o1, q2: o3},
                        "first_name": "Probe", "email": f"probe-qv2-lead-{TS}@example.com"})
    good = json.loads(body) if st < 300 else {}
    results.append(ok("valid submit scored from the document",
                      st == 200 and good.get("score") == 30 and "goal:weight_loss" in (good.get("tags") or []),
                      f"HTTP {st} score={good.get('score')} tags={good.get('tags')}"))

    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"answers": {q2: o3}, "email": f"probe-qv2-lead2-{TS}@example.com"})
    results.append(ok("answer off the path / not at start is handled", st in (200, 400),
                      f"HTTP {st} {body[:60]}"))

    st, body, _ = call("POST", f"/quizzes/{slug}/responses",
                       {"answers": {q1: UID()}, "email": f"probe-qv2-lead3-{TS}@example.com"})
    results.append(ok("option that is not on the step refused", st == 400 and "not an option" in body,
                      f"HTTP {st}"))

    open("/tmp/qv2.json", "w").write(json.dumps(
        {"slug": slug, "email": email, "token": token, "ts": TS, "version_id": live_vid}))
    return results


if __name__ == "__main__":
    r = main()
    print(f"\n{sum(1 for x in r if x)}/{len(r)} checks passed")
