#!/usr/bin/env python3
"""Regenerate the route list part of doc/web-route-inventory.md from the
actual `/api/**` ROUTES table in linkslot-web.  Read-only helper; prints the
markdown rows so a missed route cannot silently bypass classification."""
from __future__ import annotations
import re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "crates/linkslot-web/src/web/api.rs"

def main() -> int:
    src = SRC.read_text(encoding="utf-8")
    m = re.search(r"pub const ROUTES: &\[Route\] = &\[(.*?)\n\];", src, re.S)
    if not m:
        print("ROUTES table not found", file=sys.stderr)
        return 1
    routes = re.findall(r'route!\(\s*(\w+),\s*"([^"]+)",\s*([^)]+)\)', m.group(1))
    print(f"routes={len(routes)}")
    for method, path, handler in routes:
        print(f"| {method} | `{path}` | `{handler.strip()}` |")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
