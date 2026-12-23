#!/bin/sh
# On-device acceptance checks for linkSlot on PaperPlane (design §7).
#
# Run on the handheld after flashing a PaperPlane image built with this
# frontend (root, e.g. via adb shell):
#
#   sh /mnt/games/System/linkSlot/shell/../tools/device_acceptance.sh 2>/dev/null
#   # or copy this file to the card and: sh device_acceptance.sh
#
# Prints PASS/FAIL/INFO lines and a summary; exit 0 only when every required
# check passed.  Read-only: it never changes settings or starts services.
ROOT="${SLOT_ROOT:-/mnt/games}"
[ -d "$ROOT/System/linkSlot" ] || ROOT=/mnt/sdcard
SYS="${PAPERPLANE_SYS:-/sys}"
PROC="${PAPERPLANE_PROC:-/proc}"
ETC="${PAPERPLANE_ETC:-/etc}"
DEV="${PAPERPLANE_DEV:-/dev}"
PPWIFI="${PAPERPLANE_PPWIFI:-/lib/paperplane/ppwifi}"
PPBT="${PAPERPLANE_PPBT:-/lib/paperplane/ppbt}"
PPUPDATE="${PAPERPLANE_PPUPDATE:-/usr/sbin/ppupdate}"
HOSTAPD_BIN="${PAPERPLANE_HOSTAPD:-/usr/sbin/hostapd}"
LOGS="$ROOT/linkSlot/Logs"
N_PASS=0
N_FAIL=0

section() { printf '\n== %s\n' "$1"; }
pass() { N_PASS=$((N_PASS + 1)); printf 'PASS  %s\n' "$*"; }
fail() { N_FAIL=$((N_FAIL + 1)); printf 'FAIL  %s\n' "$*"; }
info() { printf 'INFO  %s\n' "$*"; }
have_exec() { [ -n "$1" ] && [ -x "$1" ]; }
first_line() { head -n 1 "$1" 2>/dev/null; }

section "platform"
if [ "${SLOT_PLATFORM:-}" = paperplane ] || [ -r "$ETC/paperplane-device" ]; then
	pass "PaperPlane environment (/etc/paperplane-device present or SLOT_PLATFORM=paperplane)"
else
	fail "not a PaperPlane session (no /etc/paperplane-device, SLOT_PLATFORM unset)"
fi
[ -r "$ETC/paperplane-device" ] && info "facts: $(head -n 20 "$ETC/paperplane-device" | tr '\n' ' ')"
[ -r "$ETC/paperplane-build-id" ] && info "build: $(first_line "$ETC/paperplane-build-id")"
info "kernel: $(uname -a)"
CMDLINE=$(cat "$PROC/cmdline" 2>/dev/null || true)
case " $CMDLINE " in
*" pp_screen=720x480 "*) pass "kernel cmdline pp_screen=720x480" ;;
*" pp_screen="*) info "kernel cmdline: $(printf '%s' "$CMDLINE" | sed -n 's/.*\(pp_screen=[^ ]*\).*/\1/p')" ;;
*) fail "kernel cmdline has no pp_screen word" ;;
esac
case " $CMDLINE " in *" frontend=linkslot "*) pass "frontend=linkslot on the kernel command line" ;; *) info "cmdline frontend word not linkslot" ;; esac

section "binaries and assets"
for f in bin/linkslot bin/slot-bootanim bin/linksave shell/launch.sh; do
	if [ -e "$ROOT/System/linkSlot/$f" ]; then
		pass "System/linkSlot/$f present"
	else
		[ "$f" = "bin/slot-bootanim" ] && info "bin/slot-bootanim missing (GBA BIOS boot animation unavailable)" || fail "System/linkSlot/$f missing"
	fi
done
for f in linkSlot/Config/boot_intro.conf linkSlot/Metadata/gba_boot.anim linkSlot/Metadata/gba_boot.wav; do
	[ -r "$ROOT/$f" ] && info "$f present" || info "$f absent"
done
if have_exec "$ROOT/System/linkSlot/bin/slot-bootanim"; then
	OUT=$("$ROOT/System/linkSlot/bin/slot-bootanim" --root "$ROOT" --info 2>&1 | head -n 1)
	info "slot-bootanim --info: $OUT"
fi

section "boot trace"
LATEST=""
for f in "$LOGS/slot.log" "$ROOT/slot.log"; do
	[ -r "$f" ] && LATEST="$f" && break
done
if [ -n "$LATEST" ]; then
	VER=$(grep -a -m1 'slot: version:' "$LATEST" 2>/dev/null || true)
	info "$LATEST: ${VER:-no version line}"
	UI=$(grep -a -m1 'slot: boot: first ui frame' "$LATEST" 2>/dev/null || true)
	[ -n "$UI" ] && pass "boot trace: $UI" || fail "no 'first ui frame' mark in $LATEST"
	BE=$(grep -a -m1 'slot: display backend' "$LATEST" 2>/dev/null || true)
	case "$BE" in
	*" kms"*) pass "display backend: kms (DRM/GBM)" ;;
	*" fbdev"*) info "display backend: fbdev (expected kms on PaperPlane): $BE" ;;
	*) info "no display backend line (older log?)" ;;
	esac
	PLAT=$(grep -a -m1 'slot: platform paperplane' "$LATEST" 2>/dev/null || true)
	[ -n "$PLAT" ] && pass "platform line: $PLAT" || info "no 'platform paperplane' line (older log?)"
	FR=$(grep -a -m1 'first game frame' "$LATEST" 2>/dev/null || true)
	[ -n "$FR" ] && info "resume path: $FR"
else
	info "no slot.log yet (boot the frontend once)"
fi
[ -r "$PROC/uptime" ] && info "uptime now: $(cat "$PROC/uptime")"

section "display (DRM)"
[ -d "$DEV/dri" ] && pass "/dev/dri present" || fail "/dev/dri missing"
[ -e "$DEV/dri/card0" ] && pass "/dev/dri/card0 present" || fail "/dev/dri/card0 missing"
[ -e "$DEV/fb0" ] && info "/dev/fb0 present (DRM fbdev emulation)" || info "/dev/fb0 missing (KMS surface still usable)"
for d in "$SYS"/class/drm/card*-*; do
	[ -d "$d" ] || continue
	info "connector ${d##*/}: status=$(first_line "$d/status") modes=$(head -n 3 "$d/modes" 2>/dev/null | tr '\n' ' ')"
done

section "power and peripherals"
for d in "$SYS"/class/power_supply/*; do
	[ -d "$d" ] || continue
	info "power_supply ${d##*/}: type=$(first_line "$d/type") capacity=$(first_line "$d/capacity") status=$(first_line "$d/status")"
done
for d in "$SYS"/class/backlight/*; do
	[ -d "$d" ] || continue
	info "backlight ${d##*/}: brightness=$(first_line "$d/brightness") max=$(first_line "$d/max_brightness")"
done
for d in "$SYS"/class/leds/*; do
	[ -d "$d" ] || continue
	info "led ${d##*/}: brightness=$(first_line "$d/brightness") max=$(first_line "$d/max_brightness")"
done
P=${SYS}/devices/system/cpu/cpufreq/policy0
[ -r "$P/scaling_available_frequencies" ] && info "cpufreq: $(first_line "$P/scaling_available_frequencies")" || info "cpufreq policy0 missing"
N=0
for d in "$SYS"/class/input/input*; do
	[ -d "$d" ] || continue
	N=$((N + 1))
	info "input ${d##*/}: $(first_line "$d/name")"
done
[ "$N" -gt 0 ] && pass "$N input devices" || fail "no input devices"

section "audio"
CARDS=$(cat "$PROC/asound/cards" 2>/dev/null | tr '\n' ' ')
[ -n "$CARDS" ] && { info "sound: $CARDS"; pass "ALSA cards listed"; } || fail "no /proc/asound/cards"
for d in "$PROC"/asound/card*; do
	[ -d "$d" ] || continue
	info "card ${d##*/}: id=$(first_line "$d/id")"
done

section "services and feature adapters"
if [ -x "$PPWIFI" ]; then
	W=$("$PPWIFI" status 2>/dev/null | grep '^state=' | head -n 1)
	info "ppwifi: $W"
else
	info "ppwifi missing"
fi
if [ -x "$PPBT" ]; then
	B=$("$PPBT" status 2>/dev/null | grep '^state=' | head -n 1)
	info "ppbt: $B"
else
	info "ppbt missing (no Bluetooth on this image)"
fi
if [ -x "$PPUPDATE" ]; then
	pass "ppupdate present (/usr/sbin/ppupdate)"
else
	fail "ppupdate missing"
fi
if [ -x "$ROOT/System/linkSlot/hostapd/sbin/hostapd" ]; then
	pass "bundled hostapd present (System/linkSlot/hostapd; Wi-Fi hotspot available)"
elif [ -x "$HOSTAPD_BIN" ] || [ -x "$ROOT/System/linkSlot/bin/hostapd" ]; then
	pass "hostapd present (Wi-Fi hotspot available)"
else
	info "hostapd absent (Wi-Fi hotspot unavailable; see paperplane/HOSTAPD.md)"
fi
if [ -r "$SYS/power/state" ] && grep -qw mem "$SYS/power/state"; then
	pass "suspend-to-RAM supported (/sys/power/state has mem)"
else
	info "suspend-to-RAM not offered by this kernel (/sys/power/state has no mem)"
fi
[ -x "$ROOT/System/linkSlot/hostapd/sbin/hostapd" ] && info "hostapd bundle libs: $(ls "$ROOT/System/linkSlot/hostapd/lib" 2>/dev/null | tr '\n' ' ')"
for s in slot-wifi.sh slot-bt.sh linkslot-link.sh slot-paperplane.sh; do
	[ -r "$ROOT/System/linkSlot/shell/$s" ] && pass "shell/$s present" || fail "shell/$s missing"
done

printf '\n== summary: %d passed, %d failed\n' "$N_PASS" "$N_FAIL"
[ "$N_FAIL" -eq 0 ]
