#!/usr/bin/env python3
"""Fill `sha256` into the arcade link whitelist from a local ROM tree.

Usage:
    python3 build/arcade_link_hashes.py --rom-dir <dir> [--rom-dir <dir> ...]

Entries whose `<set>.zip` is not found keep no `sha256` (name-only legacy
behaviour).  The hash is the SHA-256 of the whole ROM file, the same digest the
link handshake uses, so a set that carries one is only linkable when the file
on the card is byte-identical to the measured one.
"""
import argparse
import hashlib
import json
from pathlib import Path

WHITELIST = Path("packs/arcade-neogeo/arcade-link.json")


def index_roms(dirs):
    found = {}
    for root in dirs:
        root = Path(root)
        if not root.is_dir():
            raise SystemExit(f"not a directory: {root}")
        for path in sorted(root.rglob("*.zip")):
            found.setdefault(path.stem, path)
    return found


def sha256_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rom-dir", action="append", required=True)
    parser.add_argument("--json", default=str(WHITELIST))
    args = parser.parse_args()

    roms = index_roms(args.rom_dir)
    data = json.loads(Path(args.json).read_text(encoding="utf-8"))
    hashed = 0
    missing = []
    for entry in data["sets"]:
        stem = entry["set"]
        path = roms.get(stem)
        if path is None:
            missing.append(stem)
            continue
        entry["sha256"] = sha256_file(path)
        hashed += 1

    Path(args.json).write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    print(f"hashed {hashed}/{len(data['sets'])} sets")
    if missing:
        print(f"no ROM for {len(missing)} sets: {' '.join(missing)}")


if __name__ == "__main__":
    main()
