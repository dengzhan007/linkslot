#!/bin/sh
# Launcher/lid contract tests for the linkDock host-mode handoff.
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
	rm -rf "$TMP/card" "$TMP/run" "$TMP/bin" "$TMP/linkdock.log" "$TMP/poweroff.log" "$TMP/game.log" "$TMP/resume.count"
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
[ -n "${SLOT_BOOT_MARKER:-}" ] && : > "$SLOT_BOOT_MARKER"
if [ "${SLOT_HOST_GAME:-0}" = 1 ]; then
	echo "host-game" >> "$FAKE_GAME_LOG"
	rm -f "$AGS_RUN/linkdock/action.json"
	exit "${FAKE_GAME_EXIT:-0}"
fi
if [ "${FAKE_REQUEST:-0}" = 1 ]; then
	{
		echo "schema=1"
		echo "ui=${FAKE_UI:-auto}"
		[ -n "${FAKE_HOLD:-}" ] && echo "hold_seconds=$FAKE_HOLD"
		[ -n "${FAKE_ROOT_OVERRIDE:-}" ] && echo "root=$FAKE_ROOT_OVERRIDE"
	} > "$AGS_RUN/linkdock.request"
fi
exit "${FAKE_EXIT:-0}"
EOF
	cat > "$TMP/card/System/linkSlot/bin/linkdock" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_DOCK_LOG"
if [ "${1:-}" = "enter" ] && [ -n "${FAKE_DOCK_ENTER_EXIT:-}" ]; then
	exit "$FAKE_DOCK_ENTER_EXIT"
fi
if [ "${1:-}" = "resume" ] && [ -n "${FAKE_DOCK_RESUME_GAMES:-}" ]; then
	count=$(cat "$FAKE_RESUME_COUNT" 2>/dev/null || echo 0)
	count=$((count + 1))
	echo "$count" > "$FAKE_RESUME_COUNT"
	if [ "$count" -lt "$FAKE_DOCK_RESUME_GAMES" ]; then
		printf '{"schema":1,"action":"launch","platform":"GBA","stem":"ct","rom":"CT.gba"}\n' > "$AGS_RUN/linkdock/action.json"
		exit 76
	fi
fi
exit 0
EOF
	chmod +x "$TMP/bin/loader" "$TMP/card/System/linkSlot/bin/linkslot" "$TMP/card/System/linkSlot/bin/linkdock"
}

launch() {
	# Extra env assignments are passed by the caller.
	SLOT_ROOT="$TMP/card" AGS_RUN="$TMP/run" LINKS_LOADER="$TMP/bin/loader" \
		FAKE_DOCK_LOG="$TMP/linkdock.log" \
		FAKE_REQUEST="${FAKE_REQUEST:-0}" FAKE_UI="${FAKE_UI:-auto}" \
		FAKE_HOLD="${FAKE_HOLD:-}" FAKE_ROOT_OVERRIDE="${FAKE_ROOT_OVERRIDE:-}" \
		FAKE_EXIT="${FAKE_EXIT:-0}" FAKE_GAME_LOG="$TMP/game.log" \
		FAKE_DOCK_ENTER_EXIT="${FAKE_DOCK_ENTER_EXIT:-}" FAKE_GAME_EXIT="${FAKE_GAME_EXIT:-0}" \
		FAKE_DOCK_RESUME_GAMES="${FAKE_DOCK_RESUME_GAMES:-}" FAKE_RESUME_COUNT="$TMP/resume.count" \
		sh "$LAUNCHER" >/dev/null 2>&1
	echo $?
}

expect_log() {
	printf '%s\n' "$1" > "$TMP/expected.log"
	cmp -s "$TMP/expected.log" "$TMP/linkdock.log" || {
		echo "--- expected ---" >&2
		cat "$TMP/expected.log" >&2
		echo "--- actual ---" >&2
		cat "$TMP/linkdock.log" >&2 2>/dev/null || true
		fail "$2"
	}
}

# --- 1. ui=auto writes request -> enter (no --hold) -> leave; action survives ---
setup
: > "$TMP/run/linkdock/action.json"
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_HOLD=9 FAKE_EXIT=75 launch)
[ "$rc" = "0" ] || fail "auto handoff should make launcher exit 0, got $rc"
expect_log "enter --ui auto --root $TMP/card --json
leave --json" "auto handoff called wrong linkdock arguments"
[ -f "$TMP/run/linkdock/action.json" ] || fail "auto handoff deleted action.json"
[ ! -e "$TMP/run/linkdock.request" ] || fail "request was not consumed"

# --- 2. ui=testcard passes --hold N and --root ---
setup
rc=$(FAKE_REQUEST=1 FAKE_UI=testcard FAKE_HOLD=7 FAKE_EXIT=75 launch)
[ "$rc" = "0" ] || fail "testcard handoff should exit 0, got $rc"
expect_log "enter --ui testcard --hold 7 --root $TMP/card --json
leave --json" "testcard handoff called wrong linkdock arguments"

# --- 2b. enter exit 76 keeps HDMI and launches linkSlot in host-game mode; resume, then leave ---
setup
: > "$TMP/run/linkdock/action.json"
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_EXIT=75 FAKE_DOCK_ENTER_EXIT=76 launch)
[ "$rc" = "0" ] || fail "host game handoff should still exit 0 for relaunch, got $rc"
expect_log "enter --ui auto --root $TMP/card --json
resume --ui auto --root $TMP/card --json
leave --json" "host game handoff must resume the host menu before leaving"
[ -s "$TMP/game.log" ] || fail "linkSlot was not started with SLOT_HOST_GAME=1"
grep -q "SLOT_HOST_GAME" "$TMP/card/System/linkSlot/bin/linkslot" || fail "host game fixture missing"
grep -q "hostmode game handoff" "$TMP/card/linkSlot/Logs/slot-session.log" ||
	fail "host game handoff was not logged"
[ ! -e "$TMP/run/linkdock.request" ] || fail "host game handoff left request file behind"

# --- 2c. another launch from resumed host menu keeps the HDMI loop until UI exits ---
setup
: > "$TMP/run/linkdock/action.json"
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_EXIT=75 FAKE_DOCK_ENTER_EXIT=76 FAKE_DOCK_RESUME_GAMES=2 launch)
[ "$rc" = "0" ] || fail "resumed host game loop should exit 0, got $rc"
expect_log "enter --ui auto --root $TMP/card --json
resume --ui auto --root $TMP/card --json
resume --ui auto --root $TMP/card --json
leave --json" "resumed host launch loop called wrong linkdock arguments"
[ "$(wc -l < "$TMP/game.log")" -eq 2 ] || fail "resumed host launch should run two games"

# --- 3. exit 75 without a request: no linkdock call, exit 0 ---
setup
rc=$(FAKE_REQUEST=0 FAKE_EXIT=75 launch)
[ "$rc" = "0" ] || fail "75 without request should be normalised to 0, got $rc"
[ ! -s "$TMP/linkdock.log" ] || fail "75 without request must not call linkdock"

# --- 4. ordinary exit codes pass through unchanged ---
setup
rc=$(FAKE_REQUEST=0 FAKE_EXIT=1 launch)
[ "$rc" = "1" ] || fail "exit 1 should pass through, got $rc"
setup
rc=$(FAKE_REQUEST=0 FAKE_EXIT=143 launch)
[ "$rc" = "143" ] || fail "exit 143 should pass through, got $rc"
[ ! -s "$TMP/linkdock.log" ] || fail "ordinary exits must not call linkdock"

# --- 5. stale state/request at launch -> pre-launch leave, action preserved ---
setup
echo '{}' > "$TMP/run/linkdock/state.json"
printf 'schema=1\nui=auto\n' > "$TMP/run/linkdock.request"
printf '{"schema":1,"action":"launch","platform":"GBA","stem":"ct","rom":"CT.gba"}\n' > "$TMP/run/linkdock/action.json"
rc=$(FAKE_REQUEST=0 FAKE_EXIT=0 launch)
[ "$rc" = "0" ] || fail "stale cleanup launch should exit 0, got $rc"
expect_log "leave --json" "stale session should be cleaned with leave before launch"
[ -f "$TMP/run/linkdock/action.json" ] || fail "stale cleanup deleted action.json"
[ ! -e "$TMP/run/linkdock.request" ] || fail "stale request was not removed"

# --- 6. missing linkdock binary: no hang, normal restart (exit 0) ---
setup
rm -f "$TMP/card/System/linkSlot/bin/linkdock"
rc=$(FAKE_REQUEST=1 FAKE_UI=auto FAKE_EXIT=75 launch)
[ "$rc" = "0" ] || fail "missing linkdock should still exit 0 for relaunch, got $rc"
grep -q "linkdock binary missing" "$TMP/card/linkSlot/Logs/slot-session.log" ||
	fail "missing linkdock was not logged"
[ ! -e "$TMP/run/linkdock.request" ] || fail "missing-linkdock request was not cleared"

# --- 7. lid.sh once: active marker suppresses poweroff and resets timer ---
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
