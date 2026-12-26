#!/usr/bin/env python3
"""Assemble and verify card-backed assets used by the H700 device build.

    python3 build/assets.py install --root . --out artifacts/linkslot
    python3 build/assets.py verify --dir artifacts/linkslot \
        --binary artifacts/linkslot/System/linkSlot/bin/linkslot

Only the audited non-first-frame resources are listed here.  The narrow UI
subset, first-shelf cartridge faces and the generated mod documentation stay
in the executable on purpose.  The wide host-only font (SlotHost-UI.ttf) is a
standalone card file, not part of optional-ui.pak; host mode loads it on
demand and handheld boot never reads it.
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

# UI paths are relative to crates/slot-ui/assets and are copied to
# System/linkSlot/assets/ui/<same path>.  Keep in sync with UiAsset in
# crates/slot-ui/src/assets.rs.  The UI font, shelf cartridge art, icon font
# and the default first-frame cabinet wallpaper deliberately stay embedded.
UI_FILES = [
    "gb/stage.png",
    "gbc/stage.png",
    "gba/stage.png",
    "fc/stage.png",
    "sfc/stage.png",
    "md/stage.png",
    "gba/extension.png",
    "gba/extension_bright.png",
    "gba/extension_bright_armgba_mgba.png",
    "gba/extension_bright_mgba_gpsp.png",
    "gba/extension_bright_only_gpsp.png",
    "gba/extension_bright_only_armgba.png",
    "gba/extension_bright_only_mgba_top.png",
    "gba/extension_bright_only_mgba_bottom.png",
    "gba/extension_bright_bare.png",
    "gba/extension_bright_leds.png",
    "gba/stage_leds.png",
    "gba/stage_led_cloud.png",
    "gba/stage_led_cloud_sweep.png",
    "gba/stage_shell_mask.png",
    "gba/chip.png",
    "gba/socket.png",
    "gbc/extension.png",
    "gbc/ext_armgba.png",
    "gbc/ext_gpsp.png",
    "gbc/ext_gpsp_blank.png",
    "gbc/stage_shell_mask.png",
    "gbc/chip_label_mgba.png",
    "gbc/chip_label_blank.png",
    "sfc/extension.png",
    "sfc/extension_snes9x.png",
    "sfc/extension_bare.png",
    "sfc/stage_shell_mask.png",
    "sfc/chip_snes9x.png",
    "sfc/chip_supafaust.png",
    "fc/extension.png",
    "fc/stage_shell_mask.png",
    "md/extension.png",
    "md/cloud_gba.png",
    "md/chip_base.png",
    "md/socket_base.png",
    "swap/gba_armgba_off.png",
    "swap/gba_armgba_on.png",
    "swap/gba_gpsp_off.png",
    "swap/gba_gpsp_on.png",
    "swap/gba_mgba_off.png",
    "swap/gba_mgba_on.png",
    "swap/gbc_armgba_off.png",
    "swap/gbc_armgba_on.png",
    "swap/gbc_gpsp_off.png",
    "swap/gbc_gpsp_on.png",
    "swap/gbc_mgba_off.png",
    "swap/gbc_mgba_on.png",
    "swap/glow.png",
    "swap/sfc_snes9x_off.png",
    "swap/sfc_snes9x_on.png",
    "swap/sfc_supafaust_off.png",
    "swap/sfc_supafaust_on.png",
    "swap/shadow.png",
    "swap/socket_qfp.png",
]

# Web paths are relative to crates/linkslot-web/src/web and copied to
# System/linkSlot/assets/web/<same path>.  Keep in sync with disk_assets.rs.
WEB_FILES = [
    "static/index.html",
    "static/app.css",
    "static/app.js",
    "static/icon.svg",
    "play_page/play.html",
    "play_page/play.css",
    "play_page/play.js",
    "play_data/loader.js",
    "play_data/emulator.min.js",
    "play_data/emulator.min.css",
    "play_data/version.json",
    "play_data/localization/zh-CN.json",
    "play_data/compression/extract7z.js",
    "play_data/compression/extractzip.js",
    "play_data/cores/mgba-legacy-wasm.data",
    "play_data/cores/gambatte-legacy-wasm.data",
    "play_data/cores/fceumm-legacy-wasm.data",
]

# Wide host/TV UI font: only --host needs it; kept out of the handheld ELF and
# out of optional-ui.pak.  Pin the expected bytes/hash as a release guard.
HOST_FONT_REL = "fonts/SlotHost-UI.ttf"
HOST_FONT_SOURCE = "crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf"
HOST_FONT_SIZE = 2_126_260
HOST_FONT_SHA256 = "17364dd335f23c61b79a92fbf0eb679cae47d1bcacded8f56654f3969d5cef51"
HOST_CATEGORY = "host-font"

# destination relative to System/linkSlot/assets -> (source relative to repo, category)
CATALOG: dict[str, tuple[str, str]] = {
    **{f"ui/{rel}": (f"crates/slot-ui/assets/{rel}", UI) for rel in UI_FILES},
    **{f"web/{rel}": (f"crates/linkslot-web/src/web/{rel}", WEB) for rel in WEB_FILES},
    HOST_FONT_REL: (HOST_FONT_SOURCE, HOST_CATEGORY),
}

ASSETS_REL = Path("System/linkSlot/assets")
MANIFEST = "manifest.json"
# Six large picker stages stay individual and are read only when that picker
# opens.  Everything else in UI_FILES is consumed by the post-first-frame
# `slot-ui-faces` worker; pack those into one sequential read instead of ~54
# tiny exFAT opens.
UI_STANDALONE = UI_FILES[:6]
UI_PACKED = UI_FILES[6:]
UI_PACK_REL = "ui/optional-ui.pak"
PACK_MAGIC = b"LSUIOPK1"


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


def encode_pack(repo: Path) -> tuple[bytes, dict[str, bytes]]:
    """Build [magic][u32 count] then repeated [u16 name_len][name][u32 len][bytes]."""
    entries: dict[str, bytes] = {}
    chunks = [PACK_MAGIC, len(UI_PACKED).to_bytes(4, "little")]
    for relative in UI_PACKED:
        data = (repo / "crates/slot-ui/assets" / relative).read_bytes()
        name = relative.encode("ascii")
        if len(name) > 0xFFFF:
            raise SystemExit(f"error: asset name too long: {relative}")
        entries[relative] = data
        chunks.extend(
            [len(name).to_bytes(2, "little"), name, len(data).to_bytes(4, "little"), data]
        )
    return b"".join(chunks), entries


def decode_pack(blob: bytes) -> dict[str, bytes]:
    if len(blob) < 12 or blob[:8] != PACK_MAGIC:
        raise ValueError("bad optional UI pack magic")
    count = int.from_bytes(blob[8:12], "little")
    pos = 12
    entries: dict[str, bytes] = {}
    for _ in range(count):
        if pos + 2 > len(blob):
            raise ValueError("truncated UI pack name length")
        name_len = int.from_bytes(blob[pos : pos + 2], "little")
        pos += 2
        if pos + name_len + 4 > len(blob):
            raise ValueError("truncated UI pack name/data length")
        name = blob[pos : pos + name_len].decode("ascii")
        pos += name_len
        size = int.from_bytes(blob[pos : pos + 4], "little")
        pos += 4
        if pos + size > len(blob):
            raise ValueError(f"truncated UI pack entry: {name}")
        if name in entries:
            raise ValueError(f"duplicate UI pack entry: {name}")
        entries[name] = blob[pos : pos + size]
        pos += size
    if pos != len(blob):
        raise ValueError("trailing bytes after UI pack entries")
    return entries


def install(repo: Path, out: Path) -> int:
    assets_root = out / ASSETS_REL
    entries = []
    packed_dest = {f"ui/{rel}" for rel in UI_PACKED}
    for relative in sorted(CATALOG):
        if relative in packed_dest:
            continue
        source_rel, category = CATALOG[relative]
        source = repo / source_rel
        if not source.is_file():
            raise SystemExit(f"error: missing asset source: {source}")
        target = assets_root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        entries.append(payload(relative, category, target))
    pack_blob, packed = encode_pack(repo)
    if sorted(packed) != sorted(rel.removeprefix("ui/") for rel in packed_dest):
        raise SystemExit("error: UI pack entry list mismatch")
    pack_file = assets_root / UI_PACK_REL
    pack_file.write_bytes(pack_blob)
    for relative in sorted(packed_dest):
        source_rel, category = CATALOG[relative]
        entry = payload(relative, category, repo / source_rel)
        entry["container"] = UI_PACK_REL
        entries.append(entry)
    entries.sort(key=lambda entry: entry["path"])
    pack_meta = {
        "path": UI_PACK_REL,
        "size": len(pack_blob),
        "sha256": hashlib.sha256(pack_blob).hexdigest(),
        "entries": len(packed),
    }
    manifest = {
        "schema": 2,
        "purpose": "non-first-frame UI and Web assets loaded on demand",
        "root": str(ASSETS_REL).replace("\\", "/"),
        "packs": [pack_meta],
        "files": entries,
    }
    manifest_path = assets_root / MANIFEST
    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    total = sum(entry["size"] for entry in entries)
    print(
        f"installed {len(entries)} logical assets: {total:,} B ({total / 1_000_000:.2f} MB); "
        f"{len(packed)} packed -> {UI_PACK_REL} ({len(pack_blob):,} B)"
    )
    return 0


def verify(out: Path, binaries: list[Path]) -> int:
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
    if manifest.get("schema") != 2 or sorted(paths) != sorted(CATALOG):
        print("FAIL asset manifest does not match the audited catalog", file=sys.stderr)
        failures += 1
    packs = manifest.get("packs", [])
    pack_entries: dict[str, bytes] = {}
    if len(packs) != 1 or packs[0].get("path") != UI_PACK_REL:
        print("FAIL asset manifest does not declare the optional UI pack", file=sys.stderr)
        failures += 1
    else:
        pack_file = assets_root / UI_PACK_REL
        if not pack_file.is_file():
            print(f"FAIL missing packed asset: {UI_PACK_REL}", file=sys.stderr)
            failures += 1
        else:
            blob = pack_file.read_bytes()
            expected = packs[0]
            if len(blob) != expected.get("size") or hashlib.sha256(blob).hexdigest() != expected.get("sha256"):
                print(f"FAIL size/hash mismatch: {UI_PACK_REL}", file=sys.stderr)
                failures += 1
            try:
                pack_entries = decode_pack(blob)
                if sorted(pack_entries) != sorted(UI_PACKED) or expected.get("entries") != len(UI_PACKED):
                    raise ValueError("packed entry list does not match audited catalog")
            except ValueError as error:
                print(f"FAIL invalid packed asset {UI_PACK_REL}: {error}", file=sys.stderr)
                failures += 1
                pack_entries = {}
    packed_dest = {f"ui/{rel}" for rel in UI_PACKED}
    logical_blobs: dict[str, bytes] = {}
    for entry in entries:
        relative = entry.get("path", "")
        if relative not in CATALOG or entry.get("kind") != CATALOG[relative][1]:
            print(f"FAIL unexpected manifest entry: {relative}", file=sys.stderr)
            failures += 1
            continue
        expected_container = UI_PACK_REL if relative in packed_dest else None
        if entry.get("container") != expected_container:
            print(f"FAIL wrong storage container: {relative}", file=sys.stderr)
            failures += 1
            continue
        if expected_container is None:
            file = assets_root / relative
            if not file.is_file():
                print(f"FAIL missing external asset: {relative}", file=sys.stderr)
                failures += 1
                continue
            blob = file.read_bytes()
        else:
            packed_name = relative.removeprefix("ui/")
            if packed_name not in pack_entries:
                print(f"FAIL missing packed asset: {relative}", file=sys.stderr)
                failures += 1
                continue
            blob = pack_entries[packed_name]
        size = len(blob)
        digest = hashlib.sha256(blob).hexdigest()
        if size != entry.get("size") or digest != entry.get("sha256"):
            print(f"FAIL size/hash mismatch: {relative}", file=sys.stderr)
            failures += 1
            continue
        logical_blobs[relative] = blob
    for binary in binaries:
        image = binary.read_bytes()
        embedded = 0
        for relative in sorted(CATALOG):
            blob = logical_blobs.get(relative)
            if blob is None:
                continue
            # Production embedded arrays are the exact file bytes.  A match of
            # the whole asset proves the device build still carries it.
            if blob and blob in image:
                print(f"FAIL external asset is still embedded in {binary.name}: {relative}", file=sys.stderr)
                embedded += 1
        if embedded:
            failures += 1
        else:
            print(f"ok   {binary.name}: none of the {len(CATALOG)} external assets remain embedded")
    host_font = assets_root / HOST_FONT_REL
    if not host_font.is_file():
        print(f"FAIL missing host UI font: {HOST_FONT_REL}", file=sys.stderr)
        failures += 1
    else:
        blob = host_font.read_bytes()
        if len(blob) != HOST_FONT_SIZE or hashlib.sha256(blob).hexdigest() != HOST_FONT_SHA256:
            print(
                f"FAIL host UI font size/hash mismatch: {HOST_FONT_REL} ({len(blob)} B)",
                file=sys.stderr,
            )
            failures += 1
        else:
            print(
                f"ok   host UI font verified: {HOST_FONT_REL} ({HOST_FONT_SIZE:,} B, {HOST_FONT_SHA256[:12]}…)"
            )
    version_file = out / "linkSlot/version.json"
    if version_file.is_file():
        try:
            version = json.loads(version_file.read_text(encoding="utf-8"))
            host_rel = "System/linkSlot/assets/" + HOST_FONT_REL
            listed = version.get("files", {}).get(host_rel)
            want = f"sha256:{HOST_FONT_SHA256}"
            if listed != want:
                print(
                    f"FAIL version.json missing/wrong host font entry: {host_rel} -> {listed}",
                    file=sys.stderr,
                )
                failures += 1
            else:
                print(f"ok   version.json lists {host_rel}")
        except (OSError, ValueError) as error:
            print(f"FAIL invalid version.json: {error}", file=sys.stderr)
            failures += 1
    if failures:
        return 1
    total = sum(entry["size"] for entry in entries)
    print(
        f"ok   {len(entries)} logical assets verified ({total:,} B); "
        f"{len(pack_entries)} packed in one file"
    )
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    p_install = sub.add_parser("install")
    p_install.add_argument("--root", required=True, type=Path)
    p_install.add_argument("--out", required=True, type=Path)
    p_verify = sub.add_parser("verify")
    p_verify.add_argument("--dir", required=True, type=Path)
    p_verify.add_argument("--binary", action="append", default=[], type=Path)
    args = parser.parse_args(argv[1:])
    if args.command == "install":
        return install(args.root.resolve(), args.out.resolve())
    return verify(args.dir.resolve(), [b.resolve() for b in args.binary])


if __name__ == "__main__":
    sys.exit(main(sys.argv))
