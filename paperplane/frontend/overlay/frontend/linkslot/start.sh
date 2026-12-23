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
set -u

. /lib/paperplane/common.sh

LOG_DIR="${PAPERPLANE_GAMES:-}/linkSlot/Logs"

log() {
	mkdir -p "$LOG_DIR" 2>/dev/null || return 0
	printf '%s start.sh: %s\n' "$(date '+%F %T')" "$*" >> "$LOG_DIR/startup.log" 2>/dev/null || true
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
export AGS_RUN=/run/linkslot
export AGS_CARD="$PAPERPLANE_GAMES"
export SLOT_PLATFORM=paperplane
export PAPERPLANE_REQUEST PAPERPLANE_RUN PAPERPLANE_BUILD_ID

# The device target comes from /etc/paperplane-device (read by slot-device) or
# from SLOT_DEVICE when the image was built for one device; no forks here.
mkdir -p "$AGS_RUN" 2>/dev/null || true

# First boot on an image whose BOOT partition carries the linkSlot card
# payload (linkslot/System, linkslot/linkSlot): GAMES is new and empty, so
# copy the payload over once.  Normal builds already have launch.sh on GAMES
# and skip this.
if [ ! -f "$SLOT_ROOT/System/linkSlot/shell/launch.sh" ]; then
	log "first boot on this card: copying the payload from BOOT:/linkslot"
	BOOT_MNT=/tmp/linkslot-boot
	if ! mkdir -p "$BOOT_MNT" 2>/dev/null; then
		log "cannot create $BOOT_MNT"
	else
		card_partition 1
		if [ -z "${PART_DEV:-}" ] || ! mount -t vfat -o ro,noatime "$PART_DEV" "$BOOT_MNT" 2>/dev/null; then
			log "cannot mount BOOT partition (${PART_DEV:-no partition})"
		else
			if [ -d "$BOOT_MNT/linkslot/System" ] && [ -d "$BOOT_MNT/linkslot/linkSlot" ]; then
				if cp -R "$BOOT_MNT/linkslot/System" "$SLOT_ROOT/" 2>/dev/null &&
					cp -R "$BOOT_MNT/linkslot/linkSlot" "$SLOT_ROOT/" 2>/dev/null; then
					chmod +x "$SLOT_ROOT/System/linkSlot/bin/"* "$SLOT_ROOT/System/linkSlot/shell/"*.sh 2>/dev/null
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

# GBA BIOS boot animation (design §4.9): PaperPlane has no baseos-boot-anim;
# the card-side helper draws the baked SBAN frames on fb0 (DRM fbdev
# emulation) and plays the WAV, then exits.  It returns at once when the
# animation is disabled, missing or unreadable, so it never blocks the boot.
BOOTANIM="$SLOT_ROOT/System/linkSlot/bin/slot-bootanim"
if [ -x "$BOOTANIM" ] && [ -r "$SLOT_ROOT/linkSlot/Config/boot_intro.conf" ]; then
	log "running slot-bootanim"
	"$BOOTANIM" --root "$SLOT_ROOT" </dev/null >/dev/null 2>&1 || log "slot-bootanim exited $?"
fi

log "handing over to launch.sh"
exec /bin/sh "$SLOT_ROOT/System/linkSlot/shell/launch.sh" "$@"
