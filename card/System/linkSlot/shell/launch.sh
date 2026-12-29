#!/bin/sh
# PaperPlane-only card launcher (invoked by /frontend/linkslot/start.sh).
# PaperPlane's boot.sh supervises this script's exit status and owns poweroff/reboot
# (we write $PAPERPLANE_REQUEST and exit 0; see paperplane boot contract).
SD="${SLOT_ROOT:-/mnt/games}"
SYS="$SD/System/linkSlot"
RUN="${AGS_RUN:-/run}"
LOGS="$SD/linkSlot/Logs"
SLOT_BIN="$SYS/bin/linkslot"
LINKDOCK_RUN_DIR="${LINKDOCK_RUN_DIR:-$RUN/linkdock}"
REQUEST="$RUN/linkdock.request"
APP_REQUEST="$RUN/linkslot-app.request"
HOSTMODE_EXIT=75
APP_EXIT=74
# Tells slot that this launcher understands the app-cartridge handoff
# (exit 74 + $APP_REQUEST -> `linkslot --supervise-app`).
export SLOT_APP_HANDOFF=1

export SLOT_PLATFORM=paperplane
export PAPERPLANE_RUN PAPERPLANE_REQUEST PAPERPLANE_BUILD_ID
export SLOT_ROOT="$SD" LINKDOCK_RUN_DIR
export HOME="$SD/linkSlot"
mkdir -p "$HOME" "$RUN" "$LOGS" 2>/dev/null || true
read -r BOOT_START_UP _ < /proc/uptime 2>/dev/null || BOOT_START_UP=0

DIAG="$LOGS/slot-startup-r2.log"

log() {
	echo "$(date '+%F %T') $*" >> "$LOGS/slot-session.log" 2>/dev/null
}

req_val() {
	sed -n "s/^$1=//p" "$REQUEST" 2>/dev/null | tail -n 1
}

app_req_val() {
	sed -n "s/^$1=//p" "$APP_REQUEST" 2>/dev/null | tail -n 1
}

# Keep the last 5 boots of slot.log (slot.log + .1..4) so multi-boot
# timing runs retain both fast and slow boot traces for comparison.
rotate_slot_logs() {
	for _n in 3 2 1; do
		_next=$((_n + 1))
		[ -f "$LOGS/slot.log.$_n" ] && mv -f "$LOGS/slot.log.$_n" "$LOGS/slot.log.$_next"
	done
	[ -f "$LOGS/slot.log" ] && mv -f "$LOGS/slot.log" "$LOGS/slot.log.1"
}

# Keep Mesa's disk shader cache off the FAT32 GAMES partition (HOME=$SD/linkSlot):
# linkSlot already caches compiled GL programs via GL_OES_get_program_binary in
# Metadata/glcache, and letting Mesa open/validate mesa_shader_cache* on FAT32
# adds ~1.6 s inside gbm_create_device() on warm boots.
export MESA_SHADER_CACHE_DISABLE=true
export XDG_CACHE_HOME=/tmp/linkslot-cache
if [ -f "$RUN/slotlink.session" ]; then
	sh "$SYS/shell/linkslot-link.sh" link down > /dev/null 2>&1 || true
fi
rotate_slot_logs
read -r _up _ < /proc/uptime 2>/dev/null || _up=0
printf 'slot zh-lcd4-r2 launcher (paperplane)\nstart=%s exec=%s root=%s build=%s\n' \
	"$BOOT_START_UP" "$_up" "$SD" "${PAPERPLANE_BUILD_ID:-unknown}" > "$DIAG" 2>/dev/null

while :; do
	echo "r2 launcher: starting linkSlot on PaperPlane; details in Logs/slot-startup-r2.log" > "$LOGS/slot.log"
	# The exit code is linkSlot's own: 0 normal, 78 cannot run, anything
	# else makes PaperPlane restart and fall back to its failure screen.
	# 74 is the app-cartridge handoff and 75 the TV host-mode handoff.
	status=0
	"$SLOT_BIN" "$@" >> "$LOGS/slot.log" 2>&1 || status=$?
	if [ "$status" -eq 0 ] && [ -n "${PAPERPLANE_REQUEST:-}" ]; then
		# Exit 0 means "done": PaperPlane expects poweroff/reboot (or the
		# menu request) in the request file.  A clean exit without one is
		# a bug on our side; say so with 78 + reason instead of letting
		# PaperPlane loop three times and print a bare "last rc=0".
		request="$(cat "$PAPERPLANE_REQUEST" 2>/dev/null)"
		case "$request" in
		poweroff | reboot | menu) ;;
		*)
			msg="linkslot exited 0 without a poweroff/reboot request"
			log "$msg; reporting cannot-start"
			printf '%s\n' "$msg" >> "$LOGS/slot.log" 2>/dev/null
			printf '%s\n' "$msg" > "${PAPERPLANE_RUN:-/run/paperplane}/frontend_reason" 2>/dev/null
			status=78
			;;
		esac
	fi
	if [ "$status" -eq "$APP_EXIT" ] && [ -f "$APP_REQUEST" ]; then
		# App cartridge handoff: run the one-shot supervisor (draws the
		# launch card, spawns the app, forwards the control socket, reaps
		# the process group, writes the result), then relaunch the shelf.
		# Do NOT remove $APP_REQUEST here: --supervise-app reads and consumes
		# it itself.
		app="$(app_req_val app)"
		root="$(app_req_val root)"
		[ -n "$root" ] || root="$SD"
		log "app handoff app=$app root=$root (paperplane)"
		"$SLOT_BIN" --supervise-app --root "$root" >> "$LOGS/slot.log" 2>&1 || true
		log "app session finished; relaunching handheld linkSlot (paperplane)"
		rotate_slot_logs
		continue
	fi
	if [ "$status" -eq "$HOSTMODE_EXIT" ] && [ -f "$REQUEST" ]; then
		ui="$(req_val ui)"
		case "$ui" in auto | gba | testcard) ;; *) ui="auto" ;; esac
		hold="$(req_val hold_seconds)"
		case "$hold" in '' | *[!0-9]*) hold="" ;; esac
		root="$(req_val root)"
		[ -n "$root" ] || root="$SD"
		log "hostmode handoff ui=$ui root=$root (paperplane)"
		# `--host` takes its settings on the command line, not from $REQUEST.
		rm -f "$REQUEST"
		if [ "$ui" = "testcard" ]; then
			[ -n "$hold" ] || hold=15
			"$SLOT_BIN" --host --ui testcard --hold "$hold" --root "$root" --json >> "$LOGS/slot.log" 2>&1 || true
		else
			"$SLOT_BIN" --host --ui "$ui" --root "$root" --json >> "$LOGS/slot.log" 2>&1 || true
		fi
		log "hostmode finished; relaunching handheld linkSlot (paperplane)"
		rotate_slot_logs
		continue
	fi
	if [ "$status" -ne 0 ]; then
		printf '%s launcher: linkslot exit=%s\n' "$(date '+%F %T')" "$status" >> "$LOGS/slot.log" 2>/dev/null
		# GAMES is vfat mounted without sync: flush the log tail before
		# PaperPlane shows its failure screen.
		sync 2>/dev/null || true
	fi
	exit "$status"
done
