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
LINK_STATE="$LINKDOCK_RUN_DIR/state.json"
HOSTMODE_EXIT=75
export SLOT_ROOT="$SD"
export LINKDOCK_RUN_DIR LINKDOCK_ACTIVE
export HOME="$SD/linkSlot"
mkdir -p "$HOME" 2>/dev/null || true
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

run_slot() {
    [ -f "$SLOT_BIN" ] || return 127
    "$LOADER" "$SLOT_BIN" "$@" >> "$LOGS/slot.log" 2>&1
}

req_val() {
    sed -n "s/^$1=//p" "$REQUEST" 2>/dev/null | tail -n 1
}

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

[ -f "$LOGS/slot.log" ] && mv -f "$LOGS/slot.log" "$LOGS/slot.log.1"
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
boot_trace "pre-read binary start"
# Sequentially warm the 24 MB binary into the page cache before ld-linux runs
# so cold boot avoids random 4 KB page faults on exFAT/TF cards; skip sync &
# here so dirty-page writeback does not contend with the read.
dd if="$SLOT_BIN" of=/dev/null bs=1M 2>/dev/null
boot_trace "pre-read binary done"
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
