#!/usr/bin/env python3
"""Convert a RetroAchievements patch.json into a linkSlot game definition.

Phase 2 uses rcheevos for condition evaluation, so this is a container
conversion only: MemAddr strings are copied byte-for-byte, ids are prefixed
with ``ra:``, and the ROM's own SHA-256 becomes the local game identity.

Example (run from the card root, or pass --out):

    python tools/ra_import.py \\
        --rom "Games/FC/Contra (USA).nes" \\
        --patch contra-patch.json \\
        --platform FC

The output is ``linkSlot/Achievements/defs/FC/<stem>.json``. The translated
FC test ROM is NOT recognized by RA (different hash); generate a definition
for the exact dump the patch belongs to.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

FLAG_OFFICIAL = 3
CONSOLE_FC = 7
PSEUDO_TITLES = (
    "warning: unknown emulator",
    "unsupported game version",
)


def ra_hash(data: bytes, platform: str) -> str:
    """rcheevos hash for the supported cartridge formats.

    FC strips the 16-byte iNES header (FDS keeps the whole image); SFC
    strips a 512-byte copier header when the size says it has one;
    GB/GBC/GBA hash the whole ROM. MD is rejected until its header rules
    are checked against rcheevos.
    """
    platform = platform.upper()
    if platform == "FC":
        if data[:4] == b"NES\x1a":
            data = data[16:]
        return hashlib.md5(data).hexdigest()
    if platform == "SFC":
        if len(data) % 1024 == 512:
            data = data[512:]
        return hashlib.md5(data).hexdigest()
    if platform in ("GB", "GBC", "GBA"):
        return hashlib.md5(data).hexdigest()
    raise SystemExit(f"暂不支持 {platform} 的 RA hash；先支持 FC/SFC/GB/GBC/GBA")


def parse_patch(raw: dict) -> tuple[int, int, str, list[dict]]:
    """Accept both a direct PatchData object and the dorequest envelope."""
    patch = raw.get("PatchData") if isinstance(raw.get("PatchData"), dict) else raw
    try:
        game_id = int(patch["ID"])
        console_id = int(patch["ConsoleID"])
        title = str(patch.get("Title") or "").strip()
        achievements = patch["Achievements"]
    except (KeyError, TypeError, ValueError) as error:
        raise SystemExit(f"patch.json 缺少字段：{error}") from error
    if not isinstance(achievements, list):
        raise SystemExit("patch.json 的 Achievements 不是数组")
    return game_id, console_id, title, achievements


def convert(
    *,
    rom: Path,
    patch: dict,
    platform: str,
    out: Path | None,
) -> dict:
    data = rom.read_bytes()
    sha256 = hashlib.sha256(data).hexdigest()
    ra_hash_value = ra_hash(data, platform)
    game_id, console_id, title, achievements = parse_patch(patch)

    if platform.upper() == "FC" and console_id != CONSOLE_FC:
        print(
            f"警告：patch 的 ConsoleID={console_id}，不是 FC 的 {CONSOLE_FC}",
            file=sys.stderr,
        )

    converted = []
    seen = set()
    for achievement in achievements:
        if not isinstance(achievement, dict):
            continue
        try:
            ach_id = int(achievement.get("ID", 0))
            flags = int(achievement.get("Flags", 0))
            condition = str(achievement.get("MemAddr") or "").strip()
        except (TypeError, ValueError):
            continue
        if ach_id <= 0 or flags != FLAG_OFFICIAL or not condition:
            continue
        name = str(achievement.get("Title") or "").strip()
        if name.lower().startswith(PSEUDO_TITLES):
            continue
        local_id = f"ra:{ach_id}"
        if local_id in seen:
            continue
        seen.add(local_id)
        converted.append(
            {
                "id": local_id,
                "title": name or local_id,
                "description": str(achievement.get("Description") or "").strip(),
                "points": max(0, int(achievement.get("Points", 0) or 0)),
                "engine": "rcheevos",
                "condition": condition,
            }
        )

    if not converted:
        raise SystemExit("没有可转换的官方成就（Flags != 3 或条件为空）")

    definition = {
        "schema": 1,
        "game": {
            "platform": platform.upper(),
            "sha256": sha256,
            "ra_hash": ra_hash_value,
            "ra_game_id": game_id,
            "console_id": console_id,
            "title": title or rom.stem,
        },
        "source": {
            "kind": "retroachievements",
            "game_id": game_id,
            "note": "条件串原样来自 RetroAchievements；仅供用户本地使用。",
        },
        "achievements": converted,
    }

    target = out or Path("linkSlot") / "Achievements" / "defs" / platform.upper() / f"{rom.stem}.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(
        json.dumps(definition, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"RA game id : {game_id} ({title or 'untitled'})")
    print(f"RA hash    : {ra_hash_value or '-'}")
    print(f"sha256     : {sha256}")
    print(f"achievements: {len(converted)}")
    print(f"written    : {target}")
    return definition


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rom", required=True, type=Path, help="要生成定义的 ROM")
    parser.add_argument("--patch", required=True, type=Path, help="RA 的 patch.json")
    parser.add_argument("--platform", default="FC", help="平台（默认 FC）")
    parser.add_argument("--out", type=Path, help="输出 JSON 路径；默认写到卡目录下")
    args = parser.parse_args(argv)
    if not args.rom.is_file():
        parser.error(f"ROM 不存在：{args.rom}")
    if not args.patch.is_file():
        parser.error(f"patch 不存在：{args.patch}")
    raw = json.loads(args.patch.read_text(encoding="utf-8"))
    convert(rom=args.rom, patch=raw, platform=args.platform, out=args.out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
