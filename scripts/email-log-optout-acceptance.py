#!/usr/bin/env python3
"""Acceptance proof: the operator email history LISTS a do-not-mail refusal and calls it one.

Earlier behaviour (measured on this app before the change): the history query was
`status <> 'withheld'`, so every refusal the compliance gate writes for a REAL recipient was
filtered out, counted into `withheld_7d`, and explained away by the panel sentence "none of them
were attempts".  Fleet parity: FunnelSwift www-admin (2026-11-22), MissedCall 0038290.

What this proves, live, against the deployed binary:

 1. an admin session token (same claims the app issues) is minted from the app's own JWT_SECRET;
 2. a synthetic address is put on the app's do-not-mail list under PLATFORM_TENANT (the ONLY
    scope `email_provider::deliver` consults);
 3. the admin test-send is aimed AT that address, so the gate refuses it before any provider
    request — no mail leaves the box;
 4. `GET /api/v1/admin/email-log` now carries `opt_out_7d`, lists the row, marks it `opt_out: true`
    and its detail names the do-not-mail list, while `withheld_7d` (probes) does not move;
 5. the synthetic row is removed from BOTH tables and zero residue is proved.

Exit 0 only when every assertion holds.  Secrets are read from the container and never printed.
Usage: python3 scripts/email-log-optout-acceptance.py
"""
import base64
import hashlib
import hmac
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

APP = "incentiveswift"
PORT = int(os.environ.get("IS_PORT", "8083"))
BASE = "http://127.0.0.1:%d" % PORT
# `compliance::PLATFORM_TENANT` is Uuid::from_u128(1) — the app-wide do-not-mail scope.
PLATFORM_TENANT = "00000000-0000-0000-0000-000000000001"
MARK = "probe-elog-optout-%d" % int(time.time())
ADDR = "%s@incentiveswift.com" % MARK

fails = []


def check(label, ok, detail=""):
    print(("  PASS  " if ok else "  FAIL  ") + label + (" — " + detail if detail else ""))
    if not ok:
        fails.append(label)


def env_of(name):
    return subprocess.run(["docker", "exec", APP, "printenv", name],
                          capture_output=True, text=True, check=True).stdout.strip()


def psql(sql):
    url = env_of("DATABASE_URL")
    p = urllib.parse.urlsplit(url)
    env = dict(os.environ, PGPASSWORD=urllib.parse.unquote(p.password or ""))
    r = subprocess.run(
        ["psql", "-h", "127.0.0.1", "-p", str(p.port or 5432), "-U", p.username or "swift",
         "-d", (p.path or "/incentiveswift").lstrip("/"), "-v", "ON_ERROR_STOP=1", "-Atc", sql],
        capture_output=True, text=True, env=env)
    if r.returncode != 0:
        raise SystemExit("psql failed: " + r.stderr.strip()[:400])
    return r.stdout.strip()


def b64(raw):
    return base64.urlsafe_b64encode(raw).rstrip(b"=")


def mint_admin_token():
    """A session token for the owner's admin account, signed with the app's own secret.

    This app's platform authority lives on `accounts` (the admin guard resolves `sub` there and
    refuses a claim the live row no longer grants), and `create_jwt` mints
    {sub,email,role,iat,exp,sv} — `sv` being the row's `session_epoch`, so a minted token is
    indistinguishable from one the app issued in the same second.
    """
    row = psql("select id||'|'||email||'|'||role||'|'||coalesce(session_epoch::text,'') "
               "from accounts where role='admin' order by created_at limit 1").split("|")
    if len(row) != 4:
        raise SystemExit("no admin account found — cannot mint a session")
    secret = env_of("JWT_SECRET")
    now = int(time.time())
    claims = {"sub": row[0], "email": row[1], "role": row[2], "iat": now, "exp": now + 900}
    if row[3]:
        claims["sv"] = int(row[3])
    h = b64(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
    pl = b64(json.dumps(claims).encode())
    sig = b64(hmac.new(secret.encode(), h + b"." + pl, hashlib.sha256).digest())
    return (h + b"." + pl + b"." + sig).decode()


def call(token, method, path, body=None):
    req = urllib.request.Request(
        BASE + path,
        data=json.dumps(body).encode() if body is not None else None,
        method=method)
    req.add_header("Content-Type", "application/json")
    req.add_header("Authorization", "Bearer " + token)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return resp.status, resp.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def history(token):
    st, body = call(token, "GET", "/api/v1/admin/email-log")
    if st != 200:
        raise SystemExit("GET /api/v1/admin/email-log answered %s: %s" % (st, body[:300]))
    return json.loads(body)


token = mint_admin_token()
print("target       : %s (port %d)" % (ADDR, PORT))

before = history(token)
check("payload carries opt_out_7d", "opt_out_7d" in before, "keys=%s" % sorted(before))
check("payload keeps withheld_7d", "withheld_7d" in before)
base_opt = int(before.get("opt_out_7d") or 0)
base_withheld = int(before.get("withheld_7d") or 0)
print("baseline     : opt_out_7d=%d withheld_7d=%d sends=%d"
      % (base_opt, base_withheld, len(before.get("sends") or [])))

inserted = False
try:
    psql("insert into email_suppressions (tenant_id, address, mail_class, reason, source) "
         "values ('%s', '%s', 'all', 'unsubscribe', 'acceptance-probe')"
         % (PLATFORM_TENANT, ADDR))
    inserted = True
    on_list = psql("select count(*) from email_suppressions where tenant_id='%s' and address='%s'"
                   % (PLATFORM_TENANT, ADDR))
    check("synthetic address is on the do-not-mail list", on_list == "1", "rows=" + on_list)

    st, body = call(token, "POST", "/api/v1/admin/email-settings/test?to="
                    + urllib.parse.quote(ADDR))
    print("test-send    : %s %s" % (st, body[:200]))
    resp = {}
    try:
        resp = json.loads(body)
    except Exception:
        pass
    check("the send is reported WITHHELD, not sent", resp.get("withheld") is True,
          "detail=%r" % (resp.get("detail") or body[:120]))
    check("the refusal names the do-not-mail list",
          "do-not-mail list" in json.dumps(resp), "detail=%r" % resp.get("detail"))

    after = history(token)
    sends = after.get("sends") or []
    hit = [s for s in sends if s.get("to") == ADDR]
    check("the refusal is LISTED in the operator history", len(hit) == 1,
          "matched=%d of %d rows" % (len(hit), len(sends)))
    if hit:
        row = hit[0]
        print("history row  : " + json.dumps(row)[:260])
        check("row status is withheld", row.get("status") == "withheld")
        check("row carries opt_out: true", row.get("opt_out") is True)
        check("row detail names the do-not-mail list",
              "do-not-mail list" in (row.get("detail") or ""))
    check("opt_out_7d counts the refusal",
          int(after.get("opt_out_7d") or 0) == base_opt + 1,
          "%s -> %s" % (base_opt, after.get("opt_out_7d")))
    check("withheld_7d (probes) did not move",
          int(after.get("withheld_7d") or 0) == base_withheld,
          "%s -> %s" % (base_withheld, after.get("withheld_7d")))
finally:
    if inserted:
        psql("delete from email_send_log where to_email = '%s'" % ADDR)
        psql("delete from email_suppressions where address = '%s'" % ADDR)
    residue = psql("select (select count(*) from email_send_log where to_email='%s')"
                   "||'|'||(select count(*) from email_suppressions where address='%s')"
                   % (ADDR, ADDR))
    check("zero residue (log|suppressions)", residue == "0|0", residue)

print("\n%s (%d failed)" % ("ACCEPTANCE PASSED" if not fails else "ACCEPTANCE FAILED", len(fails)))
sys.exit(0 if not fails else 1)
