#!/usr/bin/env python3
"""Verify IncentiveSwift's Zapier-style CoreSwift field mapping on a SCRATCH database with a STUB hub.

kanban t_274e14af. Never writes to the live database; never contacts the real hub.

Proves, with literal PASS/FAIL:
  1. The settings WRITE door accepts `mapping`, normalises it, and the status read returns it
     (round-trip), and it returns `sources` (the account's own answer fields).
  2. A PUT that OMITS `mapping` PRESERVES the stored rules (does not wipe them).
  3. The capture path folds the mapping into the hub payload: a `field:company_size` answer 999
     lands on the hub as `fields["Employee Count"] == "999"` (CoreSwift auto-creates the field),
     while a rule aimed at an occupied contact column (`company`) does NOT overwrite the value the
     capture already supplied.
"""
import base64 as _b64
import hashlib as _hl
import hmac as _hmac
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
MASTER_KEY = "cs-map-probe-master-key-0123456789abcdef"  # >=32 chars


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


# live DATABASE_URL (from the container env; URL-decoded), never printed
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
    env.update({"PGHOST": PGHOST, "PGPORT": str(PGPORT), "PGUSER": PGUSER,
                "PGPASSWORD": PGPASS, "PGDATABASE": db,
                # Bounded probe sessions (kanban t_6c93f4c9): a lock wait fails fast instead of
                # spinning for days, and no statement outlives the probe.
                "PGOPTIONS": "-c lock_timeout=15s -c statement_timeout=600s"})
    return env


def psql(db, sql):
    r = subprocess.run(["psql", "-X", "-q", "-v", "ON_ERROR_STOP=1", "-c", sql],
                       env=psql_env(db), capture_output=True, text=True, timeout=600)
    if r.returncode != 0:
        die(f"psql failed: {r.stderr.strip()}\nSQL: {sql}")
    return r.stdout


def psql_val(db, sql):
    r = subprocess.run(["psql", "-X", "-t", "-A", "-q", "-v", "ON_ERROR_STOP=1", "-c", sql],
                       env=psql_env(db), capture_output=True, text=True, timeout=600)
    if r.returncode != 0:
        die(f"psql_val failed: {r.stderr.strip()}\nSQL: {sql}")
    return r.stdout.strip()


PROBE = f"cs_map_probe_incentiveswift_{os.getpid()}"
STUB_PORT = free_port()
APP_PORT = free_port()
STUB_URL = f"http://127.0.0.1:{STUB_PORT}"


class StubHub(http.server.BaseHTTPRequestHandler):
    bodies = []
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
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"id":"stub-contact","ok":true}')

    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"lists":[{"id":"l1","name":"Probe List"}]}')

    def log_message(self, format, *args):
        pass


def stub_serve():
    http.server.HTTPServer(("127.0.0.1", STUB_PORT), StubHub).serve_forever()


threading.Thread(target=stub_serve, daemon=True).start()
time.sleep(0.4)

# scratch DB (schema + data from the live dump; a probe DB, never the live one)
subprocess.run(["createdb", PROBE], env=psql_env("postgres"), capture_output=True, text=True, timeout=120)
dump = subprocess.run(["pg_dump", "-x", "-O", LIVE_DB], env=psql_env(LIVE_DB), capture_output=True, timeout=900)
if dump.returncode != 0:
    die(f"pg_dump failed: {dump.stderr.decode()}")
load = subprocess.run(["psql", "-X", "-q", "-v", "ON_ERROR_STOP=1", "-d", PROBE],
                      env=psql_env(PROBE), input=dump.stdout, capture_output=True, timeout=900)
if load.returncode != 0:
    die(f"psql load failed: {load.stderr.decode()}")
psql(PROBE, "DELETE FROM admin_settings WHERE key = 'email';")

ACCOUNT = psql_val(PROBE, "SELECT id FROM accounts ORDER BY created_at LIMIT 1;")
if not ACCOUNT:
    die("no account row in the probe DB")
ACCOUNT_EMAIL = psql_val(PROBE, f"SELECT email FROM accounts WHERE id = '{ACCOUNT}';")

SLUG = f"probe-map-{os.getpid()}"
CAMPAIGN_ID = str(uuid.uuid4())
QID = str(uuid.uuid4())
psql(
    PROBE,
    f"""INSERT INTO campaigns
        (id, account_id, name, slug, type, status, config, tag_namespace,
         outcome_tags, delivery_method, delivery_config, loyalty_points_per_play,
         auto_enroll_loyalty, surface_config, iqs_funnel_id)
     VALUES ('{CAMPAIGN_ID}', '{ACCOUNT}', 'Probe Mapping {os.getpid()}', '{SLUG}',
             'score_reveal', 'active', '{{}}', 'probe', '{{}}', 'webhook', '{{}}',
             0, false, '{{}}', NULL);""",
)
# The `field:<key>` producer: a question whose crm_field names the answer key.
psql(
    PROBE,
    f"""INSERT INTO questions
        (id, campaign_id, question_key, question_text, question_type,
         sort_order, correct_answer, score_weight, options, crm_field, crm_field_type)
     VALUES ('{QID}', '{CAMPAIGN_ID}', 'company_size', 'Company size', 'text',
             1, NULL, 0, NULL, 'company_size', NULL);""",
)
# The operator's own entry-form fields (kanban t_36f7c34f): the NON-QUIZ answer producer.
# `company_size` shares its key with the quiz question above so the SAME mapping rule is what the
# generic entry form must fill; `favorite_color` has no quiz question, so it proves the new source
# union surfaces `campaign_custom_fields.field_key` (not just quiz/IQS crm_field).
psql(
    PROBE,
    f"""INSERT INTO campaign_custom_fields
        (id, campaign_id, field_key, field_label, field_type, sort_order, required)
     VALUES
        ('{str(uuid.uuid4())}', '{CAMPAIGN_ID}', 'company_size', 'Company size', 'text', 1, false),
        ('{str(uuid.uuid4())}', '{CAMPAIGN_ID}', 'favorite_color', 'Favorite color', 'text', 2, false);""",
)

# credential: encrypted at rest with the SAME master key the app boots with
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
psql(PROBE, f"UPDATE integration_provider_presets SET base_url = '{STUB_URL}' WHERE key = 'coreswift';")

LIST_ID = str(uuid.uuid4())

# boot the release binary on a scratch port
app_env = dict(os.environ)
app_env.update({
    "DATABASE_URL": f"postgres://{PGUSER}:{PGPASS}@{PGHOST}:{PGPORT}/{PROBE}",
    "PORT": str(APP_PORT), "HOST": "127.0.0.1",
    "JWT_SECRET": "probe-jwt-secret",
    "AES_ENCRYPTION_KEY": "probe-aes-key-0123456789abcdef0123456789abcdef",
    "PROVIDER_KEY_ENC_SECRET": MASTER_KEY,
    "CORESWIFT_URL": STUB_URL,
    "INTERNAL_SYNC_KEY": "probe-internal-key",
    "DB_MIN_CONNECTIONS": "1", "DB_MAX_CONNECTIONS": "6",
    "ALLOWED_ORIGINS": "http://localhost",
})
for k in ("MAILGUN_API_KEY", "MAILGUN_DOMAIN", "MAILGUN_API_URL"):
    app_env.pop(k, None)

proc = subprocess.Popen([BIN], cwd=REPO, env=app_env,
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
health = False
for _ in range(120):
    r = sh(f"curl -s -o /dev/null -w '%{{http_code}}' http://127.0.0.1:{APP_PORT}/api/v1/health")
    if r.stdout.strip() == "200":
        health = True
        break
    time.sleep(1)
if not health:
    die("app never answered /api/v1/health on the scratch port")


def _b64u(data):
    return _b64.urlsafe_b64encode(data).rstrip(b"=").decode()


def mint_jwt(sub, email, secret):
    h = _b64u(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
    now = int(time.time())
    p = _b64u(json.dumps({"sub": sub, "email": email, "role": "company_admin",
                          "iat": now, "exp": now + 3600}).encode())
    msg = f"{h}.{p}"
    sig = _b64u(_hmac.new(secret.encode(), msg.encode(), _hl.sha256).digest())
    return f"{msg}.{sig}"


TOK = mint_jwt(ACCOUNT, ACCOUNT_EMAIL, "probe-jwt-secret")
API = f"http://127.0.0.1:{APP_PORT}/api/v1"


def put_settings(value):
    r = sh(f"""curl -s -o /tmp/is-map-put.json -w '%{{http_code}}' -X PUT {API}/settings \
        -H 'content-type: application/json' -H 'Authorization: Bearer {TOK}' \
        -d '{json.dumps({"settings": [{"key": "coreswift_sync", "value": value}]})}'""")
    code = r.stdout.strip()
    body = open("/tmp/is-map-put.json").read().strip()
    return code, body


def get_status():
    r = sh(f"""curl -s -o /tmp/is-map-status.json -w '%{{http_code}}' {API}/integrations/coreswift/status \
        -H 'Authorization: Bearer {TOK}'""")
    code = r.stdout.strip()
    try:
        body = json.loads(open("/tmp/is-map-status.json").read() or "{}")
    except Exception:
        body = {}
    return code, body


def stub_posts():
    with StubHub.lock:
        return [b for (p, b) in StubHub.bodies if p == "/api/external/contacts"]


results = []

# ── 1. write door round-trips the mapping + status returns it and the sources ──
RULES = [
    {"from": "field:company_size", "to": "Employee Count"},
    {"from": "field:company_size", "to": "company"},
]
code, _ = put_settings({"enabled": True, "list_id": LIST_ID, "tags": [], "mapping": RULES})
scode, st = get_status()
sync = (st or {}).get("sync") or {}
got_rules = sorted([(r.get("from"), r.get("to")) for r in (sync.get("mapping") or [])])
want_rules = sorted([(r["from"], r["to"]) for r in RULES])
ok_roundtrip = (code == "200" and scode == "200" and got_rules == want_rules)
results.append(("roundtrip", ok_roundtrip, f"put={code} status={scode} mapping={got_rules}"))
print(f"[roundtrip] {'PASS' if ok_roundtrip else 'FAIL'} put={code} status={scode} mapping={got_rules}")
srcs = (st or {}).get("sources", [])
ok_sources = ("company_size" in srcs and "favorite_color" in srcs)
results.append(("sources", ok_sources, f"sources={srcs}"))
print(f"[sources] {'PASS' if ok_sources else 'FAIL'} sources={srcs}")

# ── 2. a PUT that omits `mapping` PRESERVES the stored rules ──
code2, _ = put_settings({"enabled": True, "list_id": LIST_ID, "tags": []})
scode2, st2 = get_status()
sync2 = (st2 or {}).get("sync") or {}
got2 = sorted([(r.get("from"), r.get("to")) for r in (sync2.get("mapping") or [])])
ok_preserve = (code2 == "200" and got2 == want_rules)
results.append(("preserve-on-omit", ok_preserve, f"put={code2} mapping={got2}"))
print(f"[preserve-on-omit] {'PASS' if ok_preserve else 'FAIL'} put={code2} mapping={got2}")

# ── 3. the capture folds the mapping into the hub payload ──
before = len(stub_posts())
email = f"mapping-probe-{os.getpid()}@acme.io"
quiz = {
    "contact": {"first_name": "Alice", "last_name": "Probe", "email": email,
                "phone": None, "company": "Acme Captured"},
    "answers": [{"question_id": QID, "value": "999"}],
}
r = sh(f"""curl -s -o /tmp/is-map-quiz.json -w '%{{http_code}}' -X POST {API}/quiz/{CAMPAIGN_ID}/submit \
    -H 'content-type: application/json' -d '{json.dumps(quiz)}'""")
qcode = r.stdout.strip()
qbody = open("/tmp/is-map-quiz.json").read().strip()

# wait for the fire-and-forget push to land on the stub
for _ in range(40):
    posts = stub_posts()
    if len(posts) > before:
        break
    time.sleep(0.5)
posts = stub_posts()
new = posts[before:]
if new:
    body = new[-1]
    emp = (body.get("fields") or {}).get("Employee Count")
    company = body.get("company")
    company_size = (body.get("fields") or {}).get("company_size")
    ok_push = (qcode == "200" and emp == "999" and company == "Acme Captured"
               and company_size == "999")
    results.append(("hub-mapping", ok_push,
                    f"quiz={qcode} EmployeeCount={emp} company={company} company_size={company_size}"))
    print(f"[hub-mapping] {'PASS' if ok_push else 'FAIL'} quiz={qcode} "
          f"EmployeeCount={emp} company={company} company_size={company_size}")
else:
    results.append(("hub-mapping", False, f"quiz={qcode} body={qbody} — no hub POST"))
    print(f"[hub-mapping] FAIL quiz={qcode} body={qbody} — no hub POST")

# ── 4. a NON-QUIZ entry-form capture folds the entry's `_custom` answers into the push ──
# The generic `/entries` door carries the operator's own `campaign_custom_fields.field_key` answers
# under `answers._custom`; `field:<key>` must read them exactly like a quiz question's crm_field
# (kanban t_36f7c34f). The same rule `field:company_size → Employee Count` is what this capture fills.
before2 = len(stub_posts())
email2 = f"entryform-probe-{os.getpid()}@acme.io"
entry = {
    "contact": {"first_name": "Bob", "last_name": "Probe", "email": email2},
    "campaign_slug": SLUG,
    "answers": {"_custom": {"company_size": "999"}},
}
r = sh(f"""curl -s -o /tmp/is-map-entry.json -w '%{{http_code}}' -X POST {API}/entries \
    -H 'content-type: application/json' -d '{json.dumps(entry)}'""")
ecode = r.stdout.strip()
ebody = open("/tmp/is-map-entry.json").read().strip()

for _ in range(40):
    posts = stub_posts()
    if len(posts) > before2:
        break
    time.sleep(0.5)
posts = stub_posts()
new2 = posts[before2:]
if new2:
    body2 = new2[-1]
    emp2 = (body2.get("fields") or {}).get("Employee Count")
    company_size2 = (body2.get("fields") or {}).get("company_size")
    ok_entry = (ecode == "200" and emp2 == "999" and company_size2 == "999")
    results.append(("entry-form-mapping", ok_entry,
                    f"entries={ecode} EmployeeCount={emp2} company_size={company_size2}"))
    print(f"[entry-form-mapping] {'PASS' if ok_entry else 'FAIL'} entries={ecode} "
          f"EmployeeCount={emp2} company_size={company_size2}")
else:
    results.append(("entry-form-mapping", False, f"entries={ecode} body={ebody} — no hub POST"))
    print(f"[entry-form-mapping] FAIL entries={ecode} body={ebody} — no hub POST")

# ── teardown ──
proc.terminate()
try:
    proc.wait(timeout=10)
except Exception:
    proc.kill()
subprocess.run(["dropdb", PROBE], env=psql_env("postgres"), capture_output=True, text=True, timeout=120)

fails = [n for (n, ok, _) in results if not ok]
print("")
if fails:
    print(f"RESULT: FAIL ({len(fails)}): {', '.join(fails)}")
    sys.exit(1)
print("RESULT: PASS — the field mapping round-trips, preserves on omit, lands on the hub, and a non-quiz entry-form capture fills `field:<key>`")
