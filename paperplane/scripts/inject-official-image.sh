#!/bin/sh
# Build a flashable PaperPlane image with linkSlot as the frontend by injecting
# into an official PaperPlane release image (design §7, offline image path:
# avoids the macOS-only PaperPlane build host).
#
#   inject-official-image.sh BASE.img.xz OUT.img.xz START_SH PAYLOAD_DIR [QUICKBOOT_BIN]
#
# What it changes (partitions stay in place, image size unchanged):
#   SYSTEM-A ext4: adds /frontend/linkslot/start.sh (0755), optional
#                  /frontend/linkslot/bin/slot-quickboot (0755) and changes the
#                  kernel command line word frontend=paperplane -> frontend=linkslot
#   BOOT FAT32:    copies PAYLOAD_DIR (containing linkSlot's System/ and linkSlot/,
#                  i.e. the linkSlot card package) into /linkslot.tar and installs
#                  Open-GAMES.bat at the BOOT root for one-click Windows GAMES mount;
#                  the injected start.sh extracts the payload to GAMES on first boot.
# QUICKBOOT_BIN should be the quickboot-profile slot-quickboot binary.  Without
# it the image still boots (start.sh falls back to the card-side development
# copy), but the faster read-only-rootfs startup layer is unavailable.
#
# U-Boot: by default (SLOT_UBOOT_BIN unset) the green power-LED U-Boot shipped at
# paperplane/prebuilt/uboot-green/u-boot-sunxi-with-spl.bin (PI12,
# CONFIG_LED_STATUS_BIT=268) is injected at sector 16, and /etc/paperplane-loader
# in SYSTEM-A is updated so PaperPlane's logger.sh loader hash check stays
# match=yes.  Stock PaperPlane U-Boot lights the red PI11 LED from power-on.
#   SLOT_UBOOT_BIN=<path>      inject a specific U-Boot binary instead
#   SLOT_UBOOT_BIN="" or
#   SLOT_KEEP_STOCK_UBOOT=1    explicitly keep the base image's U-Boot unchanged
#
# Kernel boot logo: SLOT_DISABLE_BOOTLOGO defaults to 1 (adds logo.nologo to the
# kernel command line, matching CI disable_bootlogo=true).  Without it PaperPlane's
# built-in paper-plane logo is drawn by fbcon at ~0.49s and stays on screen until
# slot-quickboot overwrites fb0, so cold boot briefly shows the PaperPlane logo
# instead of only linkSlot OS's splash.  Set SLOT_DISABLE_BOOTLOGO=0 to keep it.
#
# PAYLOAD_DIR's linkSlot/version.json is REGENERATED from the exact payload
# copied to BOOT (never inherited from an older build).  Pass the same build
# identity as the binaries through the environment:
#   SLOT_GIT_HASH=<short commit>   (default: clean git HEAD in this checkout)
#   SLOT_BUILD_DATE=YYYY-MM-DD     (default: today UTC)
#   SLOT_BUILD_DEV=dev-NNN         (optional; omit for an integrated DEV image)
#   SLOT_UPSTREAM=slot-1.6.0       (optional schema compatibility value)
#
# linkSlot OS self-signed A/B OTA identity and OS update package (design v2 §3-§4):
#   SLOT_OS_SIGN_KEY=<64-hex seed file>  (e.g. /keys/linkslot-release-1.key)
#       When set:
#         - rootfs /etc/paperplane-update-keys holds ONLY our derived public key
#           (plus optional SLOT_OS_EXTRA_TRUST_PUBKEY lines); PaperPlane's official
#           keys are removed so official .update files can never replace linkSlot.
#         - rootfs /etc/linkslot-os-release is written (is_linkslot_os() == true).
#         - version.json gets os_min (and optional SLOT_OS_APP_OS_MAX).
#         - Besides $OUT (.img.xz) + .sha256, builds the same-source L1 .update from
#           the final image's SYSTEM-A and packs linkslotOS-<device>-<version>-update.zip
#           (+ .sha256) into the SAME directory as $OUT.
#       When unset/empty: /etc/paperplane-update-keys is written EMPTY (fail-closed),
#       /etc/linkslot-os-release is removed (is_linkslot_os() == false, OTA upload is
#       refused cleanly), and only the flashable .img.xz is produced.
#   SLOT_OS_KEYS_JSON=<path>        (override update-keys.json for role lookup;
#                                    defaults to sibling update-keys.json or
#                                    update-keys.release.json / update-keys.dev.json)
#   SLOT_OS_MIN_BASELINE=<ver>      (outer min_baseline and default app os_min; default 1.5.2.
#                                    Dev 0.0.1 -> 0.0.2 self-test chain sets 0.0.1 here)
#   SLOT_OS_APP_OS_MIN=<ver>        (override version.json os_min and MIN_APP; default = SLOT_OS_MIN_BASELINE)
#   SLOT_OS_APP_OS_MAX=<ver>        (optional version.json os_max)
#   SLOT_OS_VERSION_OVERRIDE=<ver>  (override OS_VERSION for dev images/packages like 0.0.1, 0.0.2
#                                    WITHOUT bumping Cargo.toml; must be MAJOR.MINOR.PATCH, not 0.0.0)
#   SLOT_OS_FILE_TAG=<X.Y.Z-dev-NNN>  (dev-only outer filename label, e.g. 1.5.2-dev-001.
#                                    Maps 1:1 to internal development VERSION 0.0.N (dev-001 -> 0.0.1);
#                                    auto-sets OS_VERSION to 0.0.N unless SLOT_OS_VERSION_OVERRIDE already
#                                    equals it (mismatch is an error). Outer -update.zip is named
#                                    linkslotOS-<device>-<tag>-update.zip; pass $OUT named with the tag too.
#                                    BUILD_ID becomes linkslot-<tag>-<commit>; rootfs VERSION/version.json
#                                    and inner L1 .update keep strict numeric X.Y.Z.)
#
# Needs xz, e2fsprogs (debugfs, e2fsck), mtools, python3, libzstd.so.1, sed.  Run on Linux
# (e.g. a debian:trixie-slim --platform linux/arm64 container).
set -eu
[ $# -eq 4 ] || [ $# -eq 5 ] || {
	echo "usage: $0 BASE.img.xz OUT.img.xz START_SH PAYLOAD_DIR [QUICKBOOT_BIN]" >&2
	exit 2
}
BASE=$1
OUT=$2
SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$SCRIPT_DIR/../.." && pwd)
START=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
PAYLOAD_SOURCE=$(cd "$4" && pwd)
QUICKBOOT=""
if [ $# -eq 5 ]; then
	QUICKBOOT=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
	[ -s "$QUICKBOOT" ] || { echo "quickboot binary missing: $QUICKBOOT" >&2; exit 2; }
fi
VERSION_JSON="$REPO/build/version_json.py"
[ -f "$VERSION_JSON" ] || { echo "version manifest generator missing: $VERSION_JSON" >&2; exit 2; }
PROJECT_VERSION=$(awk -F'"' '/^version = /{print $2; exit}' "$REPO/Cargo.toml")
[ -n "$PROJECT_VERSION" ] || { echo "cannot read workspace version from Cargo.toml" >&2; exit 2; }
OS_VERSION="${SLOT_OS_VERSION_OVERRIDE:-$PROJECT_VERSION}"
FILE_TAG="${SLOT_OS_FILE_TAG:-}"
if [ -n "$FILE_TAG" ]; then
	if ! printf '%s\n' "$FILE_TAG" | grep -Eq '^[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}-dev-[0-9]{3}$'; then
		echo "SLOT_OS_FILE_TAG must look like 1.5.2-dev-001 (NNN 001..999), got: $FILE_TAG" >&2
		exit 2
	fi
	DEV_N=$(printf '%s' "${FILE_TAG##*-dev-}" | sed 's/^0*//')
	if [ -z "$DEV_N" ] || [ "$DEV_N" -lt 1 ] || [ "$DEV_N" -gt 999 ]; then
		echo "SLOT_OS_FILE_TAG dev number NNN must be 001..999, got: $FILE_TAG" >&2
		exit 2
	fi
	EXPECTED_DEV_OS_VERSION="0.0.$DEV_N"
	if [ -n "${SLOT_OS_VERSION_OVERRIDE:-}" ] && [ "$SLOT_OS_VERSION_OVERRIDE" != "$EXPECTED_DEV_OS_VERSION" ]; then
		echo "SLOT_OS_FILE_TAG=$FILE_TAG maps to internal OS version $EXPECTED_DEV_OS_VERSION, conflicts with SLOT_OS_VERSION_OVERRIDE=$SLOT_OS_VERSION_OVERRIDE" >&2
		exit 2
	fi
	OS_VERSION="$EXPECTED_DEV_OS_VERSION"
fi
SIGN_KEY="${SLOT_OS_SIGN_KEY:-}"
MIN_BASELINE="${SLOT_OS_MIN_BASELINE:-1.5.2}"
APP_OS_MIN="${SLOT_OS_APP_OS_MIN:-$MIN_BASELINE}"
APP_OS_MAX="${SLOT_OS_APP_OS_MAX:-}"
if [ -n "$SIGN_KEY" ]; then
	[ -f "$SIGN_KEY" ] || { echo "SLOT_OS_SIGN_KEY not found: $SIGN_KEY" >&2; exit 2; }
	SIGN_KEY=$(cd "$(dirname "$SIGN_KEY")" && pwd)/$(basename "$SIGN_KEY")
fi
COMMIT="${SLOT_GIT_HASH:-}"
DIRTY="${SLOT_GIT_DIRTY:-}"
if [ -z "$COMMIT" ] && command -v git >/dev/null 2>&1 &&
	git -C "$REPO" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
	COMMIT=$(git -C "$REPO" rev-parse --short HEAD)
	if [ -z "$DIRTY" ]; then
		if git -C "$REPO" diff --quiet --ignore-submodules -- && git -C "$REPO" diff --cached --quiet --ignore-submodules --; then
			DIRTY=0
		else
			DIRTY=1
		fi
	fi
fi
[ -n "$COMMIT" ] || {
	echo "cannot determine payload commit; set SLOT_GIT_HASH to the commit used to build linkslot" >&2
	exit 2
}
case "$DIRTY" in 1 | true | dirty) COMMIT="${COMMIT}-dirty" ;; esac
BUILD_DATE="${SLOT_BUILD_DATE:-$(date -u +%Y-%m-%d)}"
UPSTREAM="${SLOT_UPSTREAM:-slot-1.6.0}"
DEV="${SLOT_BUILD_DEV:-}"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

PREBUILT_GREEN_UBOOT="$REPO/paperplane/prebuilt/uboot-green/u-boot-sunxi-with-spl.bin"
case "${SLOT_KEEP_STOCK_UBOOT:-0}" in
	1 | true | yes | on) SLOT_UBOOT_BIN="" ;;
esac
if [ "${SLOT_UBOOT_BIN+x}" = x ]; then
	UBOOT=${SLOT_UBOOT_BIN}
else
	UBOOT=$PREBUILT_GREEN_UBOOT
fi
if [ -n "$UBOOT" ]; then
	[ -f "$UBOOT" ] || {
		echo "U-Boot binary missing: $UBOOT (build with paperplane/scripts/build-green-uboot.sh or set SLOT_UBOOT_BIN explicitly)" >&2
		exit 2
	}
	UBOOT=$(cd "$(dirname "$UBOOT")" && pwd)/$(basename "$UBOOT")
	python3 - "$UBOOT" "$TMP" <<'PY'
import hashlib, os, struct, sys
uboot, tmp = sys.argv[1], sys.argv[2]
data = open(uboot, "rb").read()
limit = (32768 - 16) * 512
assert 0 < len(data) <= limit, f"U-Boot size out of range: {len(data)} (max {limit})"
assert data[4:12] == b"eGON.BT0", f"bad eGON magic: {data[4:12]!r}"
csum, length = struct.unpack_from("<II", data, 12)
assert 0 < length <= len(data) and length % 512 == 0, f"bad eGON length: {length}"
words = list(struct.unpack_from(f"<{length // 4}I", data, 0))
words[3] = 0x5F0A6C39
assert sum(words) & 0xFFFFFFFF == csum, "bad eGON checksum"
digest = hashlib.sha256(data).hexdigest()
sidecar = uboot + ".sha256"
if os.path.isfile(sidecar):
    expected = open(sidecar, encoding="utf-8").read().split()[0].lower()
    assert expected == digest, f"U-Boot sha256 mismatch vs {sidecar}: {digest} != {expected}"
sectors = (len(data) + 511) // 512
logger_sha = hashlib.sha256(data + bytes(sectors * 512 - len(data))).hexdigest()
conf = (
    "# Written by paperplane/scripts/inject-official-image.sh: the loader on this card, for logger.sh.\n"
    f"LOADER_FIRST_SECTOR=16\nLOADER_SECTORS={sectors}\nLOADER_SHA256={logger_sha}\n"
)
with open(os.path.join(tmp, "paperplane-loader"), "w", encoding="utf-8") as fh:
    fh.write(conf)
print(f"U-Boot validated: {len(data)} bytes, {sectors} sectors, sha256={digest}")
PY
else
	echo "WARNING: keeping base image U-Boot unchanged (stock PaperPlane U-Boot lights the RED power LED during boot)" >&2
fi

# Never mutate the source payload and never trust its possibly stale manifest:
# BOOT receives a metadata snapshot generated from the bytes actually injected.
PAYLOAD="$TMP/payload"
cp -a "$PAYLOAD_SOURCE" "$PAYLOAD"
if [ -n "$QUICKBOOT" ]; then
	PAYLOAD_QUICKBOOT="$PAYLOAD/System/linkSlot/bin/slot-quickboot"
	[ -s "$PAYLOAD_QUICKBOOT" ] || {
		echo "payload lacks System/linkSlot/bin/slot-quickboot (build it before injection)" >&2
		exit 2
	}
	cmp -s "$QUICKBOOT" "$PAYLOAD_QUICKBOOT" || {
		echo "rootfs quickboot and card-side payload quickboot differ" >&2
		exit 2
	}
fi
if [ -n "$DEV" ]; then
	python3 "$VERSION_JSON" --dir "$PAYLOAD" --version "$OS_VERSION" \
		--commit "$COMMIT" --upstream "$UPSTREAM" --build-date "$BUILD_DATE" --dev "$DEV" \
		--os-min "$APP_OS_MIN" --os-max "$APP_OS_MAX"
else
	python3 "$VERSION_JSON" --dir "$PAYLOAD" --version "$OS_VERSION" \
		--commit "$COMMIT" --upstream "$UPSTREAM" --build-date "$BUILD_DATE" \
		--os-min "$APP_OS_MIN" --os-max "$APP_OS_MAX"
fi
python3 - "$PAYLOAD" "$OS_VERSION" "$COMMIT" "$QUICKBOOT" "$APP_OS_MIN" "$APP_OS_MAX" <<'PY'
import hashlib, json, os, sys
root, version, commit, quickboot, os_min, os_max = sys.argv[1:]
manifest = json.load(open(os.path.join(root, "linkSlot", "version.json"), encoding="utf-8"))
assert manifest["version"] == version, (manifest["version"], version)
assert manifest["commit"] == commit, (manifest["commit"], commit)
if os_min:
    assert manifest.get("os_min") == os_min, (manifest.get("os_min"), os_min)
if os_max:
    assert manifest.get("os_max") == os_max, (manifest.get("os_max"), os_max)
files = manifest["files"]
required = ["System/linkSlot/bin/linkslot"]
if quickboot:
    required.append("System/linkSlot/bin/slot-quickboot")
for name in required:
    path = os.path.join(root, *name.split("/"))
    assert os.path.isfile(path), f"manifest required file missing: {name}"
    digest = hashlib.sha256(open(path, "rb").read()).hexdigest()
    assert files.get(name) == "sha256:" + digest, f"manifest digest mismatch: {name}"
print(f"payload manifest version={version} commit={commit} files={len(files)} quickboot={bool(quickboot)}")
PY

cp "$BASE" "$TMP/base.img.xz"
xz -dk "$TMP/base.img.xz"
IMG="$TMP/base.img"

python3 - "$IMG" "$TMP" <<'PY'
import os, struct, sys
img, tmp = sys.argv[1], sys.argv[2]
with open(img, 'rb') as f:
    mbr = f.read(512)
    for i in range(4):
        e = mbr[446 + i * 16 : 446 + i * 16 + 16]
        lba, secs = struct.unpack_from('<II', e, 8)
        tag = {1: 'boot.fat', 2: 'system-a.ext4'}.get(i + 1)
        if not tag or e[4] == 0:
            continue
        f.seek(lba * 512)
        data = f.read(secs * 512)
        open(os.path.join(tmp, tag), 'wb').write(data)
        open(os.path.join(tmp, tag + '.off'), 'w').write(str(lba * 512))
        print(tag, 'lba', lba, 'bytes', len(data))
PY

debugfs -R "cat /boot/extlinux/extlinux.conf" "$TMP/system-a.ext4" 2>/dev/null > "$TMP/extlinux.conf"
sed -i 's/frontend=paperplane/frontend=linkslot/' "$TMP/extlinux.conf"
grep -q 'frontend=linkslot' "$TMP/extlinux.conf"
case "${SLOT_DISABLE_BOOTLOGO:-1}" in
	1 | true | yes | on)
		if ! grep -q 'logo\.nologo' "$TMP/extlinux.conf"; then
			sed -i '/^[[:space:]]*APPEND /s/$/ logo.nologo/' "$TMP/extlinux.conf"
		fi
		grep -q 'logo\.nologo' "$TMP/extlinux.conf"
		echo "SYSTEM-A extlinux.conf: kernel bootlogo disabled (logo.nologo)"
		;;
	0 | false | no | off)
		sed -i '/^[[:space:]]*APPEND /s/[[:space:]]logo\.nologo//g' "$TMP/extlinux.conf"
		if grep -q 'logo\.nologo' "$TMP/extlinux.conf"; then
			echo "failed to remove logo.nologo from extlinux.conf" >&2
			exit 1
		fi
		echo "SYSTEM-A extlinux.conf: PaperPlane kernel bootlogo kept (SLOT_DISABLE_BOOTLOGO=0)"
		;;
	*)
		echo "invalid SLOT_DISABLE_BOOTLOGO='${SLOT_DISABLE_BOOTLOGO}' (expected 1/true/yes/on or 0/false/no/off)" >&2
		exit 1
		;;
esac
debugfs -w -R "mkdir /frontend/linkslot" "$TMP/system-a.ext4" >/dev/null 2>&1 || true
debugfs -w -R "write $START /frontend/linkslot/start.sh" "$TMP/system-a.ext4" >/dev/null
debugfs -w -R "sif /frontend/linkslot/start.sh mode 0100755" "$TMP/system-a.ext4" >/dev/null
if [ -n "$QUICKBOOT" ]; then
	debugfs -w -R "mkdir /frontend/linkslot/bin" "$TMP/system-a.ext4" >/dev/null 2>&1 || true
	debugfs -w -R "write $QUICKBOOT /frontend/linkslot/bin/slot-quickboot" "$TMP/system-a.ext4" >/dev/null
	debugfs -w -R "sif /frontend/linkslot/bin/slot-quickboot mode 0100755" "$TMP/system-a.ext4" >/dev/null
	echo "SYSTEM-A added /frontend/linkslot/bin/slot-quickboot"
else
	echo "WARNING: no QUICKBOOT_BIN supplied; rootfs fast splash unavailable" >&2
fi
debugfs -w -R "rm /boot/extlinux/extlinux.conf" "$TMP/system-a.ext4" >/dev/null 2>&1 || true
debugfs -w -R "write $TMP/extlinux.conf /boot/extlinux/extlinux.conf" "$TMP/system-a.ext4" >/dev/null
debugfs -w -R "sif /boot/extlinux/extlinux.conf mode 0100644" "$TMP/system-a.ext4" >/dev/null
if [ -n "$UBOOT" ]; then
	debugfs -w -R "rm /etc/paperplane-loader" "$TMP/system-a.ext4" >/dev/null 2>&1 || true
	debugfs -w -R "write $TMP/paperplane-loader /etc/paperplane-loader" "$TMP/system-a.ext4" >/dev/null
	debugfs -w -R "sif /etc/paperplane-loader mode 0100644" "$TMP/system-a.ext4" >/dev/null
	echo "SYSTEM-A updated /etc/paperplane-loader for injected U-Boot"
fi

# linkSlot OS identity files (design v2 §3).  Official online update URLs are replaced
# with guaranteed-non-resolving https://updates.linkslot.invalid URLs; Web and
# handheld online download are disabled anyway, and official keys are removed.
debugfs -R "cat /etc/paperplane-release" "$TMP/system-a.ext4" 2>/dev/null > "$TMP/paperplane-release.orig" || true
python3 - "$TMP" "$REPO" "$OS_VERSION" "$COMMIT" "$APP_OS_MIN" "$SIGN_KEY" "${SLOT_OS_KEYS_JSON:-}" "${SLOT_OS_EXTRA_TRUST_PUBKEY:-}" "$FILE_TAG" <<'PY'
import os, sys
from pathlib import Path

tmp, repo, os_version, commit, app_os_min, sign_key, keys_json_env, extra_pub, file_tag = sys.argv[1:]
tmp_p, repo_p = Path(tmp), Path(repo)
sys.path.insert(0, str(repo_p / "paperplane" / "vendor" / "ppupdate"))
import make_update  # noqa: E402

orig_lines = (tmp_p / "paperplane-release.orig").read_text(encoding="utf-8", errors="replace").splitlines()
orig = {}
for line in orig_lines:
    k, sep, v = line.partition("=")
    if sep and k.strip():
        orig[k.strip()] = v.strip().strip('"').strip("'")

version = os_version
seq = make_update.version_sequence(version)
device = orig.get("DEVICE", "rg34xx")
chip = orig.get("CHIP", "h700")
layout = orig.get("LAYOUT", "1")
loader = orig.get("LOADER", "ppslot")

release_lines = [
    f"VERSION={version}",
    f"SEQUENCE={seq}",
    f"DEVICE={device}",
    f"CHIP={chip}",
    f"LAYOUT={layout}",
    f"LOADER={loader}",
    "UPDATE_STABLE=https://updates.linkslot.invalid/stable/paperplane.index",
    "UPDATE_BETA=https://updates.linkslot.invalid/beta/paperplane.index",
    "UPDATE_FILES=https://updates.linkslot.invalid/files/",
]
(tmp_p / "paperplane-release").write_text("\n".join(release_lines) + "\n", encoding="utf-8", newline="\n")
build_id = f"linkslot-{file_tag}-{commit}" if file_tag else f"linkslot-{version}-{commit}"
(tmp_p / "paperplane-build-id").write_text(build_id + "\n", encoding="utf-8", newline="\n")

if sign_key:
    seed = make_update.read_seed(sign_key)
    pub = make_update.public_key(seed).hex()
    key_dir = Path(sign_key).resolve().parent
    if keys_json_env:
        keys_json = Path(keys_json_env).resolve()
    else:
        candidates = [
            key_dir / "update-keys.json",
            key_dir / ("update-keys.dev.json" if "dev" in Path(sign_key).name.lower() else "update-keys.release.json"),
        ]
        keys_json = next((p for p in candidates if p.is_file()), candidates[0])
    if not keys_json.is_file():
        raise SystemExit(f"SLOT_OS_SIGN_KEY set but keys_json not found (pass SLOT_OS_KEYS_JSON): {keys_json}")
    roles = make_update.key_roles(str(keys_json))
    if pub not in roles:
        raise SystemExit(f"public key {pub} derived from SLOT_OS_SIGN_KEY is not in {keys_json}")
    key_name, role = roles[pub]
    make_update.check_role(version, role, key_name)  # enforces 0.0.N=development, >=0.1.0=release
    lines = [f"{pub} {key_name}"]
    for extra in extra_pub.replace("\n", " ").split():
        el = extra.lower()
        if len(el) != 64 or any(c not in "0123456789abcdef" for c in el):
            raise SystemExit(f"invalid SLOT_OS_EXTRA_TRUST_PUBKEY entry: {extra!r}")
        lines.append(f"{el} extra-trust")
    (tmp_p / "paperplane-update-keys").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    lslot_rel = (
        "OS=linkslot\n"
        f"VERSION={version}\n"
        f"SEQUENCE={seq}\n"
        f"DEVICE={device}\n"
        "FRONTEND_PROTOCOL=1\n"
        f"MIN_APP={app_os_min}\n"
    )
    (tmp_p / "linkslot-os-release").write_text(lslot_rel, encoding="utf-8", newline="\n")
    (tmp_p / "sign-enabled").write_text("1", encoding="utf-8")
    (tmp_p / "sign-key-path").write_text(sign_key + "\n", encoding="utf-8")
    (tmp_p / "sign-keys-json").write_text(str(keys_json) + "\n", encoding="utf-8")
    print(f"self-signed baseline: VERSION={version} SEQUENCE={seq} key={key_name} ({role}) pub={pub[:16]}... trusted_keys_lines={len(lines)}")
else:
    # fail-closed: no trusted update keys, no linkslot-os-release marker, no OTA zip.
    (tmp_p / "paperplane-update-keys").write_text("", encoding="utf-8")
    print("WARNING: SLOT_OS_SIGN_KEY not set -> /etc/paperplane-update-keys is EMPTY (fail-closed), no OS update zip emitted")
PY

for name in paperplane-release paperplane-build-id paperplane-update-keys; do
	debugfs -w -R "rm /etc/$name" "$TMP/system-a.ext4" >/dev/null 2>&1 || true
	debugfs -w -R "write $TMP/$name /etc/$name" "$TMP/system-a.ext4" >/dev/null
	debugfs -w -R "sif /etc/$name mode 0100644" "$TMP/system-a.ext4" >/dev/null
done
debugfs -w -R "rm /etc/linkslot-os-release" "$TMP/system-a.ext4" >/dev/null 2>&1 || true
if [ -f "$TMP/sign-enabled" ]; then
	debugfs -w -R "write $TMP/linkslot-os-release /etc/linkslot-os-release" "$TMP/system-a.ext4" >/dev/null
	debugfs -w -R "sif /etc/linkslot-os-release mode 0100644" "$TMP/system-a.ext4" >/dev/null
	echo "SYSTEM-A wrote /etc/linkslot-os-release (self-signed OTA baseline enabled)"
else
	echo "SYSTEM-A ensured /etc/linkslot-os-release is absent (unsigned build)"
fi
rc=0
e2fsck -fy "$TMP/system-a.ext4" >/dev/null 2>&1 || rc=$?
[ "$rc" -le 1 ] || { echo "e2fsck failed rc=$rc" >&2; exit 1; }

# Pack the first-boot payload as a single uncompressed tar on BOOT so first-boot
# extraction is sequential instead of hundreds of random FAT32 file copies.
tar -cf "$TMP/linkslot.tar" -C "$PAYLOAD" System linkSlot
mcopy -i "$TMP/boot.fat" "$TMP/linkslot.tar" ::/linkslot.tar

# Copy Windows one-click GAMES drive-letter helper to BOOT root with CRLF endings.
OPEN_GAMES_BAT="$SCRIPT_DIR/Open-GAMES.bat"
if [ -f "$OPEN_GAMES_BAT" ]; then
	python3 - "$OPEN_GAMES_BAT" "$TMP/Open-GAMES.bat" <<'PY'
import sys
data = open(sys.argv[1], 'rb').read().replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')
open(sys.argv[2], 'wb').write(data)
PY
	mcopy -i "$TMP/boot.fat" "$TMP/Open-GAMES.bat" ::/Open-GAMES.bat
	echo "BOOT added /Open-GAMES.bat"
fi

python3 - "$IMG" "$TMP" "$UBOOT" <<'PY'
import os, struct, sys
img, tmp, uboot = sys.argv[1], sys.argv[2], sys.argv[3]
with open(img, 'r+b') as f:
    if uboot:
        blob = open(uboot, 'rb').read()
        limit = (32768 - 16) * 512
        assert len(blob) <= limit, f"U-Boot too large: {len(blob)} > {limit}"
        assert blob[4:12] == b'eGON.BT0', f"bad eGON magic: {blob[4:12]!r}"
        csum, length = struct.unpack_from('<II', blob, 12)
        assert 0 < length <= len(blob) and length % 512 == 0, f"bad eGON length: {length}"
        words = list(struct.unpack_from(f'<{length // 4}I', blob, 0))
        words[3] = 0x5F0A6C39
        calc = sum(words) & 0xFFFFFFFF
        assert calc == csum, f"bad eGON checksum: {calc:#x} != {csum:#x}"
        # Replace only sectors 16..32767; sectors 0 (MBR) and 8..9 (ppbootctl) stay untouched.
        f.seek(16 * 512)
        f.write(blob)
        pad = limit - len(blob)
        if pad > 0:
            zeros = b'\x00' * (1024 * 1024)
            while pad > 0:
                chunk = min(pad, len(zeros))
                f.write(zeros[:chunk])
                pad -= chunk
        print(f"replaced U-Boot at sector 16 ({len(blob)} bytes, eGON csum {csum:#x})")
    for tag in ('boot.fat', 'system-a.ext4'):
        off = int(open(os.path.join(tmp, tag + '.off')).read())
        f.seek(off)
        f.write(open(os.path.join(tmp, tag), 'rb').read())
PY

mkdir -p "$(dirname "$OUT")"
OUT=$(cd "$(dirname "$OUT")" && pwd)/$(basename "$OUT")
OUT_DIR=$(dirname "$OUT")
xz -T0 -3 -c "$IMG" > "$OUT"
(cd "$OUT_DIR" && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256")
cat "$OUT.sha256"

# Same-source OS update package: built from the exact final $IMG (SYSTEM-A after all
# identity files, e2fsck and partition writeback) plus the exact $PAYLOAD tree.
if [ -f "$TMP/sign-enabled" ]; then
	SIGN_KEY_RESOLVED=$(cat "$TMP/sign-key-path")
	KEYS_JSON_RESOLVED=$(cat "$TMP/sign-keys-json")
	python3 "$SCRIPT_DIR/build-os-update.py" \
		--image "$IMG" \
		--payload "$PAYLOAD" \
		--key "$SIGN_KEY_RESOLVED" \
		--keys-json "$KEYS_JSON_RESOLVED" \
		--version "$OS_VERSION" \
		--min-baseline "$MIN_BASELINE" \
		--file-tag "$FILE_TAG" \
		--out-dir "$OUT_DIR" \
		--export-l1
fi
