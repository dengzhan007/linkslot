#!/bin/sh
# linkSlot on PaperPlane: mount GAMES and hand over to the card-side launcher.
#
# PaperPlane's /lib/paperplane/boot.sh runs this file as
# /frontend/linkslot/start.sh in a session of its own, with PAPERPLANE_GAMES,
# PAPERPLANE_REQUEST, PAPERPLANE_RUN and PAPERPLANE_BUILD_ID in the
# environment.  The application itself stays on GAMES (`System/linkSlot/**`,
# `linkSlot/**`, `Games/**`), so the card layout and the zip-based app update
# keep working.
#
# Rules from PaperPlane's frontend contract: nothing is written to the
# read-only root; GAMES is not mounted by the system, so mount_games does it;
# poweroff/reboot go through $PAPERPLANE_REQUEST (handled by linkslot itself),
# never through the poweroff/reboot commands.
#
# Every log linkSlot writes lives under <GAMES>/linkSlot/Logs (this script's
# startup.log, the launcher's slot.log/slot-session.log/slot-startup-r2.log,
# the app's linkSlot.log and the shell helpers' logs).
#
# PaperPlane's own full boot record (GAMES/PaperPlane/logs/system-*.txt/csv)
# is requested through its supported Diagnostic logs switch, unless the card
# carries linkSlot/Config/boot_log.off for an uninstrumented timing run.
set -u

# Ensure only the green power LED is on and the red status LED is off.
# Mainline sun50i-h700-anbernic-rg35xx-2024.dts mislabels PI11 (red) as
# "green:status", so never match "*green*" blindly.
for _led in /sys/class/leds/*; do
	[ -w "$_led/brightness" ] || continue
	case "${_led##*/}" in
	*red* | *lowpwr* | *:status) echo 0 > "$_led/brightness" 2>/dev/null || true ;;
	*:power)
		_max=$(cat "$_led/max_brightness" 2>/dev/null || echo 1)
		echo "${_max:-1}" > "$_led/brightness" 2>/dev/null || true
		;;
	esac
done

# Pre-load Panfrost in parallel with GAMES mount.
if [ -d /lib/modules ] && [ ! -e /dev/dri/renderD128 ]; then
	(/bin/busybox modprobe panfrost || modprobe panfrost) >/dev/null 2>&1 &
fi
. /lib/paperplane/common.sh

LOG_DIR="${PAPERPLANE_GAMES:-}/linkSlot/Logs"

log() {
	# common.sh owns uptime_now and stores the value in UPTIME_NOW.  Never
	# shadow it: mount_games calls mark, which reads UPTIME_NOW under set -u.
	uptime_now
	mkdir -p "$LOG_DIR" 2>/dev/null || return 0
	printf '%s uptime=%s start.sh: %s\n' "$(date '+%F %T')" "${UPTIME_NOW:-0}" "$*" >> "$LOG_DIR/startup.log" 2>/dev/null || true
}

# GAMES is /dev/mmcblk0p3, normally mounted at /mnt/games.  A failure is a
# "cannot start" (78) with a reason: PaperPlane prints the reason on the
# failure screen, which beats a bare exit code when the card is bad.
cannot_start() {
	# PaperPlane reads $PAPERPLANE_RUN/frontend_reason after a 78 exit (shown
	# on the failure screen); keep the same line in linkSlot/Logs when GAMES
	# is writable so one directory has the reason afterwards too.
	[ -n "${PAPERPLANE_RUN:-}" ] && printf '%s\n' "$1" > "$PAPERPLANE_RUN/frontend_reason" 2>/dev/null
	if mkdir -p "$LOG_DIR" 2>/dev/null; then
		printf '%s cannot start: %s\n' "$(date '+%F %T')" "$1" >> "$LOG_DIR/slot.log" 2>/dev/null
		# vfat GAMES is not mounted with sync; keep the line on the card.
		sync 2>/dev/null || true
	fi
	echo "linkslot: cannot start: $1" >&2
	exit 78
}
mount_games || cannot_start "GAMES partition could not be mounted (mount_games failed)"
# start.sh's own lines describe this boot only; keep the previous boot as .1.
if mkdir -p "$LOG_DIR" 2>/dev/null; then
	[ -f "$LOG_DIR/startup.log" ] && mv -f "$LOG_DIR/startup.log" "$LOG_DIR/startup.log.1" 2>/dev/null
	: > "$LOG_DIR/startup.log" 2>/dev/null
fi
log "GAMES mounted at $PAPERPLANE_GAMES"

export SLOT_ROOT="$PAPERPLANE_GAMES"

# Fast-Resume boots straight into OpenGL/KMS without the early software shelf,
# and `gbm_create_device()` cold-loads ~20.2 MB of `libgallium-*.so` from the
# same SD card as the ROM (~1.7-2.2 s when demand-paged concurrently with ROM
# reads).  Pre-read the Mesa/DRM shared libraries sequentially into the page
# cache in the background while `launch.sh` and `linkslot` start up; skip on
# normal shelf boots (which defer Mesa until after Frame 1) and when opted out.
if [ "${SLOT_MESA_READAHEAD:-0}" != 1 ] &&
	[ ! -e "$SLOT_ROOT/linkSlot/Config/mesa_readahead.off" ] &&
	[ ! -f "$SLOT_ROOT/linkSlot/Metadata/fast_resume.guard" ] &&
	[ -f "$SLOT_ROOT/linkSlot/Config/slot.state" ]; then
	_fr_cart=""
	_fr_plat=""
	{ read -r _fr_cart && read -r _fr_plat; } < "$SLOT_ROOT/linkSlot/Config/slot.state" 2>/dev/null || true
	case "$_fr_cart:$_fr_plat" in
	cart=?*:cart_platform=?*)
		_mesa_libs=""
		for _so in \
			/usr/lib/aarch64-linux-gnu/libgallium-*.so \
			/usr/lib/aarch64-linux-gnu/libEGL_mesa.so.0 \
			/usr/lib/aarch64-linux-gnu/gbm/dri_gbm.so \
			/usr/lib/aarch64-linux-gnu/libgbm.so.1 \
			/usr/lib/aarch64-linux-gnu/libdrm.so.2; do
			[ -f "$_so" ] && _mesa_libs="$_mesa_libs $_so"
		done
		if [ -n "$_mesa_libs" ]; then
			# shellcheck disable=SC2086
			cat $_mesa_libs >/dev/null 2>&1 &
			export SLOT_MESA_READAHEAD=1
			log "fast-resume: mesa readahead started"
		fi
		;;
	esac
fi
export AGS_RUN=/run/linkslot
export AGS_CARD="$PAPERPLANE_GAMES"
export SLOT_PLATFORM=paperplane
export PAPERPLANE_REQUEST PAPERPLANE_RUN PAPERPLANE_BUILD_ID

# PaperPlane's logger treats $PAPERPLANE_RUN/diag as the "Diagnostic logs"
# setting and writes a full startup record after the first frame.  linkSlot
# replaces the system menu that normally creates it, so request the record
# here: every normal boot then leaves PaperPlane/logs/system-<n>.txt and .csv
# on GAMES for the Web export.  A persistent marker provides an opt-out for
# production timing runs, where even the post-first-frame logger work is
# unwanted.
if [ -n "${PAPERPLANE_RUN:-}" ] && [ -d "$PAPERPLANE_RUN" ]; then
	if [ -e "$SLOT_ROOT/linkSlot/Config/boot_log.off" ]; then
		log "PaperPlane boot record disabled by linkSlot/Config/boot_log.off"
	elif : > "$PAPERPLANE_RUN/diag" 2>/dev/null; then
		log "PaperPlane boot record requested ($PAPERPLANE_RUN/diag)"
	else
		log "PaperPlane boot record request failed: cannot create $PAPERPLANE_RUN/diag"
	fi
fi

# The device target comes from /etc/paperplane-device (read by slot-device) or
# from SLOT_DEVICE when the image was built for one device; no forks here.
mkdir -p "$AGS_RUN" 2>/dev/null || true

# M1 fast-boot control directory.  It lives only on tmpfs: the small startup
# layer never writes the card.  Clear only this dedicated subdirectory (the
# same run directory also holds linkdock state).  Export the path before the
# optional GBA BIOS animation: when that animation really draws, it leaves
# bootanim.played here and we do not layer the quick splash over its tail.
QB_RUN=/run/linkslot/quickboot
if [ -n "${PAPERPLANE_RUN:-}" ]; then
	rm -rf "$QB_RUN" 2>/dev/null || true
	if mkdir -p "$QB_RUN" 2>/dev/null; then
		SLOT_QUICKBOOT_DIR="$QB_RUN"
		export SLOT_QUICKBOOT_DIR
	fi
fi

# First boot on an image whose BOOT partition carries the linkSlot card
# payload (linkslot/System, linkslot/linkSlot): GAMES is new and empty, so
# copy the payload over once.  Normal builds already have launch.sh on GAMES
# and skip this.
if [ ! -f "$SLOT_ROOT/System/linkSlot/shell/launch.sh" ]; then
	log "first boot on this card: installing payload from BOOT"
	printf '\n Installing linkSlot...\n' >> "${TTY:-/dev/tty0}" 2>/dev/null || true
	BOOT_MNT=/tmp/linkslot-boot
	if ! mkdir -p "$BOOT_MNT" 2>/dev/null; then
		log "cannot create $BOOT_MNT"
	else
		card_partition 1
		if [ -z "${PART_DEV:-}" ] || ! mount -t vfat -o ro,noatime "$PART_DEV" "$BOOT_MNT" 2>/dev/null; then
			log "cannot mount BOOT partition (${PART_DEV:-no partition})"
		else
			if [ -f "$BOOT_MNT/linkslot.tar" ]; then
				tar -xof "$BOOT_MNT/linkslot.tar" -C "$SLOT_ROOT" 2>/dev/null || true
				if [ -f "$SLOT_ROOT/System/linkSlot/shell/launch.sh" ]; then
					chmod +x "$SLOT_ROOT/System/linkSlot/bin/"* "$SLOT_ROOT/System/linkSlot/shell/"*.sh 2>/dev/null || true
					log "payload extracted from BOOT:/linkslot.tar"
				else
					log "payload tar extract failed"
				fi
			elif [ -d "$BOOT_MNT/linkslot/System" ] && [ -d "$BOOT_MNT/linkslot/linkSlot" ]; then
				if cp -R "$BOOT_MNT/linkslot/System" "$SLOT_ROOT/" 2>/dev/null &&
					cp -R "$BOOT_MNT/linkslot/linkSlot" "$SLOT_ROOT/" 2>/dev/null; then
					chmod +x "$SLOT_ROOT/System/linkSlot/bin/"* "$SLOT_ROOT/System/linkSlot/shell/"*.sh 2>/dev/null || true
					log "payload copied from BOOT:/linkslot"
				else
					log "payload copy failed"
				fi
			else
				log "BOOT:/linkslot payload missing"
			fi
			umount "$BOOT_MNT" 2>/dev/null
		fi
	fi
	mkdir -p "$SLOT_ROOT/Games" "$SLOT_ROOT/linkSlot/Logs" 2>/dev/null || true
fi

[ -f "$SLOT_ROOT/System/linkSlot/shell/launch.sh" ] ||
	cannot_start "linkSlot payload missing on GAMES (BOOT:/linkslot copy failed?)"

# GBA BIOS boot animation is rendered directly inside `slot` (PaperPlaneIntroPlayer)
# with full shader, color-correction, mask, aspect-fit fill, and ALSA support.
# Suppress the static quickboot splash when GBA BIOS mode is enabled and baked
# so the static logo never flashes ahead of the BIOS animation.
if [ -f "$SLOT_ROOT/linkSlot/Metadata/gba_boot.anim" ] &&
	grep -Eq '^[[:space:]]*mode[[:space:]]*=[[:space:]]*gba_bios([[:space:]]|$)' \
		"$SLOT_ROOT/linkSlot/Config/boot_intro.conf" 2>/dev/null; then
	[ -d "$QB_RUN" ] && : > "$QB_RUN/bootanim.played" 2>/dev/null || true
fi

# M1 display-only fast splash: prefer the tiny binary on the read-only rootfs;
# the card-side path is a development/older-image fallback.  Launch it beside
# the binary warm-up and full frontend, never wait for it to paint.  Missing or
# unsupported fb0 is harmless: linkslot simply starts without a helper.
# Keep the GBA BIOS tail intact and honor both runtime rollback switches.
QUICKBOOT=/frontend/linkslot/bin/slot-quickboot
[ -x "$QUICKBOOT" ] || QUICKBOOT="$SLOT_ROOT/System/linkSlot/bin/slot-quickboot"
if [ -n "${PAPERPLANE_RUN:-}" ] &&
	[ "${SLOT_QUICKBOOT:-1}" != 0 ] &&
	[ ! -e "$SLOT_ROOT/linkSlot/Config/fastboot.off" ] &&
	[ ! -e "$QB_RUN/bootanim.played" ] &&
	[ -d "$QB_RUN" ] &&
	[ -x "$QUICKBOOT" ]; then
	"$QUICKBOOT" --root "$SLOT_ROOT" --run-dir "$QB_RUN" --protocol 1 \
		</dev/null >/dev/null 2>&1 &
fi

log "handing over to launch.sh"
exec /bin/sh "$SLOT_ROOT/System/linkSlot/shell/launch.sh" "$@"
