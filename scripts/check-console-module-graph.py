#!/usr/bin/env python3
"""check-console-module-graph.py — the admin console's ES module graph must give each module ONE URL.

Why (kanban t_2af593d1, measured 2026-12-17): app.js appended a cache-bust query to every dynamic
import (`import('./modules/dashboard.js?v=...')`) while the sibling imports inside those modules
(`import './accounts.js'`) stayed plain. The browser treats the two URLs as two modules, so accounts.js,
campaigns.js, plans.js, ops.js and impersonation.js were evaluated TWICE and registered their nav ids
twice: `[console] DUPLICATE NAV ID(S): campaigns, my-plan, plans, plan-tiers, tags, leads, contacts,
reviews, calendar, call-logs, deals, impersonation, ops` — the console failed its own boot check.

The check WALKS THE GRAPH THE BROWSER LOADS: starts at the module script index.html points at, follows
every static import and every string-literal `import('…')`, and requires:
  1. no reachable specifier carries a query string or fragment — a versioned URL is a second module
     instance, not a cache-bust;
  2. every module source file is reached under exactly one spelling — the readable `.js` and its
     `.min.js` twin are the SAME feature, so a graph that reaches both evaluates it twice.

Static and millisecond-fast (no browser); the browser-side boot assertion in core.js remains the
runtime backstop. Generated `.min.js` twins that nothing imports are NOT judged.

Usage: scripts/check-console-module-graph.py [console-dir]
Exit:  0 clean | 1 the graph would duplicate a module instance
"""
import os
import re
import sys

IMPORT_RE = re.compile(
    r"""(?:\bfrom\s*|\bimport\s*\(\s*|\bimport\s+)(['"])(\.\.?/[^'"]*)\1"""
)
ENTRY_RE = re.compile(r"""<script[^>]+type=["']module["'][^>]+src=["']([^"']+)["']""")


def _src_of(path):
    """The feature a built twin belongs to (x.min.js -> x.js)."""
    return path[:-7] + ".js" if path.endswith(".min.js") else path


def _entry_script(console_dir):
    index = os.path.join(os.path.dirname(console_dir), "index.html")
    if os.path.isfile(index):
        m = ENTRY_RE.search(open(index, encoding="utf-8", errors="replace").read())
        if m:
            src = m.group(1).split("?", 1)[0]
            rel = src.replace("/admin/console/", "")
            cand = os.path.join(console_dir, rel.lstrip("/"))
            if os.path.isfile(cand):
                return cand
    cand = os.path.join(console_dir, "app.min.js")
    return cand if os.path.isfile(cand) else os.path.join(console_dir, "app.js")


def scan(console_dir):
    entry = _entry_script(console_dir)
    if not os.path.isfile(entry):
        return ["entry module not found (looked for index.html's module script and app(.min).js)"]
    problems = []
    seen_urls = set()
    canonical = {}   # canonical source file -> set of spellings reaching it
    stack = [entry]
    while stack:
        path = stack.pop()
        real = os.path.realpath(path)
        if real in seen_urls:
            continue
        seen_urls.add(real)
        rel = os.path.relpath(path, console_dir)
        canonical.setdefault(_src_of(rel), set()).add(rel)
        text = open(path, encoding="utf-8", errors="replace").read()
        # A dynamic import whose specifier is BUILT (concatenation, template interpolation, or a
        # query/fragment string) is how the 2026-12-17 duplicate happened: app.js imported
        # `m + CACHE_BUST` and the sibling imports stayed plain. A literal specifier is always safe.
        if re.search(r"""\bimport\s*\([^)]*\+""", text) or \
           re.search(r"""\bimport\s*\(\s*[^)]*['"`][^'"`]*[?#]""", text):
            problems.append("%s: computed dynamic import specifier — a versioned URL makes a second "
                            "module instance (keep the specifier a plain literal)" % rel)
        for _q, spec in IMPORT_RE.findall(text):
            if "?" in spec or "#" in spec:
                problems.append("%s: specifier carries a query/fragment: %s" % (rel, spec))
                continue
            target = os.path.normpath(os.path.join(os.path.dirname(path), spec))
            if os.path.isfile(target):
                stack.append(target)
    for canon, spellings in sorted(canonical.items()):
        if len(spellings) > 1:
            problems.append("%s: reached under %d URLs (%s)" %
                            (canon, len(spellings), ", ".join(sorted(spellings))))
    return problems


def main():
    root = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "www-admin", "console")
    problems = scan(root)
    if problems:
        print("FAIL console module graph would duplicate a module instance (%s):" % root)
        for p in problems:
            print("  " + p)
        return 1
    print("OK console module graph: one canonical URL per module (%s)" % root)
    return 0


if __name__ == "__main__":
    sys.exit(main())
