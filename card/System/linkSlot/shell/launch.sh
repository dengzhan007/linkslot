#!/bin/sh
SD="${SLOT_ROOT:-/mnt/sdcard}"
SYS="$SD/System/linkSlot"
RUN="${AGS_RUN:-/run}"
LOGS="$SD/linkSlot/Logs"
SESSION_MAX=65536
SLOT_BIN="$SYS/bin/linkslot"
LINKDOCK_RUN_DIR="${LINKDOCK_RUN_DIR:-$RUN/linkdock}"
LINKDOCK_ACTIVE="${LINKDOCK_ACTIVE:-$(dirname "$LINKDOCK_RUN_DIR")/linkdock.active}"
LOADER="${LINKS_LOADER:-/lib/ld-linux-aarch64.so.1}"
REQUEST="$RUN/linkdock.request"
APP_REQUEST="$RUN/linkslot-app.request"
LINK_STATE="$LINKDOCK_RUN_DIR/state.json"
HOSTMODE_EXIT=75
APP_EXIT=74
# Tells slot that this launcher understands the app-cartridge handoff
# (exit 74 + $APP_REQUEST -> `linkslot --supervise-app`). Without it slot
# refuses to hand off instead of being mistaken for a crash by an old launcher.
export SLOT_APP_HANDOFF=1

# PaperPlane runs this script from /frontend/linkslot/start.sh with
# PAPERPLANE_RUN / PAPERPLANE_REQUEST in the environment; the BaseOS launcher
# sets neither.  On PaperPlane the system owns poweroff/reboot (the frontend
# writes $PAPERPLANE_REQUEST and exits) and supervises our exit status.
PAPERPLANE=0
case "${PAPERPLANE_RUN:-}" in ?*) PAPERPLANE=1 ;; esac
[ -n "${PAPERPLANE_REQUEST:-}" ] && PAPERPLANE=1
[ "${SLOT_PLATFORM:-}" = "paperplane" ] && PAPERPLANE=1
if [ "$PAPERPLANE" = 1 ]; then
	export SLOT_PLATFORM=paperplane PAPERPLANE_RUN PAPERPLANE_REQUEST PAPERPLANE_BUILD_ID
fi

export SLOT_ROOT="$SD"
export LINKDOCK_RUN_DIR LINKDOCK_ACTIVE
export HOME="$SD/linkSlot"
mkdir -p "$HOME" "$RUN" "$LOGS" 2>/dev/null || true
read -r BOOT_START_UP _ < /proc/uptime 2>/dev/null || BOOT_START_UP=0

DIAG="$LOGS/slot-startup-r2.log"
boot_trace() {
    read -r up _ < /proc/uptime 2>/dev/null || up=0
    printf '%s uptime=%s launcher: %s\n' "$(date '+%F %T')" "$up" "$*" >> "$DIAG"
}

# Size in bytes of a file via `ls -l`; PaperPlane's BusyBox has no `wc`.
# Prints 0 when the file or the field is missing or not a number.
file_size() {
	line=$(ls -l "$1" 2>/dev/null) || { echo 0; return; }
	set -- $line
	shift 4
	size="${1:-0}"
	case $size in
	'' | *[!0-9]*) size=0 ;;
	esac
	echo "$size"
}

if [ "$PAPERPLANE" != 1 ]; then
	for f in slot.log slot.log.1 slot-session.log slot-session.log.1 slot-card.log slot-startup-r2.log slot-library.log ags-shutdown-trace.log input-trace.log; do
		[ -f "$SD/$f" ] && mv -f "$SD/$f" "$LOGS/$f"
	done
	: > "$DIAG"
	boot_trace "start (captured uptime=$BOOT_START_UP paperplane=$PAPERPLANE)"
	boot_trace "log move done"
	size=$(file_size "$LOGS/slot-session.log")
	[ "$size" -gt "$SESSION_MAX" ] && mv -f "$LOGS/slot-session.log" "$LOGS/slot-session.log.1"
	boot_trace "log rotation done"
fi

log() {
	echo "$(date '+%F %T') $*" >> "$LOGS/slot-session.log" 2>/dev/null
}

# Warm the pages the dynamic loader needs instead of reading the whole binary.
#
# A full sequential `dd` of the now ~45 MB binary cost ~1.9 s on the H700
# (23.5 MB/s exFAT, measured in the v1.3.15 startup trace) before ld-linux even
# started.  The loader only needs the ELF header/program headers at the front
# and the `.got`/`.data` tail for relocations at exec time, so read those two
# bounded ranges and let the rest fault in lazily.
warm_binary() {
	boot_trace "pre-read binary start"
	[ -f "$SLOT_BIN" ] || { boot_trace "pre-read binary missing"; return 0; }
	if [ "${PAPERPLANE:-0}" = 1 ]; then
		boot_trace "pre-read binary done (skipped on paperplane)"
		return 0
	fi
	size=$(file_size "$SLOT_BIN")
	if [ "$size" -gt 0 ]; then
		dd if="$SLOT_BIN" of=/dev/null bs=1048576 count=1 2>/dev/null
		if [ "$size" -gt 5242880 ]; then
			blocks=$(( (size + 1048575) / 1048576 ))
			skip=$(( blocks - 4 ))
			[ "$skip" -lt 1 ] && skip=1
			dd if="$SLOT_BIN" of=/dev/null bs=1048576 skip="$skip" count=4 2>/dev/null
		fi
	fi
	boot_trace "pre-read binary done"
}

run_slot() {
    [ -f "$SLOT_BIN" ] || return 127
    "$LOADER" "$SLOT_BIN" "$@" >> "$LOGS/slot.log" 2>&1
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

# ---------------------------------------------------------------- PaperPlane --
# One exec, no marker polling: PaperPlane's boot.sh supervises the frontend's
# exit status itself.  The LED/lid helper loops are BaseOS-only (they talk to
# the vendor power-supply node) and are not started here.
if [ "$PAPERPLANE" = 1 ]; then
	# Keep Mesa's disk shader cache off the FAT32 GAMES partition (HOME=$SD/linkSlot):
	# linkSlot already caches compiled GL programs via GL_OES_get_program_binary in
	# Metadata/glcache, and letting Mesa open/validate mesa_shader_cache* on FAT32
	# adds ~1.6 s inside gbm_create_device() on warm boots.
	export MESA_SHADER_CACHE_DISABLE=true
	export XDG_CACHE_HOME=/tmp/linkslot-cache
	if [ -f "$RUN/slotlink.session" ]; then
		sh "$SYS/shell/linkslot-link.sh" link down > /dev/null 2>&1
	fi
	rotate_slot_logs
	read -r _up _ < /proc/uptime 2>/dev/null || _up=0
	printf 'slot zh-lcd4-r2 launcher (paperplane)\nstart=%s exec=%s root=%s build=%s\n' \
		"$BOOT_START_UP" "$_up" "$SD" "${PAPERPLANE_BUILD_ID:-unknown}" > "$DIAG" 2>/dev/null
	while :; do
		echo "r2 launcher: starting linkSlot on PaperPlane; details in Logs/slot-startup-r2.log" > "$LOGS/slot.log"
		# The exit code is linkSlot's own: 0 normal, 78 cannot run, anything
		# else makes PaperPlane restart and fall back to its failure screen.
		# 75 with a request file is the TV host-mode handoff: run `--host` on
		# the HDMI DRM output, then relaunch the handheld frontend.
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
			app="$(app_req_val app)"
			root="$(app_req_val root)"
			[ -n "$root" ] || root="$SD"
			log "app handoff app=$app root=$root (paperplane)"
			rm -f "$APP_REQUEST"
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
			# PaperPlane shows its failure screen (testers switch off within
			# seconds, otherwise the tail is lost with the page cache).
			sync 2>/dev/null || true
		fi
		exit "$status"
	done
fi

# -------------------------------------------------------------------- BaseOS --
# Relaunch the handheld frontend inside this launcher after host mode exits.
# Exiting and waiting for BaseOS to respawn the frontend can leave the restored
# LCD blank for up to ~2 minutes; keeping the launcher alive returns to the
# shelf immediately.
while :; do
rm -f "$REQUEST.tmp"
if [ -f "$REQUEST" ] || [ -f "$LINK_STATE" ] || [ -f "$LINKDOCK_ACTIVE" ]; then
    log "stale host session/request found; restoring before launch"
    rm -f "$REQUEST"
    if [ -f "$SLOT_BIN" ]; then
        run_slot --host-restore --json
        log "host-restore pre-launch exit=$?"
    fi
fi

pid="$(cat "$RUN/slot-led.pid" 2>/dev/null)"
if [ -z "$pid" ] || [ ! -d "/proc/$pid" ]; then
	boot_trace "led start"
	sh "$SYS/shell/led.sh" once
	sh "$SYS/shell/led.sh" loop > /dev/null 2>&1 &
	echo $! > "$RUN/slot-led.pid"
	boot_trace "led ready"
fi

pid="$(cat "$RUN/slot-lid.pid" 2>/dev/null)"
if [ -z "$pid" ] || [ ! -d "/proc/$pid" ]; then
	boot_trace "lid start"
	sh "$SYS/shell/lid.sh" loop > /dev/null 2>&1 &
	echo $! > "$RUN/slot-lid.pid"
	boot_trace "lid ready"
fi

echo "|/bin/sh $SYS/shell/coresave.sh %p %s %e %t" > /proc/sys/kernel/core_pattern 2>/dev/null

if [ -f "$RUN/slotlink.session" ]; then
	boot_trace "slotlink down start"
	sh "$SYS/shell/linkslot-link.sh" link down > /dev/null 2>&1
	boot_trace "slotlink down done"
fi

rotate_slot_logs
log "exec $SLOT_BIN"
boot_trace "log files prepared"

# r2: keep a shell-side record even if the new executable never reaches main.
MARKER="$RUN/slot-zh-ready.$$"
export SLOT_BOOT_MARKER="$MARKER"
{
    echo "slot zh-lcd4-r2 launcher"
    date
    echo "root=$SD"
    uname -a
    ls -l "$SLOT_BIN" "$LOADER"
    free
    # Threading on the H700 is only useful if the kernel actually exposes more
    # than one core; record it with the boot trace so the log answers that.
    # `online` is the system view; `allowed` is what this process may use.
    echo "cpus=$(grep -c '^processor' /proc/cpuinfo 2>/dev/null) online=$(cat /sys/devices/system/cpu/online 2>/dev/null) allowed=$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status 2>/dev/null)"
    # Boot-time correlation: the same boot_id also appears in slot.log and in
    # the BaseOS logs collected at export, so samples can be matched without
    # relying on wall-clock time. Everything here is a small /proc, /run or
    # /etc read; the large SD-card binary pre-read starts only afterwards.
    echo "boot_id=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)"
    if [ -r /etc/baseos-release ]; then
        echo "--- /etc/baseos-release ---"
        sed 's/^/baseos-release: /' /etc/baseos-release 2>/dev/null
    fi
    for item in \
        "boot-frontend-exec:/run/boot-frontend-exec" \
        "boot-clock-handoff:/run/boot-clock-handoff" \
        "cmdline:/proc/cmdline"
    do
        label=${item%%:*}
        file=${item#*:}
        if [ -r "$file" ]; then
            echo "$label: $(tr '\n' ' ' < "$file" 2>/dev/null)"
        else
            echo "$label: (absent)"
        fi
    done
    for marker in /run/boot-anim.running /run/boot-anim.video-done; do
        if [ -e "$marker" ]; then
            echo "marker-present: $marker"
        else
            echo "marker-absent: $marker"
        fi
    done
} >> "$DIAG" 2>&1
echo "r2 launcher: starting modified Slot; details in Logs/slot-startup-r2.log" > "$LOGS/slot.log"
warm_binary
# ALSA reads $HOME/.asoundrc; keep the Bluetooth route on the card instead of
# the read-only system partition, and let slot-bt.sh write the same file.
"$LOADER" "$SLOT_BIN" >> "$LOGS/slot.log" 2>&1 &
child=$!
boot_trace "app launched pid=$child"
echo "modified pid=$child" >> "$DIAG"
count=0
while [ "$count" -lt 150 ]; do
    [ -f "$MARKER" ] && break
    kill -0 "$child" 2>/dev/null || break
    # Poll fast when the shell supports fractional sleeps; the old one-second
    # step wasted up to a second of the visible boot.
    sleep 0.2 2>/dev/null || sleep 1
    count=$((count + 1))
done
if [ -f "$MARKER" ]; then
    boot_trace "first frame marker seen (poll=${count} polls)"
    # count is the number of 0.2 s polls, not a duration in seconds.
    echo "modified first frame confirmed after ${count} polls" >> "$DIAG"
    wait "$child"
    status=$?
    rm -f "$MARKER"
    echo "modified exit=$status (after successful boot)" >> "$DIAG"
    if [ "$status" -eq "$APP_EXIT" ] && [ -f "$APP_REQUEST" ]; then
        app="$(app_req_val app)"
        root="$(app_req_val root)"
        [ -n "$root" ] || root="$SD"
        log "app handoff app=$app root=$root"
        rm -f "$APP_REQUEST"
        if [ -f "$SLOT_BIN" ]; then
            unset SLOT_BOOT_MARKER
            run_slot --supervise-app --root "$root"
            log "app supervisor exit=$?"
        else
            log "linkslot binary missing; skip app handoff"
        fi
        rm -f "$APP_REQUEST"
        log "app session finished; relaunching handheld linkSlot"
        continue
    fi
    if [ "$status" -eq "$HOSTMODE_EXIT" ] && [ -f "$REQUEST" ]; then
        ui="$(req_val ui)"
        case "$ui" in auto | gba | testcard) ;; *) ui="auto" ;; esac
        hold="$(req_val hold_seconds)"
        case "$hold" in '' | *[!0-9]*) hold="" ;; esac
        root="$(req_val root)"
        [ -n "$root" ] || root="$SD"
        log "hostmode handoff ui=$ui root=$root"
        rm -f "$REQUEST"
        if [ -f "$SLOT_BIN" ]; then
            # The host desktop and its games run inside the same linkslot
            # binary on the HDMI output.  No linkdock binary or action-file
            # handoff loop is needed anymore.
            unset SLOT_BOOT_MARKER
            if [ "$ui" = "testcard" ]; then
                [ -n "$hold" ] || hold=15
                run_slot --host --ui testcard --hold "$hold" --root "$root" --json
            else
                # Interactive GBA host UI: never pass --hold, never auto-timeout.
                run_slot --host --ui "$ui" --root "$root" --json
            fi
            hc=$?
            log "host exit=$hc"
            # Safety net: if the host process died before restoring the panel,
            # run the same binary's restore path to clean stale state.
            if [ -f "$LINK_STATE" ] || [ -f "$LINKDOCK_ACTIVE" ]; then
                log "host left stale state; running restore"
                run_slot --host-restore --root "$root" --json
                log "host-restore exit=$?"
            fi
        else
            log "linkslot binary missing; skip host mode"
            rm -f "$REQUEST"
            # Let BaseOS respawn/recover when there is no binary to relaunch.
            exit 0
        fi
        rm -f "$REQUEST"
        if [ -f "$LINK_STATE" ] || [ -f "$LINKDOCK_ACTIVE" ]; then
            log "host restore incomplete; exiting for recovery"
            exit 1
        fi
        # Relaunch the handheld linkSlot directly instead of exiting 0 and
        # waiting for BaseOS's respawn loop (which may take ~2 minutes).
        log "hostmode finished; relaunching handheld linkSlot"
        continue
    fi
    if [ "$status" -eq "$HOSTMODE_EXIT" ]; then
        log "hostmode exit without request; restarting linkSlot"
        rm -f "$REQUEST"
        continue
    fi
    rm -f "$REQUEST"
    exit "$status"
fi
boot_trace "first frame marker timeout"
echo "modified failed to show first frame; exit for init respawn" >> "$DIAG"
if kill -0 "$child" 2>/dev/null; then
    kill "$child" 2>/dev/null
    sleep 1
    kill -0 "$child" 2>/dev/null && kill -9 "$child" 2>/dev/null
fi
wait "$child"
status=$?
boot_trace "modified exit=$status (before first frame)"
echo "modified exit=$status (before first frame)" >> "$DIAG"
rm -f "$MARKER"
rm -f "$REQUEST"
unset SLOT_BOOT_MARKER
exit 1
done
