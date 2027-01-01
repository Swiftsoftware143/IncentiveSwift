#!/usr/bin/env python3
"""Build IncentiveSwift's published API reference (www-app/api-docs.json + api-docs.html).

Why a wrapper: the fleet generator (/opt/swift/scripts/api-docs-build.py, owned by the Builds
lane) parses this app's router and writes a spec + self-contained HTML page. It publishes routes
only — it has no place for the hand-written reference that a caller needs beside the route list:
the consent section (synthetic examples, decision/error codes, idempotency, rate limits, webhook
signature/replay, versioning notes) and the cross-link to the consent service's own reference.

So this app keeps its own source of truth for those sections in docs/api-reference-extras.json and
this script merges it over the generated spec:

  1. run the fleet generator into a temp dir (routes parsed from src/, never hand-listed);
  2. retag + describe every /api/v1/consent operation from the extras file (role gate, upstream
     path, rate class) and fail loudly if the router and the extras disagree in either direction;
  3. attach the reference sections as the vendor extension `x-api-reference` on the spec;
  4. splice the same sections, pre-rendered as static HTML, into the generated page (no second
     template, no CDN, no JS needed to read them);
  5. write www-app/api-docs.json + www-app/api-docs.html and print the before/after counts.

Usage:  python3 scripts/build-api-docs.py [--check]
  --check  build into a temp dir and compare against the committed files; exit 1 on drift.
"""
from __future__ import annotations

import argparse
import html
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

APP_DIR = Path(__file__).resolve().parent.parent
GENERATOR = Path("/opt/swift/scripts/api-docs-build.py")
EXTRAS_PATH = APP_DIR / "docs" / "api-reference-extras.json"
OUT_JSON = APP_DIR / "www-app" / "api-docs.json"
OUT_HTML = APP_DIR / "www-app" / "api-docs.html"
VERBS = ("get", "post", "put", "patch", "delete")
METHOD_ORDER = {v: i for i, v in enumerate(VERBS)}


def esc(text: object) -> str:
    # Write the @ of an address as &#64; so Cloudflare's Email Obfuscation leaves the text alone
    # (it rewrites a literal address into a [email protected] script link — fleet rule, skill
    # served-page-literal-address-fix). It renders byte-for-byte as the same character.
    return html.escape(str(text), quote=True).replace("@", "&#64;")


def render_block(block: dict, extras: dict) -> str:
    kind = block.get("kind")
    if kind == "p":
        return f"<p>{esc(block['text'])}</p>"
    if kind == "list":
        items = "".join(f"<li>{esc(i)}</li>" for i in block["items"])
        return f"<ul>{items}</ul>"
    if kind == "table":
        head = "".join(f"<th>{esc(c)}</th>" for c in block["columns"])
        if block.get("rows_from_operations"):
            rows = operations_table_rows(extras)
        else:
            rows = block["rows"]
        body = "".join("<tr>" + "".join(f"<td>{esc(c)}</td>" for c in row) + "</tr>" for row in rows)
        return f"<div class='tbl'><table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>"
    if kind == "code":
        parts = [f"<h4>{esc(block['label'])}</h4>"]
        req = block.get("request")
        if req:
            lines = [f"{req['method']} {req['path']}"]
            for k, v in (req.get("headers") or {}).items():
                lines.append(f"{k}: {v}")
            if "body" in req:
                lines.append("")
                lines.append(json.dumps(req["body"], indent=2))
            parts.append("<pre>" + esc("\n".join(lines)) + "</pre>")
        resp = block.get("response")
        if resp:
            label = f"RESPONSE {resp['status']}"
            parts.append(f"<div class='hint'>{esc(label)}</div>")
            parts.append("<pre>" + esc(json.dumps(resp["body"], indent=2)) + "</pre>")
        if block.get("note"):
            parts.append(f"<p class='hint'>{esc(block['note'])}</p>")
        return "".join(parts)
    raise SystemExit(f"unknown block kind in extras: {kind!r}")


def operations_table_rows(extras: dict) -> list[list[str]]:
    rows = []
    for key in sorted(extras["consent_operations"], key=lambda k: (k.split(" ", 1)[1], METHOD_ORDER.get(k.split(" ", 1)[0].lower(), 9))):
        method, path = key.split(" ", 1)
        meta = extras["consent_operations"][key]
        rows.append([method, path, meta["role"], meta["summary"]])
    return rows


def render_reference_html(extras: dict) -> str:
    out = ['<h2 style="margin:24px 0 4px">API reference notes</h2>']
    out.append(
        "<p class='hint'>Plain-language notes that sit beside the route list: how the consent "
        "calls behave, what every code means, retry rules, limits, webhook signatures and "
        "versioning. Every example is synthetic.</p>"
    )
    for section in extras["sections"]:
        out.append(f"<h3 id='ref-{esc(section['id'])}' style='margin-top:26px'>{esc(section['title'])}</h3>")
        for block in section["blocks"]:
            out.append(render_block(block, extras))
    return "\n".join(out)


def render_nav_html(extras: dict) -> str:
    links = "".join(
        f"<a href='#ref-{esc(s['id'])}'><span class='verb' style='background:#475569'>REF</span>"
        f"<span>{esc(s['title'])}</span></a>"
        for s in extras["sections"]
    )
    return f"<h4>Reference notes</h4>{links}<h4>Endpoints</h4>"


EXTRA_CSS = """
#reference .tbl{overflow:auto;margin:10px 0}
#reference table{border-collapse:collapse;width:100%;font-size:13px}
#reference th,#reference td{border:1px solid var(--line);padding:6px 8px;text-align:left;vertical-align:top}
#reference th{background:var(--panel)}
#reference pre{margin:6px 0 10px;max-height:none}
#reference li{margin:4px 0}
"""


def build() -> tuple[dict, str, dict]:
    if not GENERATOR.exists():
        raise SystemExit(f"fleet generator not found: {GENERATOR}")
    extras = json.loads(EXTRAS_PATH.read_text())

    # 1. routes from the router, by the fleet generator
    tmp = Path(tempfile.mkdtemp(prefix="inc-api-docs-"))
    try:
        proc = subprocess.run(
            [sys.executable, str(GENERATOR), "IncentiveSwift", "--router-dir", "src", "--root", str(tmp)],
            cwd=APP_DIR, capture_output=True, text=True,
        )
        if proc.returncode != 0:
            raise SystemExit(f"generator failed ({proc.returncode}):\n{proc.stdout}\n{proc.stderr}")
        spec = json.loads((tmp / "api-docs.json").read_text())
        page = (tmp / "api-docs.html").read_text()
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    prefix = extras["consent_prefix"]
    tag = extras["consent_tag"]

    # 2. consent operations: tag + describe, and refuse to publish a half-described door
    seen = set()
    for path, methods in spec["paths"].items():
        for verb, op in methods.items():
            if verb not in VERBS or not path.startswith(prefix + "/"):
                continue
            key = f"{verb.upper()} {path}"
            seen.add(key)
            meta = extras["consent_operations"].get(key)
            if meta is None:
                raise SystemExit(f"consent operation {key} is in the router but has no entry in {EXTRAS_PATH.name}")
            op["tags"] = [tag]
            op["summary"] = meta["summary"]
            op["description"] = meta["description"]
            op["x-consent-role"] = meta["role"]
            op["x-consent-rate-class"] = meta["rate_class"]
            if meta["upstream"]:
                op["x-consent-upstream"] = meta["upstream"]
    declared = set(extras["consent_operations"])
    missing = sorted(declared - seen)
    if missing:
        raise SystemExit(f"{EXTRAS_PATH.name} documents consent operations the router does not register: {missing}")

    # 3. sections as a vendor extension + the info pointer
    spec["info"]["description"] = spec["info"]["description"].rstrip() + extras["info_description_suffix"]
    spec["x-api-reference"] = {
        "source": "docs/api-reference-extras.json",
        "generator": "/opt/swift/scripts/api-docs-build.py",
        "consent_service_reference": "https://consent.mcontrol.fyi/api.html",
        "sections": extras["sections"],
    }

    # 4. splice the pre-rendered sections into the generated page
    ops_marker = '  <section id="ops"></section>'
    nav_marker = '<nav><input id="q" placeholder="Filter endpoints…"><div id="navlist"></div></nav>'
    head_marker = "</style></head><body>"
    for m in (ops_marker, nav_marker, head_marker):
        if m not in page:
            raise SystemExit(f"generated page is missing the splice marker {m!r} — generator output changed")
    ref_html = render_reference_html(extras)
    page = page.replace(
        ops_marker,
        '  <div>\n    <section id="reference">\n' + ref_html + '\n    </section>\n  <section id="ops"></section>\n  </div>',
        1,
    )
    page = page.replace(
        nav_marker,
        "<nav><input id=\"q\" placeholder=\"Filter endpoints…\">" + render_nav_html(extras) + '<div id="navlist"></div></nav>',
        1,
    )
    page = page.replace(head_marker, EXTRA_CSS + head_marker, 1)

    counts = {
        "paths": len(spec["paths"]),
        "operations": sum(1 for m in spec["paths"].values() for v in m if v in VERBS),
        "consent_paths": len([p for p in spec["paths"] if p.startswith(prefix + "/")]),
        "consent_operations": len(seen),
        "reference_sections": len(extras["sections"]),
    }
    return spec, page, counts


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--check", action="store_true", help="compare against the committed files, write nothing")
    args = ap.parse_args()

    spec, page, counts = build()
    spec_text = json.dumps(spec, ensure_ascii=False, indent=2) + "\n"
    if args.check:
        drift = []
        if not OUT_JSON.exists() or OUT_JSON.read_text() != spec_text:
            drift.append(str(OUT_JSON))
        if not OUT_HTML.exists() or OUT_HTML.read_text() != page:
            drift.append(str(OUT_HTML))
        if drift:
            print("DRIFT: " + ", ".join(drift))
            return 1
        print(f"clean: {counts}")
        return 0

    OUT_JSON.write_text(spec_text)
    OUT_HTML.write_text(page)
    print(f"wrote {OUT_JSON.relative_to(APP_DIR)} and {OUT_HTML.relative_to(APP_DIR)}: {counts}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
