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
# Needs xz, e2fsprogs (debugfs, e2fsck), mtools, python3, sed.  Run on Linux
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
	python3 "$VERSION_JSON" --dir "$PAYLOAD" --version "$PROJECT_VERSION" \
		--commit "$COMMIT" --upstream "$UPSTREAM" --build-date "$BUILD_DATE" --dev "$DEV"
else
	python3 "$VERSION_JSON" --dir "$PAYLOAD" --version "$PROJECT_VERSION" \
		--commit "$COMMIT" --upstream "$UPSTREAM" --build-date "$BUILD_DATE"
fi
python3 - "$PAYLOAD" "$PROJECT_VERSION" "$COMMIT" "$QUICKBOOT" <<'PY'
import hashlib, json, os, sys
root, version, commit, quickboot = sys.argv[1:]
manifest = json.load(open(os.path.join(root, "linkSlot", "version.json"), encoding="utf-8"))
assert manifest["version"] == version, (manifest["version"], version)
assert manifest["commit"] == commit, (manifest["commit"], commit)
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
xz -T0 -3 -c "$IMG" > "$OUT"
sha256sum "$OUT" > "$OUT.sha256"
cat "$OUT.sha256"
