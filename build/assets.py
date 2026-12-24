#!/usr/bin/env python3
"""Assemble and verify card-backed assets used by the H700 device build.

    python3 build/assets.py install --root . --out artifacts/linkslot
    python3 build/assets.py verify --dir artifacts/linkslot \
        --binary artifacts/linkslot/System/linkSlot/bin/linkslot

Only the audited non-first-frame resources are listed here.  The UI font
subset, first-shelf cartridge faces and the generated mod documentation stay
in the executable on purpose.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
from pathlib import Path

UI = "ui"
WEB = "web"

# destination relative to System/linkSlot/assets -> (source relative to repo,
# category).  Keep in sync with crates/slot-ui/src/assets.rs and
# crates/slot/src/web/disk_assets.rs.
CATALOG: dict[str, tuple[str, str]] = {
    "ui/gb/stage.png": ("crates/slot-ui/assets/gb/stage.png", UI),
    "ui/gbc/stage.png": ("crates/slot-ui/assets/gbc/stage.png", UI),
    "ui/gba/stage.png": ("crates/slot-ui/assets/gba/stage.png", UI),
    "ui/fc/stage.png": ("crates/slot-ui/assets/fc/stage.png", UI),
    "ui/sfc/stage.png": ("crates/slot-ui/assets/sfc/stage.png", UI),
    "ui/md/stage.png": ("crates/slot-ui/assets/md/stage.png", UI),
    "web/static/index.html": ("crates/slot/src/web/static/index.html", WEB),
    "web/static/app.css": ("crates/slot/src/web/static/app.css", WEB),
    "web/static/app.js": ("crates/slot/src/web/static/app.js", WEB),
    "web/static/icon.svg": ("crates/slot/src/web/static/icon.svg", WEB),
    "web/play_page/play.html": ("crates/slot/src/web/play_page/play.html", WEB),
    "web/play_page/play.css": ("crates/slot/src/web/play_page/play.css", WEB),
    "web/play_page/play.js": ("crates/slot/src/web/play_page/play.js", WEB),
    "web/play_data/loader.js": ("crates/slot/src/web/play_data/loader.js", WEB),
    "web/play_data/emulator.min.js": ("crates/slot/src/web/play_data/emulator.min.js", WEB),
    "web/play_data/emulator.min.css": ("crates/slot/src/web/play_data/emulator.min.css", WEB),
    "web/play_data/version.json": ("crates/slot/src/web/play_data/version.json", WEB),
    "web/play_data/localization/zh-CN.json": (
        "crates/slot/src/web/play_data/localization/zh-CN.json",
        WEB,
    ),
    "web/play_data/compression/extract7z.js": (
        "crates/slot/src/web/play_data/compression/extract7z.js",
        WEB,
    ),
    "web/play_data/compression/extractzip.js": (
        "crates/slot/src/web/play_data/compression/extractzip.js",
        WEB,
    ),
    "web/play_data/cores/mgba-legacy-wasm.data": (
        "crates/slot/src/web/play_data/cores/mgba-legacy-wasm.data",
        WEB,
    ),
    "web/play_data/cores/gambatte-legacy-wasm.data": (
        "crates/slot/src/web/play_data/cores/gambatte-legacy-wasm.data",
        WEB,
    ),
    "web/play_data/cores/fceumm-legacy-wasm.data": (
        "crates/slot/src/web/play_data/cores/fceumm-legacy-wasm.data",
        WEB,
    ),
}

ASSETS_REL = Path("System/linkSlot/assets")
MANIFEST = "manifest.json"


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def payload(path: str, category: str, source: Path) -> dict:
    return {
        "path": path,
        "kind": category,
        "size": source.stat().st_size,
        "sha256": sha256_of(source),
    }


def install(repo: Path, out: Path) -> int:
    assets_root = out / ASSETS_REL
    entries = []
    for relative in sorted(CATALOG):
        source_rel, category = CATALOG[relative]
        source = repo / source_rel
        if not source.is_file():
            raise SystemExit(f"error: missing asset source: {source}")
        target = assets_root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        entries.append(payload(relative, category, target))
    manifest = {
        "schema": 1,
        "purpose": "non-first-frame UI and Web assets loaded on demand",
        "root": str(ASSETS_REL).replace("\\", "/"),
        "files": entries,
    }
    manifest_path = assets_root / MANIFEST
    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    total = sum(entry["size"] for entry in entries)
    print(f"installed {len(entries)} external assets: {total:,} B ({total / 1_000_000:.2f} MB)")
    return 0


def verify(out: Path, binary: Path | None) -> int:
    assets_root = out / ASSETS_REL
    manifest_path = assets_root / MANIFEST
    if not manifest_path.is_file():
        print(f"FAIL missing {manifest_path}", file=sys.stderr)
        return 1
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        print(f"FAIL invalid manifest: {error}", file=sys.stderr)
        return 1
    entries = manifest.get("files", [])
    paths = [entry.get("path") for entry in entries]
    failures = 0
    if manifest.get("schema") != 1 or sorted(paths) != sorted(CATALOG):
        print("FAIL asset manifest does not match the audited catalog", file=sys.stderr)
        failures += 1
    for entry in entries:
        relative = entry.get("path", "")
        if relative not in CATALOG or entry.get("kind") != CATALOG[relative][1]:
            print(f"FAIL unexpected manifest entry: {relative}", file=sys.stderr)
            failures += 1
            continue
        file = assets_root / relative
        if not file.is_file():
            print(f"FAIL missing external asset: {relative}", file=sys.stderr)
            failures += 1
            continue
        size = file.stat().st_size
        digest = sha256_of(file)
        if size != entry.get("size") or digest != entry.get("sha256"):
            print(f"FAIL size/hash mismatch: {relative}", file=sys.stderr)
            failures += 1
    if binary is not None:
        image = binary.read_bytes()
        embedded = 0
        for relative in sorted(CATALOG):
            blob = (assets_root / relative).read_bytes()
            # Production embedded arrays are the exact file bytes.  A match of
            # the whole asset proves the device build still carries it.
            if blob and blob in image:
                print(f"FAIL external asset is still embedded in {binary.name}: {relative}", file=sys.stderr)
                embedded += 1
        if embedded:
            failures += 1
        else:
            print(f"ok   {binary.name}: none of the {len(CATALOG)} external assets remain embedded")
    if failures:
        return 1
    total = sum(entry["size"] for entry in entries)
    print(f"ok   {len(entries)} external assets verified ({total:,} B)")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    p_install = sub.add_parser("install")
    p_install.add_argument("--root", required=True, type=Path)
    p_install.add_argument("--out", required=True, type=Path)
    p_verify = sub.add_parser("verify")
    p_verify.add_argument("--dir", required=True, type=Path)
    p_verify.add_argument("--binary", type=Path)
    args = parser.parse_args(argv[1:])
    if args.command == "install":
        return install(args.root.resolve(), args.out.resolve())
    return verify(args.dir.resolve(), args.binary.resolve() if args.binary else None)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
