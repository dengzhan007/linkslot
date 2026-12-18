#!/bin/sh
SD="${SLOT_ROOT:-/mnt/sdcard}"
SYS="$SD/System/linkSlot"
RUN="${AGS_RUN:-/run}"
LOGS="$SD/linkSlot/Logs"
SESSION_MAX=65536
LINKDOCK="${LINKDOCK_BIN:-$SYS/bin/linkdock}"
LINKDOCK_RUN_DIR="${LINKDOCK_RUN_DIR:-$RUN/linkdock}"
LINKDOCK_ACTIVE="${LINKDOCK_ACTIVE:-$(dirname "$LINKDOCK_RUN_DIR")/linkdock.active}"
LOADER="${LINKS_LOADER:-/lib/ld-linux-aarch64.so.1}"
REQUEST="$RUN/linkdock.request"
ACTION="$LINKDOCK_RUN_DIR/action.json"
LINK_STATE="$LINKDOCK_RUN_DIR/state.json"
HOSTMODE_EXIT=75
HOSTMODE_GAME_EXIT=76
export SLOT_ROOT="$SD"
export LINKDOCK_RUN_DIR LINKDOCK_ACTIVE
read -r BOOT_START_UP _ < /proc/uptime 2>/dev/null || BOOT_START_UP=0



mkdir -p "$LOGS" 2>/dev/null
for f in slot.log slot.log.1 slot-session.log slot-session.log.1 slot-card.log slot-startup-r2.log slot-library.log ags-shutdown-trace.log input-trace.log; do
	[ -f "$SD/$f" ] && mv -f "$SD/$f" "$LOGS/$f"
done
DIAG="$LOGS/slot-startup-r2.log"
: > "$DIAG"
boot_trace() {
    read -r up _ < /proc/uptime 2>/dev/null || up=0
    printf '%s uptime=%s launcher: %s\n' "$(date '+%F %T')" "$up" "$*" >> "$DIAG"
}
boot_trace "start (captured uptime=$BOOT_START_UP)"
boot_trace "log move done"


[ $(wc -c < "$LOGS/slot-session.log" 2>/dev/null || echo 0) -gt "$SESSION_MAX" ] \
	&& mv -f "$LOGS/slot-session.log" "$LOGS/slot-session.log.1"
boot_trace "log rotation done"

log() {
	echo "$(date '+%F %T') $*" >> "$LOGS/slot-session.log" 2>/dev/null
}

run_linkdock() {
    [ -f "$LINKDOCK" ] || return 127
    if [ -x "$LINKDOCK" ]; then
        "$LINKDOCK" "$@" >> "$LOGS/slot.log" 2>&1
        rc=$?
        case "$rc" in
            126 | 127) ;;
            *) return "$rc" ;;
        esac
    fi
    "$LOADER" "$LINKDOCK" "$@" >> "$LOGS/slot.log" 2>&1
}

req_val() {
    sed -n "s/^$1=//p" "$REQUEST" 2>/dev/null | tail -n 1
}

rm -f "$REQUEST.tmp"
if [ -f "$REQUEST" ] || [ -f "$LINK_STATE" ] || [ -f "$LINKDOCK_ACTIVE" ]; then
    log "stale linkdock session/request found; leaving before launch"
    rm -f "$REQUEST"
    if [ -f "$LINKDOCK" ]; then
        run_linkdock leave --json
        log "linkdock pre-launch leave exit=$?"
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

[ -f "$LOGS/slot.log" ] && mv -f "$LOGS/slot.log" "$LOGS/slot.log.1"
log "exec $SYS/bin/linkslot"
boot_trace "log files prepared"

# r2: keep a shell-side record even if the new executable never reaches main.
MARKER="$RUN/slot-zh-ready.$$"
export SLOT_BOOT_MARKER="$MARKER"
{
    echo "slot zh-lcd4-r2 launcher"
    date
    echo "root=$SD"
    uname -a
    ls -l "$SYS/bin/linkslot" "$LOADER"
    free
    # Threading on the H700 is only useful if the kernel actually exposes more
    # than one core; record it with the boot trace so the log answers that.
    # `online` is the system view; `allowed` is what this process may use.
    echo "cpus=$(grep -c '^processor' /proc/cpuinfo 2>/dev/null) online=$(cat /sys/devices/system/cpu/online 2>/dev/null) allowed=$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status 2>/dev/null)"
} >> "$DIAG" 2>&1
echo "r2 launcher: starting modified Slot; details in Logs/slot-startup-r2.log" > "$LOGS/slot.log"
boot_trace "pre-read binary start"
# Sequentially warm the 24 MB binary into the page cache before ld-linux runs
# so cold boot avoids random 4 KB page faults on exFAT/TF cards; skip sync &
# here so dirty-page writeback does not contend with the read.
dd if="$SYS/bin/linkslot" of=/dev/null bs=1M 2>/dev/null
boot_trace "pre-read binary done"
# ALSA reads $HOME/.asoundrc; keep the Bluetooth route on the card instead of
# the read-only system partition, and let slot-bt.sh write the same file.
export HOME="$SD/linkSlot"
mkdir -p "$HOME" 2>/dev/null || true
"$LOADER" "$SYS/bin/linkslot" >> "$LOGS/slot.log" 2>&1 &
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
    echo "modified first frame confirmed after ${count}s" >> "$DIAG"
    wait "$child"
    status=$?
    rm -f "$MARKER"
    echo "modified exit=$status (after successful boot)" >> "$DIAG"
    if [ "$status" -eq "$HOSTMODE_EXIT" ] && [ -f "$REQUEST" ]; then
        ui="$(req_val ui)"
        case "$ui" in auto | gba | testcard) ;; *) ui="auto" ;; esac
        hold="$(req_val hold_seconds)"
        case "$hold" in '' | *[!0-9]*) hold="" ;; esac
        root="$(req_val root)"
        [ -n "$root" ] || root="$SD"
        log "hostmode handoff ui=$ui root=$root"
        rm -f "$REQUEST"
        if [ -f "$LINKDOCK" ]; then
            if [ "$ui" = "testcard" ]; then
                [ -n "$hold" ] || hold=15
                run_linkdock enter --ui testcard --hold "$hold" --root "$root" --json
            else
                # Interactive GBA host UI: never pass --hold, never auto-timeout.
                run_linkdock enter --ui "$ui" --root "$root" --json
            fi
            dc=$?
            log "linkdock enter exit=$dc"
            if [ "$dc" -eq "$HOSTMODE_GAME_EXIT" ] && [ -f "$ACTION" ]; then
                # Keep the host-mode HDMI session alive across games: when a host
                # game exits, linkdock resume redraws the host desktop on the same
                # HDMI output instead of restoring the handheld LCD.
                while [ "$dc" -eq "$HOSTMODE_GAME_EXIT" ] && [ -f "$ACTION" ]; do
                    # linkdock kept HDMI, fb0 1280x720, state/active markers and the
                    # action handoff alive. Start linkSlot directly on that display
                    # (do NOT call linkdock leave here) and let it launch the game.
                    log "hostmode game handoff; launching linkSlot on HDMI"
                    rm -f "$REQUEST"
                    unset SLOT_BOOT_MARKER
                    export HOME="$SD/linkSlot"
                    mkdir -p "$HOME" 2>/dev/null || true
                    SLOT_HOST_GAME=1 "$LOADER" "$SYS/bin/linkslot" >> "$LOGS/slot.log" 2>&1
                    gc=$?
                    log "hostmode game linkSlot exit=$gc"
                    # Return to the host desktop on HDMI. If resume cannot run
                    # (HDMI lost, state gone, etc.) it exits non-zero and the
                    # follow-up linkdock leave restores the handheld LCD.
                    run_linkdock resume --ui "$ui" --root "$root" --json
                    dc=$?
                    log "linkdock resume exit=$dc"
                done
            fi
            run_linkdock leave --json
            log "linkdock leave exit=$?"
        else
            log "linkdock binary missing; skip host mode"
        fi
        rm -f "$REQUEST"
        # Keep $ACTION: the freshly restarted linkSlot consumes launch/options.
        exit 0
    fi
    if [ "$status" -eq "$HOSTMODE_EXIT" ]; then
        log "hostmode exit without request; restarting linkSlot"
        rm -f "$REQUEST"
        exit 0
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
