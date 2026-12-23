#!/bin/sh
# Collect everything the §7 / §9 acceptance report needs from a real device
# into one tarball, so the matrix can be filled without a dev session:
#
#   sh collect_device_evidence.sh [OUT_DIR]
#
# Run on the handheld after booting a paperplane-linkslot image (root; SSH
# shell, serial console or a card-side file manager).  Writes
# <OUT_DIR>/linkslot-paperplane-evidence-<device>-<time>.tar.gz containing:
#   acceptance-<device>.txt   device_acceptance.sh output (PASS/FAIL)
#   probe-<device>.txt        tools/probe-paperplane.sh output (/sys inventory)
#   slot.log + slot-startup-r2.log + slot.log.1 (if any)
#   dmesg.txt, cmdline.txt, uptime.txt
#   paperplane-device.txt, paperplane-build-id.txt
#   boot-record.txt           GAMES/PaperPlane/logs or BOOT logs (whichever exists)
#   boot-report.txt           boot-report.py output when python3 is available
#   bootanim-info.txt, hostapd-version.txt, files.txt (ls -l of app binaries)
OUT_DIR="${1:-${SLOT_ROOT:-/mnt/games}/linkSlot/Logs}"
ROOT="${SLOT_ROOT:-/mnt/games}"
[ -d "$ROOT/System/linkSlot" ] || ROOT=/mnt/sdcard
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
STAMP=$(date '+%Y%m%d-%H%M%S' 2>/dev/null || echo now)
DEVICE=$(sed -n "s/^PP_DEVICE_NAME='\(.*\)'$/\1/p" /etc/paperplane-device 2>/dev/null | head -n 1 | tr ' ' '_')
[ -n "$DEVICE" ] || DEVICE=$(uname -m)
STAGE=/tmp/linkslot-evidence-$$
mkdir -p "$STAGE" "$OUT_DIR" 2>/dev/null || true

# acceptance script + probe: prefer the copies on the card, fall back to HERE.
ACCEPT="$ROOT/System/linkSlot/tools/device_acceptance.sh"
[ -r "$ACCEPT" ] || ACCEPT="$HERE/device_acceptance.sh"
PROBE="$ROOT/System/linkSlot/tools/probe-paperplane.sh"
[ -r "$PROBE" ] || PROBE="$HERE/../../../tools/probe-paperplane.sh"
if [ -r "$ACCEPT" ]; then
	SLOT_ROOT="$ROOT" sh "$ACCEPT" > "$STAGE/acceptance-$DEVICE.txt" 2>&1 || true
else
	echo "device_acceptance.sh not found (copy it to the card)" > "$STAGE/acceptance-$DEVICE.txt"
fi
if [ -r "$PROBE" ]; then
	sh "$PROBE" > "$STAGE/probe-$DEVICE.txt" 2>&1 || true
else
	echo "probe-paperplane.sh not found" > "$STAGE/probe-$DEVICE.txt"
fi

LOGS="$ROOT/linkSlot/Logs"
for f in slot.log slot.log.1 startup.log startup.log.1 slot-startup-r2.log slot-session.log; do
	[ -r "$LOGS/$f" ] && cp "$LOGS/$f" "$STAGE/$f" 2>/dev/null
done
dmesg > "$STAGE/dmesg.txt" 2>/dev/null || true
cat /proc/cmdline > "$STAGE/cmdline.txt" 2>/dev/null || true
cat /proc/uptime > "$STAGE/uptime.txt" 2>/dev/null || true
cp /etc/paperplane-device "$STAGE/paperplane-device.txt" 2>/dev/null || true
cp /etc/paperplane-build-id "$STAGE/paperplane-build-id.txt" 2>/dev/null || true
for d in "$ROOT/PaperPlane/logs" "$ROOT/PaperPlane"; do
	if [ -d "$d" ] && ls "$d"/*.txt >/dev/null 2>&1; then
		cat "$d"/*.txt > "$STAGE/boot-record.txt" 2>/dev/null
		break
	fi
done
if command -v python3 >/dev/null 2>&1 && [ -r "$STAGE/slot.log" ]; then
	for py in "$ROOT/System/linkSlot/tools/boot-report.py" "$HERE/../../../tools/boot-report.py"; do
		if [ -r "$py" ]; then
			python3 "$py" "$STAGE/slot.log" > "$STAGE/boot-report.txt" 2>&1 || true
			break
		fi
	done
fi
BIN="$ROOT/System/linkSlot/bin"
if [ -x "$BIN/slot-bootanim" ]; then
	"$BIN/slot-bootanim" --root "$ROOT" --info > "$STAGE/bootanim-info.txt" 2>&1 || true
fi
for h in "$ROOT/System/linkSlot/hostapd/sbin/hostapd" /usr/sbin/hostapd; do
	if [ -x "$h" ]; then
		LD_LIBRARY_PATH="$ROOT/System/linkSlot/hostapd/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
			"$h" -v > "$STAGE/hostapd-version.txt" 2>&1 || true
		break
	fi
done
ls -l "$BIN" "$ROOT/System/linkSlot/shell" "$ROOT/System/linkSlot/hostapd/sbin" \
	> "$STAGE/files.txt" 2>&1 || true
ls -l /sys/class/drm/*/status /sys/power/state > "$STAGE/sysfs-extra.txt" 2>&1 || true
cat /sys/class/drm/*/status /sys/power/state >> "$STAGE/sysfs-extra.txt" 2>&1 || true

TAR="$OUT_DIR/linkslot-paperplane-evidence-$DEVICE-$STAMP.tar.gz"
if tar -czf "$TAR" -C "$STAGE" . 2>/dev/null; then
	echo "evidence written: $TAR"
else
	echo "tar failed; evidence kept in $STAGE"
	exit 1
fi
rm -rf "$STAGE" 2>/dev/null || true
