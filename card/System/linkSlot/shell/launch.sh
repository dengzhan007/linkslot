#!/bin/sh
SD="${SLOT_ROOT:-/mnt/sdcard}"
SYS="$SD/System/linkSlot"
RUN="${AGS_RUN:-/run}"
LOGS="$SD/linkSlot/Logs"
SESSION_MAX=65536
export SLOT_ROOT="$SD"
read -r BOOT_START_UP _ < /proc/uptime 2>/dev/null || BOOT_START_UP=0

# Warm the frontend binary into the page cache.  The dynamic loader needs the
# ELF head and the `.got`/`.data` tail immediately (its relocation targets),
# while the embedded Chinese subset sits at ~15 MB and the scan/UI code fills
# the middle.  Block briefly on the loader's ~9 MB, then warm the rest in the
# background while the frontend boots.  Offsets follow the current layout; a
# shift only costs some warmth, never correctness.
warm_frontend() {
	bin="$SYS/bin/linkslot"
	[ -f "$bin" ] || return
	dd if="$bin" bs=1M count=4 of=/dev/null 2>/dev/null
	dd if="$bin" bs=1M skip=20 count=5 of=/dev/null 2>/dev/null
	(
		dd if="$bin" bs=1M skip=4 count=11 of=/dev/null 2>/dev/null
		dd if="$bin" bs=1M skip=15 count=3 of=/dev/null 2>/dev/null
		dd if="$bin" bs=1M skip=18 count=2 of=/dev/null 2>/dev/null
	) &
}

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
    ls -l "$SYS/bin/linkslot" /lib/ld-linux-aarch64.so.1
    free
    # Threading on the H700 is only useful if the kernel actually exposes more
    # than one core; record it with the boot trace so the log answers that.
    # `online` is the system view; `allowed` is what this process may use.
    echo "cpus=$(grep -c '^processor' /proc/cpuinfo 2>/dev/null) online=$(cat /sys/devices/system/cpu/online 2>/dev/null) allowed=$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status 2>/dev/null)"
} >> "$DIAG" 2>&1
echo "r2 launcher: starting modified Slot; details in Logs/slot-startup-r2.log" > "$LOGS/slot.log"
boot_trace "warm start"
warm_frontend
boot_trace "warm done"
boot_trace "sync before app start"
# Flush in the background.  A blocking sync now waits for the binary warm-up's
# SD read to finish (dev-010: 830 ms), delaying the exec by ~1 s — more than
# the app's own boot saved.  The write volume is just the rotated logs.
sync &
boot_trace "sync started"
/lib/ld-linux-aarch64.so.1 "$SYS/bin/linkslot" >> "$LOGS/slot.log" 2>&1 &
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
unset SLOT_BOOT_MARKER
exit 1
