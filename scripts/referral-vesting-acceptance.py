#!/usr/bin/env python3
"""Live proof — IncentiveSwift: a referral credit vests ONLY on a verified purchase.

Kanban t_282edb78 (David, 2026-12-07). Everything this script asserts is measured against the RUNNING
app on its own port and its own database — no mocks, no in-process stubs.

The four proofs on the card, plus the console sentence and the 'signup' mode:

  1. a referred SIGNUP               -> 0 credit rows, 1 pending row worth 0 points, balance 0
  2. a verified PAYMENT (signed)     -> exactly 1 vested credit, the points land
  3. REPLAY the same payment         -> still exactly 1 credit (the provider replay is refused)
  4. a REFUND                        -> a reversal DEBIT row, the balance nets to 0, the referral
                                        is waiting again (a new pending row)
  5. the console sentence            -> "Waiting for a verified purchase since <date>"
  6. trigger='signup'                -> a signup vests immediately, and the console says so

Usage:
    python3 scripts/referral-vesting-acceptance.py [--base http://127.0.0.1:8083]

Exit 0 = every check passed. Exit 1 = at least one failed (the failing ones are printed).
Probe rows are created under a fresh account id and removed at the end.
"""
from __future__ import annotations

import argparse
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

PASS: list[str] = []
FAIL: list[str] = []
HARNESS = "referral-vesting-acceptance"


def check(name: str, ok: bool, detail: str = "") -> None:
    (PASS if ok else FAIL).append(name)
    print(("PASS  " if ok else "FAIL  ") + name + (f"  [{detail}]" if detail else ""))


def http(method: str, url: str, body=None, token: str | None = None, raw: bytes | None = None,
         headers: dict | None = None):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    req.add_header("User-Agent", "incentiveswift-referral-vesting-acceptance/1")
    if token:
        req.add_header("Authorization", "Bearer " + token)
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=45) as r:
            payload = r.read()
            try:
                return r.status, json.loads(payload.decode()) if payload else {}
            except ValueError:
                return r.status, {"raw": payload.decode(errors="replace")}
    except urllib.error.HTTPError as e:
        payload = e.read()
        try:
            return e.code, json.loads(payload.decode()) if payload else {}
        except ValueError:
            return e.code, {"raw": payload.decode(errors="replace")}


class Db:
    """The app's own database, reached with the fleet's swift-psql wrapper (role `swift`,
    BYPASSRLS) so the probe can insert/read/delete its own rows regardless of the tenant RLS
    policies that now cover accounts/campaigns/contacts. The JWT secret comes from the container."""

    def __init__(self, app_container: str) -> None:
        self.secret = subprocess.run(["docker", "exec", app_container, "printenv", "JWT_SECRET"],
                                     capture_output=True, text=True, check=True).stdout.strip()

    def q(self, sql: str):
        out = subprocess.run(["/opt/swift/bin/swift-psql.sh", "incentiveswift",
                              "-At", "-F", "\x1f", "-v", "ON_ERROR_STOP=1", "-c", sql],
                             capture_output=True, text=True, timeout=90)
        if out.returncode != 0:
            raise SystemExit(f"SQL failed: {out.stderr.strip()[:400]}\n--- {sql[:240]}")
        return [line.split("\x1f") for line in out.stdout.splitlines() if line.strip()]

    def one(self, sql: str) -> str:
        rows = self.q(sql)
        return rows[0][0] if rows else ""


def b64(b: bytes) -> str:
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def jwt(secret: str, sub: str, role: str = "company_admin", ttl: int = 1800) -> str:
    now = int(time.time())
    head = b64(json.dumps({"alg": "HS256", "typ": "JWT"}, separators=(",", ":")).encode())
    body = b64(json.dumps({"sub": sub, "role": role, "iat": now, "exp": now + ttl},
                          separators=(",", ":")).encode())
    sig = b64(hmac.new(secret.encode(), f"{head}.{body}".encode(), hashlib.sha256).digest())
    return f"{head}.{body}.{sig}"


def stripe_header(secret: str, body: bytes, ts: int | None = None) -> str:
    stamp = int(time.time()) if ts is None else ts
    sig = hmac.new(secret.encode(), f"{stamp}.".encode() + body, hashlib.sha256).hexdigest()
    return f"t={stamp},v1={sig}"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="http://127.0.0.1:8083")
    ap.add_argument("--container", default="incentiveswift")
    args = ap.parse_args()
    base = args.base.rstrip("/")
    db = Db(args.container)
    stamp = str(int(time.time()))[-7:]

    account_id = str(uuid.uuid4())
    campaign_id = str(uuid.uuid4())
    referrer_id = str(uuid.uuid4())
    friend_id = str(uuid.uuid4())
    friend2_id = str(uuid.uuid4())
    code = f"VRF{stamp}"
    slug = f"referral-vesting-probe-{stamp}"
    friend_email = f"probe-friend-{stamp}@example.invalid"
    friend2_email = f"probe-friend2-{stamp}@example.invalid"
    pi_id = f"pi_probe_{stamp}"
    evt_purchase = f"evt_probe_purchase_{stamp}"
    evt_refund = f"evt_probe_refund_{stamp}"
    webhook_secret = f"whsec_probe_{stamp}"

    def credits(status: str | None = None) -> int:
        where = f" AND status='{status}'" if status else ""
        return int(db.one("SELECT count(*) FROM referral_credits "
                          f"WHERE account_id='{account_id}'{where}"))

    def balance(contact: str) -> int:
        v = db.one("SELECT COALESCE(SUM(points_balance),0) FROM campaign_points_balance "
                   f"WHERE campaign_id='{campaign_id}' AND contact_id='{contact}'")
        return int(v or 0)

    def ledger_sum(contact: str) -> int:
        """What the LEDGER says this referral paid: credits minus debits. A reversal nets to 0."""
        v = db.one("SELECT COALESCE(SUM(-points),0) FROM referral_credits "
                   f"WHERE campaign_id='{campaign_id}' AND referrer_contact_id='{contact}' "
                   "AND kind IN ('credit','debit') AND status IN ('vested','posted','reversed')")
        # credit rows are positive money paid only while vested; a 'reversed' credit was taken back
        v2 = db.one("SELECT COALESCE(SUM(CASE WHEN kind='debit' THEN 0 ELSE CASE WHEN status='vested' "
                    f"THEN points ELSE 0 END END),0) FROM referral_credits WHERE campaign_id='{campaign_id}' "
                    f"AND referrer_contact_id='{contact}'")
        debits = db.one("SELECT COALESCE(SUM(-points),0) FROM referral_credits "
                        f"WHERE campaign_id='{campaign_id}' AND referrer_contact_id='{contact}' "
                        "AND kind='debit'")
        return int(v2 or 0) - int(debits or 0)

    try:
        # ── the probe workspace: one account, one active campaign with a referral code ────────────
        db.q("INSERT INTO accounts (id, name, email, password_hash, role, plan_tier_id, tenant_id, "
             "slug, purchase_pin, probe_harness) "
             f"VALUES ('{account_id}', 'Referral Vesting Probe {stamp}', "
             f"'probe-refvest-{stamp}@example.invalid', 'x', 'company_admin', NULL, '{account_id}', "
             f"'{account_id}', '0000', '{HARNESS}')")
        db.q("INSERT INTO campaigns (id, name, slug, type, status, config, tag_namespace, account_id, path) "
             f"VALUES ('{campaign_id}', 'Referral Vesting Probe {stamp}', '{slug}', 'quiz', 'active', "
             '\'{"referrer_points": 25, "block_same_ip": false}\', '
             f"'{slug}', '{account_id}', '{slug}')")
        db.q("INSERT INTO contacts (id, first_name, email) VALUES "
             f"('{referrer_id}', 'Referrer', 'probe-referrer-{stamp}@example.invalid'), "
             f"('{friend_id}', 'Friend', '{friend_email}'), "
             f"('{friend2_id}', 'Friend2', '{friend2_email}')")
        db.q("INSERT INTO campaign_referrals (campaign_id, referrer_contact_id, referral_code, source) "
             f"VALUES ('{campaign_id}', '{referrer_id}', '{code}', 'probe')")
        token = jwt(db.secret, account_id)

        # ── 1. A REFERRED SIGNUP EARNS ZERO ───────────────────────────────────────────────────────
        st, body = http("POST", f"{base}/api/v1/entries", {
            "campaign_slug": slug,
            "contact": {"first_name": "Friend", "email": friend_email},
            "ref": code,
        })
        check("a referred signup is accepted by the public entry door",
              st == 200, f"status={st} body={json.dumps(body)[:160]}")
        check("PROOF 1 — the signup minted no credit (0 credit rows)",
              credits("vested") == 0, f"vested={credits('vested')}")
        check("PROOF 1 — the referral waits: exactly 1 pending row, worth 0 points",
              credits("pending") == 1 and db.one(
                  "SELECT points FROM referral_credits "
                  f"WHERE account_id='{account_id}' AND status='pending'") == "0",
              f"pending={credits('pending')}")
        check("PROOF 1 — the referrer's balance is still 0",
              balance(referrer_id) == 0, f"balance={balance(referrer_id)}")
        check("PROOF 1 — the referral is NOT marked converted",
              db.one(f"SELECT converted FROM campaign_referrals WHERE campaign_id='{campaign_id}'"
                     f" AND referral_code='{code}'") == "f")

        # ── 5. THE CONSOLE SAYS WHY IT IS PENDING ────────────────────────────────────────────────
        st, listing = http("GET", f"{base}/api/v1/campaigns/{slug}/referral-credits", None, token)
        rows = (listing or {}).get("credits") or []
        pending_row = next((r for r in rows if r.get("status") == "pending"), {})
        check("the console lists the pending referral with the reason and the signup date",
              st == 200 and str(pending_row.get("sentence", "")).startswith(
                  "Waiting for a verified purchase since "),
              str(pending_row.get("sentence"))[:120])
        check("the console reports the mode in force (verified_purchase by default)",
              (listing or {}).get("trigger") == "verified_purchase",
              str((listing or {}).get("trigger")))

        # ── the payment path: a real provider slot, so the webhook can verify a signature ────────
        st, body = http("POST", f"{base}/api/v1/provider-keys", {
            "provider": "stripe",
            "api_key": "sk_" + "test_" + "0" * 85,
            "secrets": {"publishable_key": "pk_test_probe_publishable_9999",
                        "webhook_signing_secret": webhook_secret},
            "is_active": True,
        }, token)
        check("the Stripe slot saves (so the receiver has a secret to verify)", st == 200,
              f"status={st} body={json.dumps(body)[:120]}")
        st, body = http("PUT", f"{base}/api/v1/payment-processors", {"provider": "stripe"}, token)
        check("Stripe is the active processor", st == 200, f"status={st}")

        purchase_payload = json.dumps({
            "id": evt_purchase,
            "type": "payment_intent.succeeded",
            "data": {"object": {"id": pi_id, "receipt_email": friend_email,
                                "amount_received": 4900, "currency": "usd"}},
        }).encode()

        # ── 2. A VERIFIED PURCHASE VESTS EXACTLY ONE CREDIT ──────────────────────────────────────
        st, body = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=purchase_payload,
                        headers={"Stripe-Signature": stripe_header(webhook_secret, purchase_payload)})
        check("a correctly signed payment is accepted by the receiver",
              st == 200 and (body or {}).get("recorded") is True,
              f"status={st} body={json.dumps(body)[:140]}")
        check("PROOF 2 — exactly ONE credit vested",
              credits("vested") == 1, f"vested={credits('vested')}")
        check("PROOF 2 — the credit carries the purchase it was paid on",
              db.one("SELECT purchase_id FROM referral_credits "
                     f"WHERE account_id='{account_id}' AND status='vested'") == f"stripe:{pi_id}")
        check("PROOF 2 — the points actually landed in the referrer's balance",
              balance(referrer_id) == 25, f"balance={balance(referrer_id)}")
        check("PROOF 2 — the referral is now marked converted",
              db.one(f"SELECT converted FROM campaign_referrals WHERE campaign_id='{campaign_id}'"
                     f" AND referral_code='{code}'") == "t")
        check("PROOF 2 — the pending row is gone (it became the vested one)",
              credits("pending") == 0, f"pending={credits('pending')}")

        # ── 3. REPLAYING THE SAME PAYMENT DOES NOT DOUBLE-PAY ────────────────────────────────────
        st, body = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=purchase_payload,
                        headers={"Stripe-Signature": stripe_header(webhook_secret, purchase_payload)})
        check("the provider replay is refused (4xx), so it cannot vest twice",
              400 <= st < 500, f"status={st}")
        check("PROOF 3 — still exactly ONE credit after the replay",
              credits("vested") == 1, f"vested={credits('vested')}")
        check("PROOF 3 — the replay recorded no second purchase and paid nothing again",
              db.one("SELECT count(*) FROM verified_purchases "
                     f"WHERE account_id='{account_id}' AND kind='purchase'") == "1"
              and balance(referrer_id) == 25, f"balance={balance(referrer_id)}")

        # ── 4. A REFUND REVERSES IT: A DEBIT ROW, BALANCE NET ZERO, REFERRAL WAITING AGAIN ───────
        refund_payload = json.dumps({
            "id": evt_refund,
            "type": "charge.refunded",
            "data": {"object": {"id": pi_id, "receipt_email": friend_email,
                                "amount": 4900, "currency": "usd"}},
        }).encode()
        st, body = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=refund_payload,
                        headers={"Stripe-Signature": stripe_header(webhook_secret, refund_payload)})
        check("a signed refund is accepted by the receiver", st == 200, f"status={st}")
        check("PROOF 4 — a reversal DEBIT row exists (history was added to, not edited)",
              int(db.one("SELECT count(*) FROM referral_credits WHERE account_id="
                         f"'{account_id}' AND kind='debit'")) == 1,
              db.one("SELECT count(*) FROM referral_credits WHERE account_id="
                     f"'{account_id}' AND kind='debit'"))
        check("PROOF 4 — the balance nets to ZERO",
              balance(referrer_id) == 0, f"balance={balance(referrer_id)}")
        check("PROOF 4 — the original credit is marked reversed, not deleted",
              db.one("SELECT count(*) FROM referral_credits WHERE account_id="
                     f"'{account_id}' AND status='reversed'") == "1")
        check("PROOF 4 — the referral is waiting for a verified purchase again",
              credits("pending") == 1
              and db.one(f"SELECT converted FROM campaign_referrals WHERE campaign_id='{campaign_id}'"
                         f" AND referral_code='{code}'") == "f",
              f"pending={credits('pending')}")

        # ── 6. THE OTHER MODE: trigger='signup' pays on arrival, through the same ledger ──────────
        st, body = http("PUT", f"{base}/api/v1/campaigns/{slug}/referral-credits/settings",
                        {"trigger": "signup"}, token)
        check("the creator can choose the 'signup' mode", st == 200 and
              (body or {}).get("trigger") == "signup", f"status={st} body={json.dumps(body)[:120]}")
        st, body = http("POST", f"{base}/api/v1/entries", {
            "campaign_slug": slug,
            "contact": {"first_name": "Friend2", "email": friend2_email},
            "ref": code,
        })
        check("a second friend signs up", st == 200, f"status={st}")
        check("in 'signup' mode the arrival vests immediately",
              db.one("SELECT count(*) FROM referral_credits "
                     f"WHERE account_id='{account_id}' AND status='vested' AND trigger='signup' "
                     f"AND lower(referred_email)=lower('{friend2_email}')") == "1")
        check("the credit row records the mode it vested under (history is not rewritten)",
              db.one("SELECT trigger FROM referral_credits WHERE account_id="
                     f"'{account_id}' AND lower(referred_email)=lower('{friend2_email}')") == "signup")

        st, listing = http("GET", f"{base}/api/v1/campaigns/{slug}/referral-credits", None, token)
        rows = (listing or {}).get("credits") or []
        # Match the signup-mode row by its trigger, not by email: `email` is nullable (the handler
        # decodes it as Option) and a missing email is not what this leg is about — the SENTENCE is.
        signup_row = next((r for r in rows if r.get("trigger") == "signup"), {})
        check("the console says a credit was given on signup, in words",
              str(signup_row.get("sentence", "")).startswith("Credited on signup"),
              str(signup_row.get("sentence"))[:120])
        check("the console reports the mode that is now in force",
              (listing or {}).get("trigger") == "signup")

        # ── the second payment for the SAME friend must not pay twice ───────────────────────────
        before = balance(referrer_id)
        second = json.dumps({
            "id": evt_purchase + "_2",
            "type": "payment_intent.succeeded",
            "data": {"object": {"id": pi_id + "_2", "receipt_email": friend2_email,
                                "amount_received": 4900, "currency": "usd"}},
        }).encode()
        st, body = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=second,
                        headers={"Stripe-Signature": stripe_header(webhook_secret, second)})
        check("a SECOND payment for an already-credited friend pays nothing again",
              st == 200 and balance(referrer_id) == before,
              f"status={st} balance {before}->{balance(referrer_id)}")
        check("the second payment is still recorded as a verified purchase (money is money)",
              db.one("SELECT count(*) FROM verified_purchases "
                     f"WHERE account_id='{account_id}' AND kind='purchase'") == "2")
        # The first friend's credit was REVERSED by the refund leg above, so exactly ONE vested
        # credit exists: the signup-mode one. The second payment must not add another (=== 1).
        check("but it minted no extra credit row",
              int(db.one("SELECT count(*) FROM referral_credits WHERE account_id="
                         f"'{account_id}' AND kind='credit' AND status='vested'")) == 1,
              db.one("SELECT count(*) FROM referral_credits WHERE account_id="
                     f"'{account_id}' AND kind='credit' AND status='vested'"))

    finally:
        # Probe rows are named so they sweep; the account cascade takes the rest with it.
        try:
            # campaign_referrals has NO FK to campaigns (measured: deleting the campaign left the
            # row dangling), so it must be swept explicitly.
            db.q(f"DELETE FROM campaign_referrals WHERE campaign_id='{campaign_id}'")
            db.q(f"DELETE FROM campaigns WHERE account_id='{account_id}'")
            db.q("DELETE FROM contacts WHERE id IN ('%s','%s','%s')" % (referrer_id, friend_id, friend2_id))
            db.q(f"DELETE FROM accounts WHERE id='{account_id}'")
            left = db.one("SELECT count(*) FROM accounts "
                          f"WHERE id='{account_id}' OR email LIKE 'probe-refvest-%'")
            print(f"\ncleanup: probe account rows left = {left}")
        except SystemExit as e:  # cleanup must never hide the verdict
            print(f"\ncleanup warning: {e}")

    print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
    if FAIL:
        print("FAILED:")
        for name in FAIL:
            print("  - " + name)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
