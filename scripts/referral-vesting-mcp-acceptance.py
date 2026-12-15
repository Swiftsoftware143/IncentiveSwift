#!/usr/bin/env python3
"""Live proof — IncentiveSwift: the MCP door reports pending vs vested referral-credit counts.

Kanban t_282edb78 (David, 2026-12-07). Complements scripts/referral-vesting-acceptance.py, which
proves the four card proofs (signup 0 / payment 1 / replay 1 / refund nets 0) and the console
sentence. THIS script proves the MCP door the card's automation asks for:

  1. tools/list serves `incentiveswift_referral_credit_counts`.
  2. Before a purchase the tool reads pending=1, vested=0 — the SAME numbers REST returns.
  3. After a signed purchase the tool reads pending=0, vested=1 — again the SAME as REST.
  4. The tool is read-only and owner-scoped: a foreign campaign answers not_found (404-not-403).

Everything is measured against the RUNNING app (http://127.0.0.1:8083) and its own database.
Probe rows are created under fresh ids and removed at the end.
"""
from __future__ import annotations

import base64
import hashlib
import hmac
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid

BASE = "http://127.0.0.1:8083"
HARNESS = "referral-vesting-mcp-acceptance"
PASS: list[str] = []
FAIL: list[str] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    (PASS if ok else FAIL).append(name)
    print(("PASS  " if ok else "FAIL  ") + name + (f"  [{detail}]" if detail else ""))


def db_one(sql: str) -> str:
    out = subprocess.run(
        ["/opt/swift/bin/swift-psql.sh", "incentiveswift", "-Atc", sql],
        capture_output=True, text=True, timeout=120,
    )
    if out.returncode != 0:
        raise SystemExit(f"SQL failed: {out.stderr.strip()[:400]}\n--- {sql[:200]}")
    return out.stdout.strip()


def jwt_secret() -> str:
    return subprocess.run(
        ["docker", "exec", "incentiveswift", "printenv", "JWT_SECRET"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()


def b64(b: bytes) -> str:
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def jwt(secret: str, sub: str, ttl: int = 1800) -> str:
    now = int(time.time())
    head = b64(json.dumps({"alg": "HS256", "typ": "JWT"}, separators=(",", ":")).encode())
    body = b64(json.dumps({"sub": sub, "role": "company_admin", "iat": now, "exp": now + ttl},
                          separators=(",", ":")).encode())
    sig = b64(hmac.new(secret.encode(), f"{head}.{body}".encode(), hashlib.sha256).digest())
    return f"{head}.{body}.{sig}"


def http(method: str, path: str, body=None, token=None, api_key=None, raw: bytes | None = None,
         headers: dict | None = None):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    req = urllib.request.Request(BASE + path, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    req.add_header("User-Agent", "incentiveswift-referral-vesting-mcp/1")
    if token:
        req.add_header("Authorization", "Bearer " + token)
    if api_key:
        req.add_header("Authorization", "Bearer " + api_key)
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=45) as r:
            p = r.read()
            try:
                return r.status, json.loads(p.decode()) if p else {}
            except ValueError:
                return r.status, {"raw": p.decode(errors="replace")}
    except urllib.error.HTTPError as e:
        p = e.read()
        try:
            return e.code, json.loads(p.decode()) if p else {}
        except ValueError:
            return e.code, {"raw": p.decode(errors="replace")}


def mcp_call(api_key: str, tool: str, args: dict):
    st, body = http("POST", "/mcp",
                    {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": {"name": tool, "arguments": args}}, api_key=api_key)
    if st != 200:
        return st, None, body
    res = body.get("result") or {}
    return st, res.get("structuredContent"), res


def stripe_header(secret: str, body: bytes) -> str:
    stamp = int(time.time())
    sig = hmac.new(secret.encode(), f"{stamp}.".encode() + body, hashlib.sha256).hexdigest()
    return f"t={stamp},v1={sig}"


def main() -> int:
    secret = jwt_secret()
    stamp = str(int(time.time()))[-7:]
    account_id = str(uuid.uuid4())
    account2_id = str(uuid.uuid4())
    campaign_id = str(uuid.uuid4())
    campaign2_id = str(uuid.uuid4())
    referrer_id = str(uuid.uuid4())
    friend_id = str(uuid.uuid4())
    code = f"MCP{stamp}"
    slug = f"mcp-vesting-probe-{stamp}"
    friend_email = f"probe-mcpfriend-{stamp}@example.invalid"
    pi_id = f"pi_mcp_probe_{stamp}"
    evt = f"evt_mcp_probe_{stamp}"
    webhook_secret = f"whsec_mcp_probe_{stamp}"

    def counts(status: str | None = None) -> int:
        where = f" AND status='{status}'" if status else ""
        return int(db_one(f"SELECT count(*) FROM referral_credits WHERE account_id='{account_id}'{where}") or 0)

    try:
        # ── the probe workspace + a pending referral ────────────────────────────────────────────
        db_one("INSERT INTO accounts (id, name, email, password_hash, role, plan_tier_id, tenant_id, "
               f"slug, purchase_pin, probe_harness) VALUES ('{account_id}', 'MCP Vesting Probe {stamp}', "
               f"'probe-mcpvest-{stamp}@example.invalid', 'x', 'company_admin', NULL, '{account_id}', "
               f"'{account_id}', '0000', '{HARNESS}')")
        db_one("INSERT INTO campaigns (id, name, slug, type, status, config, tag_namespace, account_id, path) "
               f"VALUES ('{campaign_id}', 'MCP Vesting Probe {stamp}', '{slug}', 'quiz', 'active', "
               "'{\"referrer_points\": 25, \"block_same_ip\": false}'::jsonb, "
               f"'{slug}', '{account_id}', '{slug}')")
        db_one("INSERT INTO contacts (id, first_name, email) VALUES "
               f"('{referrer_id}', 'Referrer', 'probe-mcpreferrer-{stamp}@example.invalid'), "
               f"('{friend_id}', 'Friend', '{friend_email}')")
        db_one("INSERT INTO campaign_referrals (campaign_id, referrer_contact_id, referral_code, source) "
               f"VALUES ('{campaign_id}', '{referrer_id}', '{code}', 'probe')")
        token = jwt(secret, account_id)

        # ── mint a real account key for the MCP door (create + reveal) ─────────────────────────
        st, body = http("POST", "/api/v1/api-keys", {"name": "mcp-proof"}, token=token)
        created = (body or {}).get("api_key")
        key_id = created.get("id") if isinstance(created, dict) else (body or {}).get("id")
        check("an api key is created for the probe account", st in (200, 201) and bool(key_id),
              f"status={st} body={json.dumps(body)[:120]}")
        st, body = http("POST", f"/api/v1/api-keys/{key_id}/reveal", None, token=token)
        api_key = (body or {}).get("api_key")
        check("the key is revealed (secret starts with is_key_)",
              st == 200 and isinstance(api_key, str) and api_key.startswith("is_key_"),
              f"status={st} prefix={str(api_key)[:12] if api_key else None}")

        # ── a referred signup parks a PENDING credit (worth 0) ─────────────────────────────────
        st, body = http("POST", "/api/v1/entries", {
            "campaign_slug": slug,
            "contact": {"first_name": "Friend", "email": friend_email},
            "ref": code,
        })
        check("a referred signup is accepted", st == 200, f"status={st} body={json.dumps(body)[:120]}")
        check("the signup parked exactly 1 pending credit", counts("pending") == 1,
              f"pending={counts('pending')}")

        # ── tools/list serves the new tool ──────────────────────────────────────────────────────
        st, body = http("POST", "/mcp",
                        {"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}},
                        api_key=api_key)
        names = [t.get("name") for t in (body or {}).get("result", {}).get("tools", [])]
        check("tools/list serves incentiveswift_referral_credit_counts",
              st == 200 and "incentiveswift_referral_credit_counts" in names,
              f"status={st} tools={len(names)}")

        # ── MCP pending vs vested MUST equal REST ───────────────────────────────────────────────
        st, rest = http("GET", f"/api/v1/campaigns/{slug}/referral-credits", None, token)
        rc = (rest or {}).get("counts") or {}
        st2, mcp, _res = mcp_call(api_key, "incentiveswift_referral_credit_counts", {"campaign_id": campaign_id})
        check("REST reads pending=1 vested=0 before any purchase",
              rc.get("pending") == 1 and rc.get("vested") == 0, f"REST counts={rc}")
        check("MCP reads the SAME pending=1 vested=0 (same server function)",
              st2 == 200 and mcp.get("pending") == 1 and mcp.get("vested") == 0 and mcp.get("total") == 1,
              f"status={st2} MCP={mcp}")

        # ── a signed purchase vests it; MCP must move in lockstep with REST ─────────────────────
        st, body = http("POST", "/api/v1/provider-keys", {
            "provider": "stripe",
            "api_key": "sk_test_" + "0" * 85,
            "secrets": {"publishable_key": "pk_test_mcp_probe_9999",
                        "webhook_signing_secret": webhook_secret},
            "is_active": True,
        }, token)
        check("the Stripe slot saves", st == 200, f"status={st}")
        st, body = http("PUT", "/api/v1/payment-processors", {"provider": "stripe"}, token)
        check("Stripe is the active processor", st == 200, f"status={st}")
        purchase = json.dumps({
            "id": evt, "type": "payment_intent.succeeded",
            "data": {"object": {"id": pi_id, "receipt_email": friend_email,
                                "amount_received": 4900, "currency": "usd"}},
        }).encode()
        st, body = http("POST", "/api/v1/payment-webhooks/stripe", raw=purchase,
                        headers={"Stripe-Signature": stripe_header(webhook_secret, purchase)})
        check("the signed payment is accepted", st == 200 and (body or {}).get("recorded") is True,
              f"status={st} body={json.dumps(body)[:120]}")
        check("exactly 1 credit vested", counts("vested") == 1, f"vested={counts('vested')}")

        st, rest = http("GET", f"/api/v1/campaigns/{slug}/referral-credits", None, token)
        rc = (rest or {}).get("counts") or {}
        st2, mcp, _res = mcp_call(api_key, "incentiveswift_referral_credit_counts", {"campaign_id": campaign_id})
        check("REST reads pending=0 vested=1 after the purchase",
              rc.get("pending") == 0 and rc.get("vested") == 1, f"REST counts={rc}")
        check("MCP reads the SAME pending=0 vested=1",
              st2 == 200 and mcp.get("pending") == 0 and mcp.get("vested") == 1,
              f"status={st2} MCP={mcp}")

        # ── read-only + owner-scoped: a foreign campaign answers not_found (404-not-403) ────────
        db_one("INSERT INTO accounts (id, name, email, password_hash, role, plan_tier_id, tenant_id, "
               f"slug, purchase_pin, probe_harness) VALUES ('{account2_id}', 'MCP Vesting Other {stamp}', "
               f"'probe-mcpvest2-{stamp}@example.invalid', 'x', 'company_admin', NULL, '{account2_id}', "
               f"'{account2_id}', '0000', '{HARNESS}')")
        db_one("INSERT INTO campaigns (id, name, slug, type, status, config, tag_namespace, account_id, path) "
               f"VALUES ('{campaign2_id}', 'MCP Vesting Other {stamp}', 'other-{slug}', 'quiz', 'active', "
               f"'{{}}'::jsonb, 'other-{slug}', '{account2_id}', 'other-{slug}')")
        st2, mcp, res = mcp_call(api_key, "incentiveswift_referral_credit_counts", {"campaign_id": campaign2_id})
        check("a FOREIGN campaign answers not_found over the MCP door (the 404-not-403 rule)",
              st2 == 200 and bool(res.get("isError")) and "not found" in str(mcp).lower(),
              f"status={st2} isError={res.get('isError')} content={mcp}")

    finally:
        # campaign_referrals has NO FK to campaigns, so it must be swept explicitly.
        db_one(f"DELETE FROM campaign_referrals WHERE campaign_id IN ('{campaign_id}','{campaign2_id}')")
        for aid in (account_id, account2_id):
            db_one(f"DELETE FROM campaigns WHERE account_id='{aid}'")
        db_one(f"DELETE FROM contacts WHERE id IN ('{referrer_id}','{friend_id}')")
        db_one(f"DELETE FROM accounts WHERE id IN ('{account_id}','{account2_id}')")
        left = db_one(f"SELECT count(*) FROM accounts WHERE id IN ('{account_id}','{account2_id}') "
                      f"OR email LIKE 'probe-mcpvest-%'")
        print(f"\ncleanup: probe account rows left = {left}")

    print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
    if FAIL:
        print("FAILED:")
        for n in FAIL:
            print("  - " + n)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
