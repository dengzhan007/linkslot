#!/bin/sh
# Launcher/lid contract tests for the unified in-process linkDock host mode.
# Run with: sh card/test-linkdock.sh
set -u

HERE="$(cd "$(dirname "$0")" && pwd)"
LAUNCHER="$HERE/System/linkSlot/shell/launch.sh"
LID="$HERE/System/linkSlot/shell/lid.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM

fail() {
	echo "test-linkdock: $*" >&2
	exit 1
}

setup() {
	rm -rf "$TMP/card" "$TMP/run" "$TMP/bin" "$TMP/slot.log" "$TMP/poweroff.log" "$TMP/host.call" \
		"$TMP/once" "$TMP/normal.log"
	mkdir -p "$TMP/card/System/linkSlot/bin" "$TMP/card/System/linkSlot/shell" \
		"$TMP/card/linkSlot/Logs" "$TMP/run/linkdock" "$TMP/bin"
	: > "$TMP/card/System/linkSlot/shell/led.sh"
	: > "$TMP/card/System/linkSlot/shell/lid.sh"
	cat > "$TMP/bin/loader" <<'EOF'
#!/bin/sh
exec "$@"
EOF
	cat > "$TMP/card/System/linkSlot/bin/linkslot" <<'EOF'
#!/bin/sh
if [ "${1:-}" = "--host" ]; then
	echo "$*" >> "$FAKE_SLOT_LOG"
	if [ "${FAKE_HOST_LEAVE_STATE:-0}" = 1 ]; then
		echo '{}' > "$AGS_RUN/linkdock/state.json"
	fi
	exit "${FAKE_HOST_EXIT:-0}"
fi
if [ "${1:-}" = "--host-restore" ]; then
	echo "$*" >> "$FAKE_SLOT_LOG"
	rm -f "$AGS_RUN/linkdock/state.json"
	exit "${FAKE_HOST_EXIT:-0}"
fi
echo normal >> "$FAKE_NORMAL_LOG"
first=0
if [ ! -f "$FAKE_ONCE_FILE" ]; then
	: > "$FAKE_ONCE_FILE"
	first=1
fi
[ -n "${SLOT_BOOT_MARKER:-}" ] && : > "$SLOT_BOOT_MARKER"
if [ "$first" = 1 ] && [ "${FAKE_REQUEST:-0}" = 1 ]; then
	{
		echo "schema=1"
		echo "ui=${FAKE_UI:-auto}"
		[ -n "${FAKE_HOLD:-}" ] && echo "hold_seconds=$FAKE_HOLD"
		[ -n "${FAKE_ROOT_OVERRIDE:-}" ] && echo "root=$FAKE_ROOT_OVERRIDE"
	} > "$AGS_RUN/linkdock.request"
	if [ "${FAKE_REMOVE_BIN:-0}" = 1 ]; then
		rm -f "$0"
	fi
	exit 75
fi
if [ "$first" = 1 ] && [ -n "${FAKE_FIRST_EXIT:-}" ]; then
	exit "$FAKE_FIRST_EXIT"
fi
exit "${FAKE_EXIT:-0}"
EOF
	chmod +x "$TMP/bin/loader" "$TMP/card/System/linkSlot/bin/linkslot"
}

launch() {
	# Extra env assignments are passed by the caller.
	SLOT_ROOT="$TMP/card" AGS_RUN="$TMP/run" LINKS_LOADER="$TMP/bin/loader" \
		FAKE_SLOT_LOG="$TMP/slot.log" FAKE_ONCE_FILE="$TMP/once" \
		FAKE_NORMAL_LOG="$TMP/normal.log" \
		FAKE_REQUEST="${FAKE_REQUEST:-0}" FAKE_UI="${FAKE_UI:-auto}" \
		FAKE_HOLD="${FAKE_HOLD:-}" FAKE_ROOT_OVERRIDE="${FAKE_ROOT_OVERRIDE:-}" \
		FAKE_EXIT="${FAKE_EXIT:-0}" FAKE_FIRST_EXIT="${FAKE_FIRST_EXIT:-}" \
		FAKE_HOST_EXIT="${FAKE_HOST_EXIT:-0}" \
		FAKE_HOST_LEAVE_STATE="${FAKE_HOST_LEAVE_STATE:-0}" \
		FAKE_REMOVE_BIN="${FAKE_REMOVE_BIN:-0}" \
		sh "$LAUNCHER" >/dev/null 2>&1
	echo $?
}

expect_log() {
	printf '%s\n' "$1" > "$TMP/expected.log"
	cmp -s "$TMP/expected.log" "$TMP/slot.log" || {
		echo "--- expected ---" >&2
		cat "$TMP/expected.log" >&2
		echo "--- actual ---" >&2
		cat "$TMP/slot.log" >&2 2>/dev/null || true
		fail "$2"
	}
}

# --- 1. ui=auto writes request -> linkslot --host (no --hold) -> relaunches handheld ---
setup
: > "$TMP/run/linkdock/action.json"
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_HOLD=9 launch)
[ "$rc" = "0" ] || fail "auto handoff should make launcher exit 0, got $rc"
expect_log "--host --ui auto --root $TMP/card --json" \
	"auto handoff called wrong linkslot host arguments"
[ -f "$TMP/run/linkdock/action.json" ] || fail "handoff unexpectedly touched legacy action.json"
[ ! -e "$TMP/run/linkdock.request" ] || fail "request was not consumed"
[ "$(wc -l < "$TMP/normal.log")" -eq 2 ] ||
	fail "launcher did not relaunch handheld linkSlot directly after host exit"
grep -q "relaunching handheld linkSlot" "$TMP/card/linkSlot/Logs/slot-session.log" ||
	fail "direct handheld relaunch was not logged"

# --- 2. ui=testcard passes --hold N and --root ---
setup
rc=$(FAKE_REQUEST=1 FAKE_UI=testcard FAKE_HOLD=7 launch)
[ "$rc" = "0" ] || fail "testcard handoff should exit 0, got $rc"
expect_log "--host --ui testcard --hold 7 --root $TMP/card --json" \
	"testcard handoff called wrong linkslot host arguments"

# --- 3. exit 75 without a request: no host call, relaunch handheld, exit 0 ---
setup
rc=$(FAKE_REQUEST=0 FAKE_FIRST_EXIT=75 launch)
[ "$rc" = "0" ] || fail "75 without request should be normalised to 0, got $rc"
[ ! -s "$TMP/slot.log" ] || fail "75 without request must not invoke linkslot --host"
[ "$(wc -l < "$TMP/normal.log")" -eq 2 ] ||
	fail "75 without request did not relaunch handheld linkSlot"

# --- 4. ordinary exit codes pass through unchanged ---
setup
rc=$(FAKE_REQUEST=0 FAKE_EXIT=1 launch)
[ "$rc" = "1" ] || fail "exit 1 should pass through, got $rc"
setup
rc=$(FAKE_REQUEST=0 FAKE_EXIT=143 launch)
[ "$rc" = "143" ] || fail "exit 143 should pass through, got $rc"
[ ! -s "$TMP/slot.log" ] || fail "ordinary exits must not invoke linkslot --host"

# --- 5. stale state/request at launch -> pre-launch --host-restore ---
setup
echo '{}' > "$TMP/run/linkdock/state.json"
printf 'schema=1\nui=auto\n' > "$TMP/run/linkdock.request"
rc=$(FAKE_REQUEST=0 FAKE_EXIT=0 launch)
[ "$rc" = "0" ] || fail "stale cleanup launch should exit 0, got $rc"
grep -q -- "--host-restore --json" "$TMP/slot.log" ||
	fail "stale session was not cleaned with linkslot --host-restore"
[ ! -e "$TMP/run/linkdock.request" ] || fail "stale request was not removed"

# --- 6. host left stale state after abnormal exit -> follow-up --host-restore ---
setup
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_HOST_LEAVE_STATE=1 launch)
[ "$rc" = "0" ] || fail "host handoff with stale state should exit 0, got $rc"
expect_log "--host --ui auto --root $TMP/card --json
--host-restore --root $TMP/card --json" "stale state after host exit must trigger --host-restore"
[ "$(wc -l < "$TMP/normal.log")" -eq 2 ] ||
	fail "stale-state recovery did not relaunch handheld linkSlot"

# --- 7. missing linkslot binary after request: no hang, normal restart (exit 0) ---
setup
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_REMOVE_BIN=1 launch)
[ "$rc" = "0" ] || fail "missing host binary should still exit 0 for relaunch, got $rc"
grep -q "linkslot binary missing" "$TMP/card/linkSlot/Logs/slot-session.log" ||
	fail "missing host binary was not logged"
[ ! -e "$TMP/run/linkdock.request" ] || fail "missing-binary request was not cleared"

# --- 8. lid.sh once: active marker suppresses poweroff and resets timer ---
setup
mkdir -p "$TMP/psy"
echo 0 > "$TMP/psy/hallkey"
printf 'lid_minutes=1\n' > "$TMP/lid.state"
echo '1200.0 0.0' > "$TMP/uptime"
cat > "$TMP/bin/poweroff" <<'EOF'
#!/bin/sh
echo poweroff >> "$FAKE_POWEROFF_LOG"
EOF
chmod +x "$TMP/bin/poweroff"
: > "$TMP/active"
echo 1000 > "$TMP/closed"
SLOT_ROOT="$TMP/card" AGS_PSY="$TMP/psy" AGS_SLOT_STATE="$TMP/lid.state" \
	AGS_TRACE="$TMP/trace.log" AGS_LID_CLOSED="$TMP/closed" AGS_UPTIME="$TMP/uptime" \
	AGS_LID_GRACE=60 AGS_POWEROFF="$TMP/bin/poweroff" AGS_SYNC=true AGS_RMMOD=true \
	AGS_SLEEP=true AGS_WIFI_WAIT=0 LINKDOCK_ACTIVE="$TMP/active" \
	FAKE_POWEROFF_LOG="$TMP/poweroff.log" sh "$LID" once
[ ! -e "$TMP/poweroff.log" ] || fail "lid.sh powered off while linkdock.active exists"
[ ! -e "$TMP/closed" ] || fail "lid.sh did not reset its closed timer during host mode"

# Without the marker, the same closed interval must reach poweroff.
rm -f "$TMP/active"
echo 1000 > "$TMP/closed"
SLOT_ROOT="$TMP/card" AGS_PSY="$TMP/psy" AGS_SLOT_STATE="$TMP/lid.state" \
	AGS_TRACE="$TMP/trace.log" AGS_LID_CLOSED="$TMP/closed" AGS_UPTIME="$TMP/uptime" \
	AGS_LID_GRACE=60 AGS_POWEROFF="$TMP/bin/poweroff" AGS_SYNC=true AGS_RMMOD=true \
	AGS_SLEEP=true AGS_WIFI_WAIT=0 LINKDOCK_ACTIVE="$TMP/active" \
	FAKE_POWEROFF_LOG="$TMP/poweroff.log" sh "$LID" once
[ -s "$TMP/poweroff.log" ] || fail "lid.sh stopped powering off after the active marker was removed"

echo "test-linkdock: OK"