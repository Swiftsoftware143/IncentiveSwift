#!/usr/bin/env python3
"""Payment processors — live acceptance (kanban t_0ad5f2d3).

Port of the CoreSwift harness (proved live on t_4241f51d), adapted to IncentiveSwift's routes
(`/api/v1/...`) and tenancy (an `accounts` row is the workspace; the JWT `sub` IS the account id).

Proves, against the running IncentiveSwift container and its real database:
  1. each slot SAVES, is sealed at rest (`api_key` and every companion value read back as `enc:v1:`),
     and is MASKED on every read (list, single, and the processor list);
  2. TEST CONNECTION returns the provider's OWN answer for a deliberately wrong key (verbatim refusal),
     and moves no money (read/query calls only);
  3. an UNSIGNED webhook body is refused 4xx and writes nothing; a correctly signed event is accepted
     and recorded once; a REPLAY and a STALE delivery are refused;
  4. with the active processor unconfigured, checkout refuses with the sentence
     "Payments are not set up for this workspace yet" and creates no row;
  5. switching the active processor changes WHICH receiver answers.

Every probe row belongs to a probe account stamped with this harness and is deleted at the end; the
script asserts the baseline came back. Usage:

    python3 scripts/payment-processors-acceptance.py [--base http://127.0.0.1:8083]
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

HARNESS = "t_0ad5f2d3"
PASS: list[str] = []
FAIL: list[str] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    (PASS if ok else FAIL).append(name)
    print(("PASS  " if ok else "FAIL  ") + name + (f"  [{detail}]" if detail else ""))


def http(method: str, url: str, body=None, token: str | None = None, raw: bytes | None = None,
         headers: dict | None = None):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    req.add_header("User-Agent", "incentiveswift-payment-processors-acceptance/1")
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
    def __init__(self, app_container: str) -> None:
        self.url = subprocess.run(["docker", "exec", app_container, "printenv", "DATABASE_URL"],
                                  capture_output=True, text=True, check=True).stdout.strip()
        self.secret = subprocess.run(["docker", "exec", app_container, "printenv", "JWT_SECRET"],
                                     capture_output=True, text=True, check=True).stdout.strip()

    def q(self, sql: str):
        out = subprocess.run(["psql", self.url, "-At", "-F", "\x1f", "-v", "ON_ERROR_STOP=1", "-c", sql],
                             capture_output=True, text=True, timeout=60)
        if out.returncode != 0:
            raise SystemExit(f"SQL failed: {out.stderr.strip()[:400]}\n--- {sql[:200]}")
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


def sig_hex(secret: str, message: bytes) -> str:
    return hmac.new(secret.encode(), message, hashlib.sha256).hexdigest()


def stripe_header(secret: str, body: bytes, ts: int | None = None) -> str:
    stamp = int(time.time()) if ts is None else ts
    return f"t={stamp},v1={sig_hex(secret, f'{stamp}.'.encode() + body)}"


def nmi_header(secret: str, body: bytes, nonce: str) -> str:
    return f"t={nonce},s={sig_hex(secret, f'{nonce}.'.encode() + body)}"


def epi_header(secret: str, body: bytes, ts: int | None = None) -> str:
    stamp = int(time.time()) if ts is None else ts
    return f"t={stamp},v1={sig_hex(secret, f'{stamp}.'.encode() + body)}"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="http://127.0.0.1:8083")
    ap.add_argument("--container", default="incentiveswift")
    args = ap.parse_args()
    base = args.base.rstrip("/")
    db = Db(args.container)
    stamp = str(int(time.time()))[-7:]
    accounts: list[str] = []

    def probe_account(tag: str) -> dict:
        aid = str(uuid.uuid4())
        db.q("INSERT INTO accounts (id, name, email, password_hash, role, plan_tier_id, tenant_id, "
             "slug, purchase_pin, probe_harness) "
             f"VALUES ('{aid}', 'Payment Probe {tag} {stamp}', "
             f"'probe-pay-{tag}-{stamp}@example.invalid', 'x', 'company_admin', NULL, "
             f"'{aid}', 'probe-pay-{aid}', '0000', '{HARNESS}')")
        accounts.append(aid)
        return {"account": aid, "token": jwt(db.secret, aid)}

    def events(aid: str, provider: str) -> int:
        return int(db.one(f"SELECT count(*) FROM payment_webhook_events WHERE account_id='{aid}' "
                          f"AND provider='{provider}'"))

    def keys(aid: str) -> int:
        return int(db.one(f"SELECT count(*) FROM provider_keys WHERE account_id='{aid}'"))

    def checkout_sessions(aid: str) -> int:
        return int(db.one(f"SELECT count(*) FROM checkout_sessions WHERE account_id='{aid}'"))

    paid_plan = db.one("SELECT id FROM plans WHERE is_active AND "
                       "COALESCE(NULLIF(price_monthly, 0), price) > 0 "
                       "ORDER BY COALESCE(NULLIF(price_monthly, 0), price) LIMIT 1")
    if not paid_plan:
        print("SKIP: this install has no active paid plan, so the checkout refusal cannot be exercised.")
        return 1

    a = probe_account("a")
    token = a["token"]

    # ── 4. checkout refuses in words, and writes nothing ────────────────────────────────────────────
    before_sessions = checkout_sessions(a["account"])
    st, body = http("POST", f"{base}/api/v1/checkout/create",
                    {"plan_id": paid_plan, "billing_cycle": "month"}, token)
    sentence = json.dumps(body)
    after_sessions = checkout_sessions(a["account"])
    check("checkout with no processor chosen refuses in words", st == 503 and
          "Payments are not set up for this workspace yet" in sentence, f"status={st} body={sentence[:160]}")
    check("the refusal created no checkout session and no webhook evidence",
          before_sessions == after_sessions and events(a["account"], "stripe") == 0,
          f"sessions {before_sessions}->{after_sessions}")

    # ── 1. each slot saves, is sealed, and is masked on every read ─────────────────────────────────
    stripe_secret = f"whsec_probe_{stamp}"
    st, body = http("POST", f"{base}/api/v1/provider-keys", {
        "provider": "stripe",
        # Built by concatenation on purpose: no Stripe-key-shaped literal lives in this repo (push protection).
        "api_key": "sk_" + "test_" + "0" * 85,
        "secrets": {"publishable_key": "pk_test_probe_publishable_9999", "webhook_signing_secret": stripe_secret},
        "is_active": True,
    }, token)
    check("Stripe slot saves (200)", st == 200, f"status={st} body={str(body)[:120]}")

    sealed_key = db.one(f"SELECT api_key FROM provider_keys WHERE account_id='{a['account']}' AND provider='stripe'")
    sealed_companions = db.one(
        f"SELECT coalesce(secrets->>'webhook_signing_secret','') FROM provider_keys "
        f"WHERE account_id='{a['account']}' AND provider='stripe'")
    sealed_publishable = db.one(
        f"SELECT coalesce(secrets->>'publishable_key','') FROM provider_keys "
        f"WHERE account_id='{a['account']}' AND provider='stripe'")
    check("primary credential is sealed at rest (enc:v1:)", sealed_key.startswith("enc:v1:"), sealed_key[:14])
    check("webhook signing secret is sealed at rest",
          sealed_companions.startswith("enc:v1:"), sealed_companions[:14])
    check("publishable key is sealed at rest", sealed_publishable.startswith("enc:v1:"),
          sealed_publishable[:14])

    st, listing = http("GET", f"{base}/api/v1/provider-keys", None, token)
    raw = json.dumps(listing)
    stripe_row = next((k for k in (listing.get("items") or []) if k.get("provider") == "stripe"), {})
    check("GET /provider-keys masks the primary key",
          st == 200 and stripe_secret not in raw and "..." in stripe_row.get("api_key_masked", ""),
          stripe_row.get("api_key_masked", ""))
    check("GET /provider-keys masks the companion secrets",
          "webhook_signing_secret" in stripe_row.get("secrets_masked", {})
          and stripe_secret not in raw and "9999" not in raw,
          json.dumps(stripe_row.get("secrets_masked", {})))

    st, single = http("GET", f"{base}/api/v1/provider-keys/stripe", None, token)
    single_raw = json.dumps(single)
    check("GET /provider-keys/:provider masks too",
          st == 200 and stripe_secret not in single_raw and "9999" not in single_raw
          and single.get("secrets_masked", {}).get("webhook_signing_secret", "").count("...") == 1,
          single.get("api_key_masked", ""))

    st, procs = http("GET", f"{base}/api/v1/payment-processors", None, token)
    slots = {s["provider"]: s for s in (procs.get("items") or [])}
    check("GET /payment-processors lists the three slots",
          st == 200 and sorted(slots) == ["epi", "nmi", "stripe"], f"status={st} keys={sorted(slots)}")
    check("the Stripe slot reads as configured with a masked key and webhook address",
          slots.get("stripe", {}).get("configured") is True
          and stripe_secret not in json.dumps(slots.get("stripe", {}))
          and slots.get("stripe", {}).get("webhook_url", "").endswith("/api/v1/payment-webhooks/stripe"),
          slots.get("stripe", {}).get("webhook_url", ""))

    # ── 2. test connection: the provider's own refusal, never a charge ─────────────────────────────
    st, res = http("POST", f"{base}/api/v1/payment-processors/stripe/test", {}, token)
    check("Stripe test connection with a WRONG key answers the provider's refusal in words",
          st == 200 and res.get("ok") is False and "Stripe refused" in res.get("message", ""),
          f"status={st} msg={res.get('message', '')[:140]}")

    # Replace with a dummy CORRECT-FORMAT key, round-tripping the masked companions (they must survive).
    st, body = http("POST", f"{base}/api/v1/provider-keys", {
        "provider": "stripe",
        # Built by concatenation on purpose: no Stripe-key-shaped literal lives in this repo (push protection).
        "api_key": "sk_" + "test_" + "0" * 85,
        "secrets": {"webhook_signing_secret": stripe_row.get("secrets_masked", {}).get("webhook_signing_secret", ""),
                    "publishable_key": stripe_row.get("secrets_masked", {}).get("publishable_key", "")},
        "is_active": True,
    }, token)
    still_sealed = db.one(
        f"SELECT coalesce(secrets->>'webhook_signing_secret','') FROM provider_keys "
        f"WHERE account_id='{a['account']}' AND provider='stripe'")
    check("replacing the key round-trips the mask and KEEPS the stored secrets",
          st == 200 and still_sealed.startswith("enc:v1:") and still_sealed == sealed_companions,
          f"status={st}")
    st, res2 = http("POST", f"{base}/api/v1/payment-processors/stripe/test", {}, token)
    verbatim = res2.get("message", "")
    check("Stripe test connection with a dummy correct-format key records the provider's answer verbatim",
          st == 200 and res2.get("ok") is False and bool(verbatim) and "Stripe" in verbatim,
          verbatim[:160])

    # ── 3 + 5. webhook receivers: unsigned / stale / forged / valid / replay ───────────────────────
    st, _ = http("POST", f"{base}/api/v1/payment-webhooks/stripe",
                 raw=b'{"id":"evt_unsigned_1","type":"payment_intent.succeeded"}')
    check("an UNSIGNED Stripe body is refused 4xx", 400 <= st < 500, f"status={st}")
    check("the unsigned body recorded nothing", events(a["account"], "stripe") == 0)

    payload = json.dumps({"id": "evt_valid_1", "type": "payment_intent.succeeded"}).encode()
    stale_hdr = stripe_header(stripe_secret, payload, ts=int(time.time()) - 3600)
    st, _ = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=payload,
                 headers={"Stripe-Signature": stale_hdr})
    check("a STALE signed Stripe event is refused 4xx", 400 <= st < 500, f"status={st}")
    check("the stale body recorded nothing", events(a["account"], "stripe") == 0)

    forged = stripe_header("whsec_not_the_one", payload)
    st, _ = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=payload,
                 headers={"Stripe-Signature": forged})
    check("a FORGED signature is refused 4xx", 400 <= st < 500, f"status={st}")
    check("the forged body recorded nothing", events(a["account"], "stripe") == 0)

    # Choose Stripe as the active processor (a setting, not a deploy).
    st, body = http("PUT", f"{base}/api/v1/payment-processors", {"provider": "stripe"}, token)
    check("PUT /payment-processors makes Stripe the active processor", st == 200 and body.get("active") == "stripe",
          f"status={st} body={str(body)[:120]}")

    good = stripe_header(stripe_secret, payload)
    st, body = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=payload,
                    headers={"Stripe-Signature": good})
    check("a CORRECTLY SIGNED Stripe event is accepted", st == 200 and body.get("recorded") is True,
          f"status={st} body={str(body)[:120]}")
    check("the accepted event is recorded exactly once with signature_verified",
          events(a["account"], "stripe") == 1 and
          db.one(f"SELECT signature_verified FROM payment_webhook_events WHERE account_id='{a['account']}' "
                 f"AND provider='stripe'") == "t")

    st, _ = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=payload,
                 headers={"Stripe-Signature": good})
    check("the SAME delivery replayed is refused 409 and not stored twice",
          400 <= st < 500 and events(a["account"], "stripe") == 1, f"status={st}")

    # ── the switch changes WHICH receiver answers ─────────────────────────────────────────────────
    nmi_secret = f"nmi_probe_{stamp}"
    st, _ = http("POST", f"{base}/api/v1/provider-keys", {
        "provider": "nmi",
        "api_key": "nmi_probe_security_key_deliberately_wrong",
        "base_url": "https://secure.nmi.com",
        "metadata": {"username": "probeuser"},
        "secrets": {"tokenization_key": "tok_probe_collect_js", "webhook_signing_secret": nmi_secret},
        "is_active": True,
    }, token)
    check("NMI slot saves (200)", st == 200, f"status={st}")
    nmi_key_sealed = db.one(
        f"SELECT coalesce(secrets->>'tokenization_key','') FROM provider_keys "
        f"WHERE account_id='{a['account']}' AND provider='nmi'")
    check("NMI tokenization key is sealed at rest", nmi_key_sealed.startswith("enc:v1:"), nmi_key_sealed[:14])

    st, res = http("POST", f"{base}/api/v1/payment-processors/nmi/test", {}, token)
    check("NMI test connection with a wrong key answers the gateway's refusal in words",
          st == 200 and res.get("ok") is False and "NMI" in res.get("message", ""),
          f"status={st} msg={res.get('message', '')[:160]}")

    st, body = http("PUT", f"{base}/api/v1/payment-processors", {"provider": "nmi"}, token)
    check("PUT /payment-processors switches the active processor to NMI", st == 200 and body.get("active") == "nmi",
          f"status={st}")

    next_stripe = json.dumps({"id": "evt_after_switch", "type": "payment_intent.succeeded"}).encode()
    st, body = http("POST", f"{base}/api/v1/payment-webhooks/stripe", raw=next_stripe,
                    headers={"Stripe-Signature": stripe_header(stripe_secret, next_stripe)})
    check("with NMI active, a signed STRIPE event is refused 409 naming the active processor",
          st == 409 and "not the active payment processor" in json.dumps(body), f"status={st} body={str(body)[:160]}")
    check("the refused Stripe event was not recorded", events(a["account"], "stripe") == 1)

    nmi_payload = json.dumps({"event_id": f"txn_{stamp}", "event": "transaction.sale.success"}).encode()
    st, body = http("POST", f"{base}/api/v1/payment-webhooks/nmi", raw=nmi_payload,
                    headers={"Webhook-Signature": nmi_header(nmi_secret, nmi_payload, f"nonce{stamp}")})
    check("with NMI active, a signed NMI event is accepted", st == 200 and body.get("recorded") is True,
          f"status={st} body={str(body)[:140]}")
    check("the NMI event is recorded", events(a["account"], "nmi") == 1)

    st, _ = http("POST", f"{base}/api/v1/payment-webhooks/nmi", raw=nmi_payload,
                 headers={"Webhook-Signature": nmi_header(nmi_secret, nmi_payload, f"nonce{stamp}")})
    check("the NMI nonce replayed is refused (replay guard)", 400 <= st < 500 and events(a["account"], "nmi") == 1,
          f"status={st}")

    # ── EPI slot, its test, and its receiver ──────────────────────────────────────────────────────
    epi_secret = f"whsec_epi_probe_{stamp}"
    st, _ = http("POST", f"{base}/api/v1/provider-keys", {
        "provider": "epi",
        "api_key": "m360_test_probe_deliberately_wrong",
        "base_url": "https://www.merchant360.com/api/m360/v1",
        "metadata": {"terminal_id": "probe-terminal"},
        "secrets": {"webhook_signing_secret": epi_secret},
        "is_active": True,
    }, token)
    check("EPI slot saves (200)", st == 200, f"status={st}")
    st, res = http("POST", f"{base}/api/v1/payment-processors/epi/test", {}, token)
    check("EPI test connection with a wrong key answers the gateway's refusal in words",
          st == 200 and res.get("ok") is False and "Electronic Payments" in res.get("message", ""),
          f"status={st} msg={res.get('message', '')[:160]}")

    st, body = http("PUT", f"{base}/api/v1/payment-processors", {"provider": "epi"}, token)
    check("PUT /payment-processors switches the active processor to EPI", st == 200 and body.get("active") == "epi")

    epi_payload = json.dumps({"id": f"evt_epi_{stamp}", "type": "payment.succeeded"}).encode()
    st, body = http("POST", f"{base}/api/v1/payment-webhooks/epi", raw=epi_payload,
                    headers={"M360-Signature": epi_header(epi_secret, epi_payload)})
    check("with EPI active, a signed EPI (M360) event is accepted", st == 200 and body.get("recorded") is True,
          f"status={st} body={str(body)[:140]}")
    check("the EPI event is recorded", events(a["account"], "epi") == 1)

    st, _ = http("POST", f"{base}/api/v1/payment-webhooks/nmi", raw=nmi_payload,
                 headers={"Webhook-Signature": nmi_header(nmi_secret, nmi_payload, f"nonce2{stamp}")})
    check("with EPI active, a signed NMI event is refused 409", st == 409 and events(a["account"], "nmi") == 1,
          f"status={st}")

    # ── selecting an unconfigured slot is refused, in words ───────────────────────────────────────
    b = probe_account("b")
    st, body = http("PUT", f"{base}/api/v1/payment-processors", {"provider": "stripe"}, b["token"])
    sentence = json.dumps(body)
    check("choosing an unconfigured slot is refused with a sentence naming it",
          st == 400 and "not connected on this workspace yet" in sentence, f"status={st} body={sentence[:140]}")
    check("the refused switch wrote no setting",
          db.one(f"SELECT count(*) FROM payment_processor_settings WHERE account_id='{b['account']}'") == "0")

    # ── cleanup, and the baseline must come back ─────────────────────────────────────────────────
    for aid in accounts:
        db.q(f"DELETE FROM accounts WHERE id='{aid}'")
    left_keys = sum(keys(t) for t in accounts)
    left_events = sum(int(db.one(f"SELECT count(*) FROM payment_webhook_events WHERE account_id='{t}'"))
                      for t in accounts)
    left_settings = sum(int(db.one(f"SELECT count(*) FROM payment_processor_settings WHERE account_id='{t}'"))
                        for t in accounts)
    check("cleanup restored the baseline (no probe rows left)",
          left_keys == 0 and left_events == 0 and left_settings == 0,
          f"keys={left_keys} events={left_events} settings={left_settings}")

    print(f"\n{len(PASS)} passed, {len(FAIL)} failed")
    if FAIL:
        for f in FAIL:
            print("  FAILED:", f)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
