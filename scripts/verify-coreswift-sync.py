#!/usr/bin/env python3
"""Verify IncentiveSwift's CoreSwift lead-sync switch on a SCRATCH database with a STUB hub.

SPEC t_4b20c221 §5. Never writes to the live database; never contacts the real hub.
Scenario ON / OFF / 5xx-retry, each with literal PASS/FAIL output.
"""
import http.server
import json
import os
import signal
import socket
import subprocess
import sys
import threading
import time
import urllib.parse
import uuid

REPO = "/opt/swift/apps/IncentiveSwift"
BIN = f"{REPO}/target/release/incentiveswift-api"
MASTER_KEY = "cs-sync-probe-master-key-0123456789abcdef"  # >=32 chars


def sh(cmd, env=None):
    return subprocess.run(cmd, shell=True, capture_output=True, text=True, env=env)


def die(msg):
    print(f"FAIL: {msg}")
    sys.exit(1)


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


# ---------------------------------------------------------------------------
# live DATABASE_URL (from the container env; URL-decoded), never printed
# ---------------------------------------------------------------------------
url = sh(
    "docker exec incentiveswift sh -c 'tr \"\\0\" \"\\n\" < /proc/1/environ' | grep '^DATABASE_URL=' | sed 's/^DATABASE_URL=//'"
).stdout.strip()
url = urllib.parse.unquote(url)
up = urllib.parse.urlparse(url)
LIVE_DB = up.path.lstrip("/")
PGHOST = up.hostname or "localhost"
PGPORT = up.port or 5432
PGUSER = up.username or "swift"
PGPASS = up.password or ""


def psql_env(db):
    env = dict(os.environ)
    env.update(
        {
            "PGHOST": PGHOST,
            "PGPORT": str(PGPORT),
            "PGUSER": PGUSER,
            "PGPASSWORD": PGPASS,
            "PGDATABASE": db,
            # Bounded probe sessions (kanban t_6c93f4c9): a lock wait fails fast instead of
            # spinning for days (`dropdb` / `createdb` are libpq clients and honour these), and
            # no statement outlives the probe.
            "PGOPTIONS": "-c lock_timeout=15s -c statement_timeout=600s",
        }
    )
    return env


def psql(db, sql):
    r = subprocess.run(
        ["psql", "-X", "-q", "-v", "ON_ERROR_STOP=1", "-c", sql],
        env=psql_env(db),
        capture_output=True,
        text=True,
        timeout=600,
    )
    if r.returncode != 0:
        die(f"psql failed: {r.stderr.strip()}\nSQL: {sql}")
    return r.stdout


def psql_val(db, sql):
    r = subprocess.run(
        ["psql", "-X", "-t", "-A", "-q", "-v", "ON_ERROR_STOP=1", "-c", sql],
        env=psql_env(db),
        capture_output=True,
        text=True,
        timeout=600,
    )
    if r.returncode != 0:
        die(f"psql_val failed: {r.stderr.strip()}\nSQL: {sql}")
    return r.stdout.strip()


PROBE = f"cs_sync_probe_incentiveswift_{os.getpid()}"
STUB_PORT = free_port()
APP_PORT = free_port()
STUB_URL = f"http://127.0.0.1:{STUB_PORT}"

# ---------------------------------------------------------------------------
# stub hub
# ---------------------------------------------------------------------------
class StubHub(http.server.BaseHTTPRequestHandler):
    mode = "200"  # "200" | "503"
    bodies = []  # list of (path, body)
    delivered = 0  # count of 200-response POSTs (a real delivered contact)
    lock = threading.Lock()

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        raw = self.rfile.read(n) if n else b""
        try:
            body = json.loads(raw or b"{}")
        except Exception:
            body = {"_raw": raw.decode("utf-8", "replace")}
        with StubHub.lock:
            StubHub.bodies.append((self.path, body))
        if StubHub.mode == "503":
            self.send_response(503)
            self.end_headers()
            self.wfile.write(b'{"error":"hub down"}')
            return
        with StubHub.lock:
            StubHub.delivered += 1
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"id":"stub-contact","ok":true}')

    def log_message(self, format, *args):
        pass


def stub_serve():
    srv = http.server.HTTPServer(("127.0.0.1", STUB_PORT), StubHub)
    srv.serve_forever()


threading.Thread(target=stub_serve, daemon=True).start()
time.sleep(0.4)

# ---------------------------------------------------------------------------
# scratch DB
# ---------------------------------------------------------------------------
subprocess.run(
    ["createdb", PROBE], env=psql_env("postgres"), capture_output=True, text=True, timeout=120
)
dump = subprocess.run(
    ["pg_dump", "-x", "-O", LIVE_DB], env=psql_env(LIVE_DB), capture_output=True, timeout=900
)
if dump.returncode != 0:
    die(f"pg_dump failed: {dump.stderr.decode()}")
load = subprocess.run(
    ["psql", "-X", "-q", "-v", "ON_ERROR_STOP=1", "-d", PROBE],
    env=psql_env(PROBE),
    input=dump.stdout,
    capture_output=True,
    timeout=900,
)
if load.returncode != 0:
    die(f"psql load failed: {load.stderr.decode()}")

# no platform mail in the probe (never mail anyone)
psql(PROBE, "DELETE FROM admin_settings WHERE key = 'email';")

# account + campaign + credential + preset
ACCOUNT = psql_val(PROBE, "SELECT id FROM accounts ORDER BY created_at LIMIT 1;")
if not ACCOUNT or ACCOUNT == "":
    die("no account row in the probe DB")
ACCOUNT_EMAIL = psql_val(PROBE, f"SELECT email FROM accounts WHERE id = '{ACCOUNT}';")

SLUG = f"probe-giveaway-{os.getpid()}"
psql(
    PROBE,
    f"""INSERT INTO campaigns
        (id, account_id, name, slug, type, status, config, tag_namespace,
         outcome_tags, delivery_method, delivery_config, loyalty_points_per_play,
         auto_enroll_loyalty, surface_config, iqs_funnel_id)
     VALUES (gen_random_uuid(), '{ACCOUNT}', 'Probe Giveaway {os.getpid()}', '{SLUG}',
             'score_reveal', 'active', '{{}}', 'probe', '{{}}', 'webhook', '{{}}',
             0, false, '{{}}', NULL);""",
)

# credential: encrypted at rest with the SAME master key the app will boot with
enc = psql_val(
    PROBE,
    f"""SELECT 'enc:v1:' || replace(encode(pgp_sym_encrypt('stub-key', '{MASTER_KEY}',
        'cipher-algo=aes256, compress-algo=0, s2k-mode=3'), 'base64'), chr(10), '');""",
)
psql(
    PROBE,
    f"""INSERT INTO provider_keys (account_id, provider, api_key, base_url, is_active)
        VALUES ('{ACCOUNT}', 'coreswift', '{enc}', NULL, true)
        ON CONFLICT (account_id, provider)
        DO UPDATE SET api_key = EXCLUDED.api_key, base_url = NULL, is_active = true;""",
)
# point the preset at the stub (the gate allows the platform preset; nothing else may be loopback)
psql(
    PROBE,
    f"UPDATE integration_provider_presets SET base_url = '{STUB_URL}' WHERE key = 'coreswift';",
)

LIST_ID = str(uuid.uuid4())


def set_switch(doc):
    psql(
        PROBE,
        f"""INSERT INTO tenant_settings (tenant_id, key, value)
            VALUES ('{ACCOUNT}', 'coreswift_sync', '{json.dumps(doc)}'::jsonb)
            ON CONFLICT (tenant_id, key) DO UPDATE SET value = EXCLUDED.value;""",
    )


def clear_switch():
    psql(PROBE, "DELETE FROM tenant_settings WHERE key = 'coreswift_sync';")


# ---------------------------------------------------------------------------
# boot the release binary on a scratch port
# ---------------------------------------------------------------------------
app_env = dict(os.environ)
app_env.update(
    {
        "DATABASE_URL": f"postgres://{PGUSER}:{PGPASS}@{PGHOST}:{PGPORT}/{PROBE}",
        "PORT": str(APP_PORT),
        "HOST": "127.0.0.1",
        "JWT_SECRET": "probe-jwt-secret",
        "AES_ENCRYPTION_KEY": "probe-aes-key-0123456789abcdef0123456789abcdef",
        "PROVIDER_KEY_ENC_SECRET": MASTER_KEY,
        "CORESWIFT_URL": STUB_URL,
        "INTERNAL_SYNC_KEY": "probe-internal-key",
        "DB_MIN_CONNECTIONS": "1",
        "DB_MAX_CONNECTIONS": "6",
        "ALLOWED_ORIGINS": "http://localhost",
    }
)
app_env.pop("MAILGUN_API_KEY", None)
app_env.pop("MAILGUN_DOMAIN", None)
app_env.pop("MAILGUN_API_URL", None)

proc = subprocess.Popen(
    [BIN],
    cwd=REPO,
    env=app_env,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
)

health = False
for _ in range(120):
    r = sh(f"curl -s -o /dev/null -w '%{{http_code}}' http://127.0.0.1:{APP_PORT}/api/v1/health")
    if r.stdout.strip() == "200":
        health = True
        break
    time.sleep(1)
if not health:
    die("app never answered /api/v1/health on the scratch port")


def entry(email, first="Alice"):
    r = sh(
        f"""curl -s -X POST http://127.0.0.1:{APP_PORT}/api/v1/entries \
            -H 'content-type: application/json' \
            -d '{{"contact":{{"first_name":"{first}","last_name":"Probe","email":"{email}","phone":null,"website":null,"business_name":"Acme"}},"campaign_slug":"{SLUG}","answers":{{}},"score":null}}'"""
    )
    return r.stdout


def contact_row(email):
    return psql_val(
        PROBE,
        f"SELECT id, COALESCE(coreswift_sync_status,''), COALESCE(coreswift_sync_detail,'') FROM contacts WHERE lower(email)=lower('{email}') ORDER BY created_at DESC LIMIT 1;",
    )


def wait_status(email, want, timeout=30):
    for _ in range(timeout * 2):
        out = contact_row(email)
        if want in out:
            return out
        time.sleep(0.5)
    return contact_row(email)


def stub_posts():
    with StubHub.lock:
        return [b for (p, b) in StubHub.bodies if p == "/api/external/contacts"]


results = []

# ---------------------------------------------------------------------------
# SCENARIO 1: ON
# ---------------------------------------------------------------------------
set_switch({"enabled": True, "list_id": LIST_ID, "tags": ["vip"]})
before = len(stub_posts())
entry("alice-on@acme.io")
got = wait_status("alice-on@acme.io", "pushed")
posts = stub_posts()
new = posts[before:]
ok_on = (
    "pushed" in got
    and len(new) == 1
    and new[0].get("list_id") == LIST_ID
    and any("Probe Giveaway" in t for t in new[0].get("tags", []))
)
results.append(("ON", ok_on, got, new[0] if new else None))
print(f"[ON] {'PASS' if ok_on else 'FAIL'} row={got} posts={len(new)} list_top={new[0].get('list_id') if new else None}")

# ---------------------------------------------------------------------------
# SCENARIO 2: OFF
# ---------------------------------------------------------------------------
clear_switch()
before = len(stub_posts())
entry("alice-off@acme.io", "Bella")
time.sleep(3)  # give any (wrong) push a chance to fire
posts = stub_posts()
off_row = contact_row("alice-off@acme.io")  # "id|status|detail"
status_col = off_row.split("|")[1].strip() if off_row else "?"
ok_off = (len(posts) == before) and status_col == ""
results.append(("OFF", ok_off, off_row or "(none)", None))
print(f"[OFF] {'PASS' if ok_off else 'FAIL'} row={off_row or '(none)'} posts_before={before} posts_after={len(posts)}")

# ---------------------------------------------------------------------------
# SCENARIO 3: 5xx then retry
# ---------------------------------------------------------------------------
set_switch({"enabled": True, "list_id": LIST_ID, "tags": []})
StubHub.mode = "503"
before = len(stub_posts())
d_before = StubHub.delivered
entry("alice-5xx@acme.io", "Carla")
got = wait_status("alice-5xx@acme.io", "failed")
qrow = psql_val(
    PROBE,
    "SELECT status, attempt, contact_id IS NOT NULL FROM coreswift_push_queue ORDER BY created_at DESC LIMIT 1;",
)
ok_fail = "failed" in got and "pending" in qrow
print(f"[5xx] capture row={got} queue={qrow}")

StubHub.mode = "200"
# the worker sweeps every 60s; wait up to 120s
swept = None
for _ in range(130):
    time.sleep(1)
    qrow2 = psql_val(
        PROBE,
        "SELECT status FROM coreswift_push_queue ORDER BY created_at DESC LIMIT 1;",
    )
    if "sent" in qrow2:
        swept = qrow2
        break
got2 = wait_status("alice-5xx@acme.io", "pushed", timeout=5)
delivered_new = StubHub.delivered - d_before
ok_retry = (
    swept is not None
    and "pushed" in got2
    and delivered_new == 1
)
results.append(("5xx-retry", ok_retry, f"{got2} queue={swept}", f"delivered={delivered_new}"))
print(f"[5xx-retry] {'PASS' if ok_retry else 'FAIL'} row={got2} queue={swept} delivered_new={delivered_new}")

# ---------------------------------------------------------------------------
# SCENARIO 4: the settings WRITER refuses enabled:true with no credential
# ---------------------------------------------------------------------------
import base64 as _b64
import hashlib as _hl
import hmac as _hmac


def _b64u(data):
    return _b64.urlsafe_b64encode(data).rstrip(b"=").decode()


def mint_jwt(sub, email, secret):
    h = _b64u(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
    now = int(time.time())
    p = _b64u(
        json.dumps(
            {"sub": sub, "email": email, "role": "company_admin", "iat": now, "exp": now + 3600}
        ).encode()
    )
    msg = f"{h}.{p}"
    sig = _b64u(_hmac.new(secret.encode(), msg.encode(), _hl.sha256).digest())
    return f"{msg}.{sig}"


psql(
    PROBE,
    f"UPDATE provider_keys SET is_active = false WHERE account_id = '{ACCOUNT}' AND provider = 'coreswift';",
)
tok = mint_jwt(ACCOUNT, ACCOUNT_EMAIL, "probe-jwt-secret")
r = sh(
    f"""curl -s -o /tmp/coreswift-refusal.json -w '%{{http_code}}' -X PUT http://127.0.0.1:{APP_PORT}/api/v1/settings \
        -H 'content-type: application/json' -H 'Authorization: Bearer {tok}' \
        -d '{{"settings":[{{"key":"coreswift_sync","value":{{"enabled":true,"list_id":"{LIST_ID}","tags":[]}}}}]}}'"""
)
code = r.stdout.strip()
body = open("/tmp/coreswift-refusal.json").read().strip()
REFUSAL = "Connect CoreSwift first"
ok_refusal = (code == "400") and (REFUSAL in body)
results.append(("writer-refusal", ok_refusal, f"http={code} body={body}", None))
print(f"[writer-refusal] {'PASS' if ok_refusal else 'FAIL'} http={code} body={body}")

# ---------------------------------------------------------------------------
# SCENARIO 5-8: a CoreSwift connection IS the lead-sync switch (default ON)
# ---------------------------------------------------------------------------
psql(
    PROBE,
    f"UPDATE provider_keys SET is_active = true WHERE account_id = '{ACCOUNT}' AND provider = 'coreswift';",
)
tok2 = mint_jwt(ACCOUNT, ACCOUNT_EMAIL, "probe-jwt-secret")


def save_connection():
    # Re-save the coreswift connection through the real POST route. This is the arm that must
    # default the sync switch ON; it also flips the stored key back to active.
    return sh(
        f"""curl -s -o /tmp/coreswift-save.json -w '%{{http_code}}' -X POST http://127.0.0.1:{APP_PORT}/api/v1/provider-keys \
            -H 'content-type: application/json' -H 'Authorization: Bearer {tok2}' \
            -d '{{"provider":"coreswift","api_key":"stub-key"}}'"""
    ).stdout.strip()


def switch_doc():
    v = psql_val(
        PROBE,
        f"SELECT value::text FROM tenant_settings WHERE tenant_id = '{ACCOUNT}' AND key = 'coreswift_sync';",
    )
    return json.loads(v) if v else None


# 5: no switch row -> save the connection -> enabled true
clear_switch()
code5 = save_connection()
doc = switch_doc()
ok_def_absent = code5 == "200" and isinstance(doc, dict) and doc.get("enabled") is True
results.append(("default-absent", ok_def_absent, f"http={code5} doc={doc}", None))
print(f"[default-absent] {'PASS' if ok_def_absent else 'FAIL'} http={code5} doc={doc}")

# 6: {"tags":[]} -> save -> {"tags":[], "enabled":true} (a stored field is preserved)
clear_switch()
set_switch({"tags": []})
save_connection()
doc = switch_doc()
ok_def_tags = (
    isinstance(doc, dict) and doc.get("enabled") is True and doc.get("tags") == []
)
results.append(("default-preserves-tags", ok_def_tags, f"doc={doc}", None))
print(f"[default-preserves-tags] {'PASS' if ok_def_tags else 'FAIL'} doc={doc}")

# 7: {"enabled":false} -> save -> stays false (a deliberate OFF is never reversed)
clear_switch()
set_switch({"enabled": False})
save_connection()
doc = switch_doc()
ok_off_kept = isinstance(doc, dict) and doc.get("enabled") is False
results.append(("default-off-kept", ok_off_kept, f"doc={doc}", None))
print(f"[default-off-kept] {'PASS' if ok_off_kept else 'FAIL'} doc={doc}")

# 8: one capture with the default ON -> pushed, contact carries its tag
clear_switch()
save_connection()  # defaults enabled=true
before = len(stub_posts())
entry("dana-default@acme.io", "Dana")
got = wait_status("dana-default@acme.io", "pushed")
posts = stub_posts()
new = posts[before:]
ok_default_capture = (
    "pushed" in got
    and len(new) == 1
    and any("Probe Giveaway" in t for t in new[0].get("tags", []))
)
results.append(("default-capture", ok_default_capture, got, new[0] if new else None))
print(f"[default-capture] {'PASS' if ok_default_capture else 'FAIL'} row={got} posts={len(new)}")

# ---------------------------------------------------------------------------
# teardown
# ---------------------------------------------------------------------------
proc.send_signal(signal.SIGTERM)
try:
    proc.wait(timeout=10)
except Exception:
    proc.kill()
subprocess.run(["dropdb", PROBE], env=psql_env("postgres"), capture_output=True, text=True, timeout=120)

print("=" * 60)
all_ok = all(r[1] for r in results)
for name, ok, row, body in results:
    print(f"RESULT {name}: {'PASS' if ok else 'FAIL'}  ({row})")
print(f"OVERALL: {'PASS' if all_ok else 'FAIL'}")
sys.exit(0 if all_ok else 1)
