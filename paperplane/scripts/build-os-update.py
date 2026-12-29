#!/usr/bin/env python3
"""Build a linkSlot OS full (L1 + L2) offline upgrade zip from the final flash image.

Usage (run natively on x86_64 Linux, never under arm64 QEMU):
  python3 paperplane/scripts/build-os-update.py \
      --image /path/to/final-uncompressed.img \
      --payload /path/to/payload-with-regenerated-version.json \
      --key /path/to/linkslot-release-1.key \
      --keys-json /path/to/update-keys.release.json \
      [--version 1.5.2] [--device rg34xx] [--chip h700] \
      [--min-baseline 1.5.2] [--out-dir dist] [--export-l1]

Same-source guarantee (design §4.1):
  The L1 `.update` is built directly from SYSTEM-A inside the FINAL `--image`
  (after U-Boot, BOOT linkslot.tar, extlinux.conf and all /etc identity files were
  written back), and `system_sha256` / `system_bytes` from `make_update.verify()`
  are re-compared against the raw P2 ext4 slice of that exact image.

  L2 inside `app/` is taken from `--payload` (whose `linkSlot/version.json` the
  caller generated from that exact payload). We cross-check every `System/...`
  sha256 in `version.json`, version/sequence/os_min/min_baseline agreement, and
  that the image's `/etc/paperplane-update-keys` actually trusts this signing key
  and does not trust PaperPlane's official keys.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import mmap
import os
import re
import shutil
import struct
import sys
import tempfile
import zipfile
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
REPO = SCRIPT_DIR.parent.parent
sys.path.insert(0, str(SCRIPT_DIR))

import zstd_compat  # noqa: E402

zstd_compat.install()

VENDORED_MAKE_UPDATE = REPO / "paperplane" / "vendor" / "ppupdate" / "make_update.py"
EXPECTED_MAKE_UPDATE_SHA256 = "adfe0548781bdd0c6df5389fecaba086efff57e35c1e95854b383fdfcb4991ad"

OFFICIAL_PP_PUBKEYS = {
    "41e60850238c84d39066763b2c7b074ab8926bf44de20e8fdfb1d90b6ba8fea7",
    "7d885d537591dab0fcb6fdd449cdd693a15ab46c3cc620abc83738ee43c459fa",
}
CHUNK = 1 << 20
ZIP_DATE = (1980, 1, 1, 0, 0, 0)
MAX_ZIP_ENTRIES = 2048
MAX_TOTAL_UNCOMPRESSED = 1536 * 1024 * 1024
REQUIRED_APP_FILES = (
    "System/linkSlot/bin/linkslot",
    "System/linkSlot/bin/linksave",
    "System/linkSlot/bin/linksave_ext",
    "System/linkSlot/shell/launch.sh",
    "System/linkSlot/shell/linkslot.sh",
)


def load_make_update():
    if not VENDORED_MAKE_UPDATE.is_file():
        raise SystemExit(f"error: vendored make_update.py missing: {VENDORED_MAKE_UPDATE}")
    digest = hashlib.sha256(VENDORED_MAKE_UPDATE.read_bytes()).hexdigest()
    if digest != EXPECTED_MAKE_UPDATE_SHA256:
        raise SystemExit(
            f"error: vendored make_update.py sha256 mismatch: {digest} != {EXPECTED_MAKE_UPDATE_SHA256}"
        )
    spec = importlib.util.spec_from_file_location("linkslot_vendored_make_update", VENDORED_MAKE_UPDATE)
    mod = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(mod)
    return mod


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for block in iter(lambda: fh.read(CHUNK), b""):
            h.update(block)
    return h.hexdigest()


def version_cmp(a: str, b: str, make_update) -> int:
    sa = make_update.version_sequence(a)
    sb = make_update.version_sequence(b)
    return (sa > sb) - (sa < sb)


def safe_rel(rel: str) -> str:
    if not rel or rel.startswith("/") or "\\" in rel or "\x00" in rel:
        raise ValueError(f"unsafe path in package: {rel!r}")
    parts = rel.split("/")
    if any(p in ("", ".", "..") for p in parts):
        raise ValueError(f"unsafe path segment in package: {rel!r}")
    if len(parts[0]) >= 2 and parts[0][1] == ":":
        raise ValueError(f"drive letter in package path: {rel!r}")
    return rel


def ext4_partition_info(image: Path):
    with image.open("rb") as fh:
        mbr = fh.read(512)
        if len(mbr) != 512 or mbr[510:512] != b"\x55\xaa":
            raise SystemExit("error: image has no valid MBR signature")
        p2_start = struct.unpack_from("<I", mbr, 446 + 16 + 8)[0]
        if p2_start < 32768:
            raise SystemExit(f"error: suspicious P2_START LBA {p2_start}")
        fh.seek(p2_start * 512 + 1024)
        sb = fh.read(1024)
        if len(sb) != 1024 or struct.unpack_from("<H", sb, 0x38)[0] != 0xEF53:
            raise SystemExit("error: SYSTEM-A superblock magic not found")
        blocks_lo = struct.unpack_from("<I", sb, 0x04)[0]
        log_bs = struct.unpack_from("<I", sb, 0x18)[0]
        incompat = struct.unpack_from("<I", sb, 0x60)[0]
        blocks_hi = struct.unpack_from("<I", sb, 0x150)[0] if (incompat & 0x80) else 0
        blocks = blocks_lo | (blocks_hi << 32)
        bs = 1024 << log_bs
        if bs < 1024 or bs % 512 != 0 or blocks == 0:
            raise SystemExit(f"error: invalid ext4 geometry blocks={blocks} bs={bs}")
        p2_sectors = (blocks * bs) // 512
    return p2_start, p2_sectors, bs


def read_ext4_facts(image: Path, p2_start: int, p2_sectors: int, make_update):
    off = p2_start * 512
    size = p2_sectors * 512
    with image.open("rb") as fh:
        mm = mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ)
        try:
            view = memoryview(mm)[off : off + size]
            fs = make_update.Ext4(view)
            rel_bytes = fs.read("/etc/paperplane-release")
            build_id_bytes = fs.read("/etc/paperplane-build-id")
            keys_bytes = fs.read("/etc/paperplane-update-keys")
            lslot_rel_bytes = fs.read("/etc/linkslot-os-release")
            extlinux_bytes = fs.read("/boot/extlinux/extlinux.conf")
            label = fs.label
        finally:
            view.release()
            mm.close()
    if rel_bytes is None:
        raise SystemExit("error: image SYSTEM-A lacks /etc/paperplane-release")
    return {
        "label": label,
        "release_text": rel_bytes.decode("utf-8", "replace"),
        "build_id": (build_id_bytes or b"").decode("utf-8", "replace").strip(),
        "update_keys_text": (keys_bytes or b"").decode("utf-8", "replace"),
        "linkslot_os_release_text": (lslot_rel_bytes or b"").decode("utf-8", "replace"),
        "extlinux_text": (extlinux_bytes or b"").decode("utf-8", "replace"),
    }


def raw_system_sha256(image: Path, p2_start: int, p2_sectors: int) -> tuple[int, str]:
    size = p2_sectors * 512
    h = hashlib.sha256()
    left = size
    with image.open("rb") as fh:
        fh.seek(p2_start * 512)
        while left > 0:
            block = fh.read(min(CHUNK, left))
            if not block:
                raise SystemExit("error: image shorter than SYSTEM-A filesystem")
            h.update(block)
            left -= len(block)
    return size, h.hexdigest()


def zip_info_for(name: str, compress_type: int, size: int) -> zipfile.ZipInfo:
    zi = zipfile.ZipInfo(filename=name, date_time=ZIP_DATE)
    zi.create_system = 3  # Unix
    zi.external_attr = (0o100644 & 0xFFFF) << 16  # regular file 0644, never symlink
    zi.compress_type = compress_type
    zi.file_size = size
    return zi


def write_outer_zip(out_zip: Path, manifest_bytes: bytes, l1_src: Path, l1_zip_name: str,
                    app_entries: list[tuple[str, Path, int]]) -> None:
    tmp = out_zip.with_name(f".{out_zip.name}.tmp-{os.getpid()}")
    try:
        with zipfile.ZipFile(tmp, mode="w", allowZip64=True, compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
            zf.writestr(
                zip_info_for("linkslot-os-update.json", zipfile.ZIP_STORED, len(manifest_bytes)),
                manifest_bytes,
            )
            l1_size = l1_src.stat().st_size
            with l1_src.open("rb") as fin, zf.open(
                zip_info_for(l1_zip_name, zipfile.ZIP_STORED, l1_size), "w", force_zip64=True
            ) as zout:
                shutil.copyfileobj(fin, zout, length=CHUNK)
            for zip_name, src, size in app_entries:
                with src.open("rb") as fin, zf.open(
                    zip_info_for(zip_name, zipfile.ZIP_DEFLATED, size), "w", force_zip64=True
                ) as zout:
                    # deflate level comes from ZipInfo/zf default; set compresslevel via compress_type context
                    shutil.copyfileobj(fin, zout, length=CHUNK)
        # Full CRC check and structural hygiene check on the produced archive.
        with zipfile.ZipFile(tmp, "r") as zcheck:
            bad = zcheck.testzip()
            if bad:
                raise SystemExit(f"error: outer zip CRC failed on {bad}")
            names = zcheck.namelist()
            for n in names:
                safe_rel(n)
            if len(names) != len(set(names)):
                raise SystemExit("error: duplicate entry names in outer zip")
        os.replace(tmp, out_zip)
    finally:
        if tmp.exists():
            tmp.unlink()


FILE_TAG_RE = re.compile(r"[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}-dev-([0-9]{3})")


def validate_file_tag(file_tag: str, version: str) -> None:
    """Outer filename dev tag (e.g. 1.5.2-dev-001) maps 1:1 to internal development VERSION 0.0.N.

    Only outer .img.xz / -update.zip filenames and BUILD_ID carry the -dev-NNN label; internal
    rootfs VERSION / SEQUENCE / version.json / L1 .update always stay strict numeric X.Y.Z
    (0.0.N for development keys, as enforced by make_update.check_role and ppupdate).
    """
    if not file_tag:
        return
    m = FILE_TAG_RE.fullmatch(file_tag)
    if not m:
        raise SystemExit(f"error: --file-tag must look like 1.5.2-dev-001 (NNN 001..999), got {file_tag!r}")
    n = int(m.group(1))
    if not 1 <= n <= 999:
        raise SystemExit(f"error: --file-tag dev number NNN must be 001..999, got {file_tag!r}")
    expected_version = f"0.0.{n}"
    if version != expected_version:
        raise SystemExit(
            f"error: --file-tag {file_tag} maps to internal development version {expected_version}, got {version}"
        )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", required=True)
    parser.add_argument("--payload", required=True)
    parser.add_argument("--key", required=True)
    parser.add_argument("--keys-json", required=True)
    parser.add_argument("--version", default="")
    parser.add_argument("--device", default="rg34xx")
    parser.add_argument("--chip", default="h700")
    parser.add_argument("--min-baseline", default=os.environ.get("SLOT_OS_MIN_BASELINE", "1.5.2"))
    parser.add_argument("--file-tag", default=os.environ.get("SLOT_OS_FILE_TAG", ""))
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--export-l1", action="store_true")
    args = parser.parse_args(argv)

    make_update = load_make_update()
    image = Path(args.image).resolve()
    payload = Path(args.payload).resolve()
    key_path = Path(args.key).resolve()
    keys_json = Path(args.keys_json).resolve()
    out_dir = Path(args.out_dir).resolve()
    if not image.is_file() or not payload.is_dir() or not key_path.is_file() or not keys_json.is_file():
        raise SystemExit("error: --image / --payload / --key / --keys-json not found")
    out_dir.mkdir(parents=True, exist_ok=True)

    seed = make_update.read_seed(str(key_path))
    pub_hex = make_update.public_key(seed).hex()

    # 1. Rootfs identity checks directly from the final image's P2 ext4.
    p2_start, p2_sectors, _bs = ext4_partition_info(image)
    facts = read_ext4_facts(image, p2_start, p2_sectors, make_update)
    if facts["label"] != "SYSTEM-A":
        raise SystemExit(f"error: SYSTEM-A label is {facts['label']!r}, expected 'SYSTEM-A'")
    kv = make_update.key_values(facts["release_text"])
    rel_version = kv.get("VERSION", "")
    version = args.version or rel_version
    file_tag = args.file_tag.strip()
    validate_file_tag(file_tag, version)
    seq = make_update.version_sequence(version)
    if rel_version != version or kv.get("SEQUENCE") != str(seq):
        raise SystemExit(
            f"error: rootfs paperplane-release VERSION/SEQUENCE ({rel_version}/{kv.get('SEQUENCE')}) != {version}/{seq}"
        )
    if kv.get("DEVICE") != args.device or kv.get("CHIP") != args.chip:
        raise SystemExit(f"error: rootfs device/chip mismatch: {kv.get('DEVICE')}/{kv.get('CHIP')}")
    if kv.get("LAYOUT") != "1" or "ppslot" not in kv.get("LOADER", "").split(","):
        raise SystemExit(f"error: unexpected LAYOUT/LOADER in rootfs: {kv.get('LAYOUT')}/{kv.get('LOADER')}")
    for ukey in ("UPDATE_STABLE", "UPDATE_BETA", "UPDATE_FILES"):
        uval = kv.get(ukey, "")
        if not uval.startswith("https://") or "github.com" in uval or "paperplaneos" in uval.lower():
            raise SystemExit(f"error: {ukey} must be a non-official https URL (offline-only build): {uval!r}")
    if not facts["build_id"].startswith("linkslot-"):
        raise SystemExit(f"error: /etc/paperplane-build-id unexpected: {facts['build_id']!r}")
    if "frontend=linkslot" not in facts["extlinux_text"]:
        raise SystemExit("error: extlinux.conf in rootfs does not select frontend=linkslot")

    # update-keys must trust OUR signing pubkey and NEVER official PaperPlane keys.
    trusted_lines = []
    for line in facts["update_keys_text"].splitlines():
        parts = line.split()
        if parts and len(parts[0]) == 64:
            trusted_lines.append(parts[0].lower())
    if pub_hex not in trusted_lines:
        raise SystemExit(
            f"error: /etc/paperplane-update-keys in rootfs does not trust the signing key {pub_hex[:12]}..."
        )
    for bad_key in OFFICIAL_PP_PUBKEYS:
        if bad_key in trusted_lines:
            raise SystemExit(f"error: /etc/paperplane-update-keys still trusts official key {bad_key[:12]}...")

    # linkslot-os-release must exist and match this OS version/sequence.
    lslot_rel = make_update.key_values(facts["linkslot_os_release_text"])
    if lslot_rel.get("OS") != "linkslot" or lslot_rel.get("VERSION") != version or lslot_rel.get("SEQUENCE") != str(seq):
        raise SystemExit(
            "error: /etc/linkslot-os-release missing or mismatched in rootfs "
            f"(got {lslot_rel}, expected OS=linkslot VERSION={version} SEQUENCE={seq})"
        )

    # 2. Build L1 .update from the exact SYSTEM-A inside the final image, then verify.
    man_doc = {
        "image_sha256": sha256_file(image),
        "build_id": facts["build_id"],
        "layout": {
            "partition_constants": {"P2_START": p2_start, "P2_FS_SECTORS": p2_sectors}
        },
        "release": {
            "version": version,
            "sequence": seq,
            "device": args.device,
            "chip": args.chip,
        },
    }
    with tempfile.TemporaryDirectory(prefix="linkslot-os-update-") as tmp:
        tmp_path = Path(tmp)
        man_path = tmp_path / "manifest.json"
        man_path.write_text(json.dumps(man_doc, indent=2) + "\n", encoding="utf-8")
        l1_dir = tmp_path / "l1"
        l1_dir.mkdir()
        l1_built = Path(make_update.build(str(image), str(man_path), str(key_path), str(l1_dir), keys_json=str(keys_json)))
        # Also run full verify() with a device-format trusted-keys file.
        trusted_txt = tmp_path / "trusted-keys.txt"
        key_roles = make_update.key_roles(str(keys_json))
        key_name = key_roles[pub_hex][0] if pub_hex in key_roles else f"key-{pub_hex[:8]}"
        trusted_txt.write_text(f"{pub_hex} {key_name}\n", encoding="utf-8")
        verified = make_update.verify(str(l1_built), str(trusted_txt))

        raw_bytes, raw_sha = raw_system_sha256(image, p2_start, p2_sectors)
        if verified["system_sha256"] != raw_sha or int(verified["system_bytes"]) != raw_bytes:
            raise SystemExit(
                f"error: same-source check failed: .update system sha256/bytes {verified['system_sha256']}/{verified['system_bytes']} "
                f"!= final image P2 {raw_sha}/{raw_bytes}"
            )
        if verified["version"] != version or int(verified["sequence"]) != seq:
            raise SystemExit("error: verified .update version/sequence mismatch")

        # 3. L2 payload cross-checks against version.json.
        vj_path = payload / "linkSlot" / "version.json"
        if not vj_path.is_file():
            raise SystemExit(f"error: payload missing {vj_path}")
        vj_bytes = vj_path.read_bytes()
        vj = json.loads(vj_bytes.decode("utf-8"))
        if vj.get("schema") != 1 or vj.get("product") != "linkslot" or vj.get("version") != version:
            raise SystemExit(
                f"error: payload version.json schema/product/version mismatch: {vj.get('schema')}/{vj.get('product')}/{vj.get('version')} != 1/linkslot/{version}"
            )
        files_map = vj.get("files") or {}
        if not isinstance(files_map, dict) or not files_map:
            raise SystemExit("error: version.json files map empty")

        min_baseline = args.min_baseline.strip() or "1.5.2"
        make_update.version_sequence(min_baseline)  # validates format
        app_os_min = str(vj.get("os_min") or make_update.key_values(facts["linkslot_os_release_text"]).get("MIN_APP") or min_baseline).strip()
        make_update.version_sequence(app_os_min)
        if version_cmp(app_os_min, version, make_update) > 0:
            raise SystemExit(f"error: version.json os_min {app_os_min} is greater than package version {version}")

        system_root = payload / "System"
        app_entries: list[tuple[str, Path, int]] = []
        seen_rel: set[str] = set()
        for path in sorted(system_root.rglob("*")):
            if path.is_symlink():
                raise SystemExit(f"error: symlink in payload System/: {path}")
            if not path.is_file():
                continue
            rel = path.relative_to(payload).as_posix()
            safe_rel(rel)
            digest = sha256_file(path)
            listed = files_map.get(rel)
            if listed is None:
                raise SystemExit(f"error: {rel} is in System/ but not listed in version.json files")
            expected_hex = str(listed).split(":", 1)[1] if str(listed).startswith("sha256:") else str(listed)
            if expected_hex.lower() != digest:
                raise SystemExit(f"error: {rel} sha256 differs from version.json")
            size = path.stat().st_size
            app_entries.append((f"app/{rel}", path, size))
            seen_rel.add(rel)

        for rel, listed in files_map.items():
            if rel.startswith("System/"):
                if rel not in seen_rel:
                    raise SystemExit(f"error: version.json lists missing file {rel}")
        for req in REQUIRED_APP_FILES:
            if req not in seen_rel:
                raise SystemExit(f"error: required L2 file missing from payload: {req}")

        l2_files_count = len(app_entries)
        l2_bytes = sum(size for _n, _p, size in app_entries)
        # stage_file_in reads the L2 manifest from app/linkSlot/version.json inside the zip and
        # verifies sha256 == l2.manifest_sha256. Include it in app_entries AFTER computing
        # files_count/bytes so status.files/bytes keep describing System/** payload files only.
        version_zip_name = "app/linkSlot/version.json"
        app_entries.append((version_zip_name, vj_path, len(vj_bytes)))
        l1_sha = sha256_file(l1_built)
        l1_zip_path = f"system/{l1_built.name}"

        outer_manifest = {
            "schema": 1,
            "product": "linkslot-os-update",
            "version": version,
            "sequence": seq,
            "device": args.device,
            "chip": args.chip,
            "l1": {
                "path": l1_zip_path,
                "bytes": l1_built.stat().st_size,
                "sha256": l1_sha,
            },
            "l2": {
                "dir": "app",
                "manifest_sha256": hashlib.sha256(vj_bytes).hexdigest(),
                "files_count": l2_files_count,
                "bytes": l2_bytes,
            },
            "os_min": app_os_min,
            "min_baseline": min_baseline,
        }
        manifest_bytes = (json.dumps(outer_manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
        app_entries_sorted = sorted(app_entries, key=lambda t: t[0])
        total_entries = 2 + len(app_entries_sorted)
        total_uncompressed = (
            len(manifest_bytes)
            + l1_built.stat().st_size
            + l2_bytes
            + len(vj_bytes)
        )
        if total_entries > MAX_ZIP_ENTRIES:
            raise SystemExit(f"error: outer zip entry count {total_entries} > {MAX_ZIP_ENTRIES}")
        if total_uncompressed > MAX_TOTAL_UNCOMPRESSED:
            raise SystemExit(f"error: outer zip uncompressed bytes {total_uncompressed} > {MAX_TOTAL_UNCOMPRESSED}")

        outer_label = file_tag if file_tag else version
        out_zip = out_dir / f"linkslotOS-{args.device}-{outer_label}-update.zip"
        write_outer_zip(out_zip, manifest_bytes, l1_built, l1_zip_path, app_entries_sorted)
        # Post-build contract check against os_upgrade::stage_file_in requirements.
        with zipfile.ZipFile(out_zip, "r") as zf:
            names = set(zf.namelist())
            if version_zip_name not in names:
                raise SystemExit("error: post-build check: outer zip missing app/linkSlot/version.json")
            if hashlib.sha256(zf.read(version_zip_name)).hexdigest() != outer_manifest["l2"]["manifest_sha256"]:
                raise SystemExit("error: post-build check: app/linkSlot/version.json sha256 mismatch")
            for req in REQUIRED_APP_FILES:
                if f"app/{req}" not in names:
                    raise SystemExit(f"error: post-build check: outer zip missing app/{req}")
            if len(zf.infolist()) > MAX_ZIP_ENTRIES:
                raise SystemExit(f"error: post-build check: entry count exceeds {MAX_ZIP_ENTRIES}")
        zip_sha = sha256_file(out_zip)
        sha_path = out_zip.with_name(out_zip.name + ".sha256")
        sha_path.write_text(f"{zip_sha}  {out_zip.name}\n", encoding="utf-8", newline="\n")

        exported_l1 = None
        if args.export_l1:
            exported_l1 = out_dir / l1_built.name
            shutil.copyfile(l1_built, exported_l1)

        print(f"L1 .update: {l1_built.name} bytes={l1_built.stat().st_size} sha256={l1_sha}")
        print(f"L1 system ext4 sha256 (== image P2): {raw_sha} bytes={raw_bytes}")
        print(f"L2 files_count={l2_files_count} bytes={l2_bytes} os_min={app_os_min} min_baseline={min_baseline}")
        print(f"wrote {out_zip.name} bytes={out_zip.stat().st_size} sha256={zip_sha}")
        if exported_l1:
            print(f"also exported L1 to {exported_l1}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
