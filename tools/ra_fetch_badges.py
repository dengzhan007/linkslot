#!/usr/bin/env python3
"""Download RetroAchievements badge PNGs for a game metadata file.

Input is the API v1 response used by tools/ra_import.py (or a saved
``API_GetGameExtended.php`` result). Badges are public media and are saved as
``<achievement id>.png`` so the Web server can serve them locally.

Example:

    python tools/ra_fetch_badges.py \
        --api tmp/contra-1447.api.json \
        --platform FC \
        --out tmp/badges/FC
"""

from __future__ import annotations

import argparse
import json
import urllib.request
from pathlib import Path

BADGE_BASE = "https://media.retroachievements.org/Badge"


def achievement_rows(api: dict) -> list[dict]:
    rows = api.get("Achievements") or []
    if isinstance(rows, dict):
        return list(rows.values())
    return rows


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--api", required=True, type=Path, help="RA API v1 JSON")
    parser.add_argument("--platform", default="FC", help="output platform directory")
    parser.add_argument(
        "--sha256",
        help="local ROM sha256; badges are stored under <platform>/<sha256>/",
    )
    parser.add_argument(
        "--definition",
        type=Path,
        help="optional local definition; reads game.sha256 when --sha256 is absent",
    )
    parser.add_argument(
        "--out",
        type=Path,
        help="output directory (default tmp/badges/<platform>/<sha256>)",
    )
    args = parser.parse_args()
    api = json.loads(args.api.read_text(encoding="utf-8"))
    sha256 = (args.sha256 or "").strip().lower()
    if not sha256 and args.definition:
        definition = json.loads(args.definition.read_text(encoding="utf-8"))
        sha256 = str(
            (definition.get("game") or {}).get("sha256") or ""
        ).strip().lower()
    if len(sha256) != 64 or any(character not in "0123456789abcdef" for character in sha256):
        raise SystemExit("需要 64 位 ROM sha256（或用 --definition 提供定义文件）")
    target = args.out or Path("tmp") / "badges" / args.platform.upper() / sha256
    target.mkdir(parents=True, exist_ok=True)

    downloaded = 0
    skipped = 0
    for achievement in achievement_rows(api):
        badge = str(achievement.get("BadgeName") or "").strip()
        try:
            ach_id = int(achievement.get("ID"))
        except (TypeError, ValueError):
            continue
        if not badge:
            continue
        path = target / f"{ach_id}.png"
        if path.is_file() and path.stat().st_size > 0:
            skipped += 1
            continue
        url = f"{BADGE_BASE}/{badge}.png"
        request = urllib.request.Request(
            url,
            headers={
                "User-Agent": "linkSlot-badge-fetch/1.0",
                "Accept": "image/png",
            },
        )
        with urllib.request.urlopen(request, timeout=30) as response:
            data = response.read()
        path.write_bytes(data)
        downloaded += 1
    print(f"downloaded {downloaded}, skipped {skipped}, dir {target}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
