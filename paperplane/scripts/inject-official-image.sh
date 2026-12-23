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
#                  i.e. the linkSlot card package) into /linkslot/; the injected
#                  start.sh copies it to the new GAMES partition on first boot.
# QUICKBOOT_BIN should be the quickboot-profile slot-quickboot binary.  Without
# it the image still boots (start.sh falls back to the card-side development
# copy), but the faster read-only-rootfs startup layer is unavailable.
# Needs xz, e2fsprogs (debugfs, e2fsck), mtools, python3, sed.  Run on Linux
# (e.g. a debian:trixie-slim --platform linux/arm64 container).
set -eu
[ $# -eq 4 ] || [ $# -eq 5 ] || {
	echo "usage: $0 BASE.img.xz OUT.img.xz START_SH PAYLOAD_DIR [QUICKBOOT_BIN]" >&2
	exit 2
}
BASE=$1
OUT=$2
START=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
PAYLOAD=$(cd "$4" && pwd)
QUICKBOOT=""
if [ $# -eq 5 ]; then
	QUICKBOOT=$(cd "$(dirname "$5")" && pwd)/$(basename "$5")
	[ -s "$QUICKBOOT" ] || { echo "quickboot binary missing: $QUICKBOOT" >&2; exit 2; }
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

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
rc=0
e2fsck -fy "$TMP/system-a.ext4" >/dev/null 2>&1 || rc=$?
[ "$rc" -le 1 ] || { echo "e2fsck failed rc=$rc" >&2; exit 1; }

mcopy -i "$TMP/boot.fat" -s "$PAYLOAD" ::/linkslot

python3 - "$IMG" "$TMP" <<'PY'
import os, sys
img, tmp = sys.argv[1], sys.argv[2]
with open(img, 'r+b') as f:
    for tag in ('boot.fat', 'system-a.ext4'):
        off = int(open(os.path.join(tmp, tag + '.off')).read())
        f.seek(off)
        f.write(open(os.path.join(tmp, tag), 'rb').read())
PY

mkdir -p "$(dirname "$OUT")"
xz -T0 -3 -c "$IMG" > "$OUT"
sha256sum "$OUT" > "$OUT.sha256"
cat "$OUT.sha256"
