#!/bin/sh
# Collect the kernel/userland facts linkSlot needs on a PaperPlane device.
#
# Runs on the handheld (BusyBox ash, PaperPlane rootfs) or on any Linux host
# pointed at a mounted root.  Read-only; only uses BusyBox applets PaperPlane
# guarantees (cat, ls, head, tr, grep, uname) plus shell builtins.
#
#   sh tools/probe-paperplane.sh > probe.txt
#
# The output answers the open questions in doc/paperplane-port-design.md §9:
# device name, power supplies, backlight, LEDs, cpufreq, input nodes, ALSA
# cards, DRM connectors, pp_screen and the libdrm/libgbm/Mesa presence.

ROOT="${PAPERPLANE_ROOT:-}"
SYS="$ROOT/sys"
PROC="$ROOT/proc"
DEV="$ROOT/dev"
ETC="$ROOT/etc"

say() { printf '%s\n' "$*"; }
section() { say ""; say "== $1"; }
show() {
	[ -f "$1" ] || { say "$1: <missing>"; return; }
	say "$1: $(head -n 3 "$1" | tr '\n' ' ')"
}

section "identity"
say "uname: $(uname -a 2>/dev/null)"
show "$ETC/paperplane-device"
show "$ETC/paperplane-build-id"
show "$ETC/baseos-release"
show "$PROC/cmdline"
show "$PROC/uptime"

section "memory"
show "$PROC/meminfo"

section "power_supply"
for d in "$SYS"/class/power_supply/*; do
	[ -d "$d" ] || continue
	say "supply: ${d##*/}"
	for f in type status capacity online present voltage_now current_now; do
		[ -r "$d/$f" ] && say "  $f: $(head -n 1 "$d/$f" 2>/dev/null)"
	done
done

section "backlight"
for d in "$SYS"/class/backlight/*; do
	[ -d "$d" ] || continue
	say "backlight: ${d##*/} brightness=$(head -n 1 "$d/brightness" 2>/dev/null) max=$(head -n 1 "$d/max_brightness" 2>/dev/null)"
done

section "leds"
for d in "$SYS"/class/leds/*; do
	[ -d "$d" ] || continue
	say "led: ${d##*/} brightness=$(head -n 1 "$d/brightness" 2>/dev/null) max=$(head -n 1 "$d/max_brightness" 2>/dev/null)"
done

section "cpufreq"
for p in "$SYS"/devices/system/cpu/cpufreq/policy*; do
	[ -d "$p" ] || continue
	say "policy: ${p##*/}"
	for f in scaling_available_frequencies scaling_available_governors scaling_governor scaling_min_freq scaling_max_freq cpuinfo_max_freq; do
		[ -r "$p/$f" ] && say "  $f: $(head -n 1 "$p/$f" 2>/dev/null)"
	done
done

section "input"
for d in "$SYS"/class/input/input*; do
	[ -d "$d" ] || continue
	say "input: ${d##*/} name=$(head -n 1 "$d/name" 2>/dev/null) ev=$(head -n 1 "$d/capabilities/ev" 2>/dev/null) key=$(head -n 1 "$d/capabilities/key" 2>/dev/null) abs=$(head -n 1 "$d/capabilities/abs" 2>/dev/null)"
done

section "sound"
show "$PROC/asound/cards"
for d in "$PROC"/asound/card*; do
	[ -d "$d" ] || continue
	say "card dir: ${d##*/} id=$(head -n 1 "$d/id" 2>/dev/null)"
done

section "drm"
for d in "$SYS"/class/drm/card*-*; do
	[ -d "$d" ] || continue
	say "connector: ${d##*/} status=$(head -n 1 "$d/status" 2>/dev/null)"
	[ -r "$d/modes" ] && say "  modes: $(head -n 4 "$d/modes" | tr '\n' ' ')"
done
say "dri nodes: $(ls "$DEV/dri" 2>/dev/null | tr '\n' ' ')"

section "fb0"
show "$SYS/class/graphics/fb0/mode"
show "$SYS/class/graphics/fb0/virtual_size"

section "libraries"
for lib in libEGL.so.1 libGLESv2.so.2 libdrm.so.2 libgbm.so.1 libasound.so.2; do
	found=""
	for dir in "$ROOT/usr/lib/aarch64-linux-gnu" "$ROOT/lib/aarch64-linux-gnu" "$ROOT/usr/lib" "$ROOT/lib"; do
		[ -e "$dir/$lib" ] && found="$dir/$lib"
	done
	say "$lib: ${found:-<missing>}"
done
