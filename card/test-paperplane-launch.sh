#!/bin/sh
# PaperPlane mode of the card-side launcher (System/linkSlot/shell/launch.sh):
# one direct exec, exit status propagation, no BaseOS marker or helper loops,
# bounded binary warm-up and the PaperPlane environment carried through.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
LAUNCH="$HERE/System/linkSlot/shell/launch.sh"
START="$HERE/../paperplane/frontend/overlay/frontend/linkslot/start.sh"
SPEC="$HERE/../paperplane/frontend/frontend.json"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM

fail() {
	echo "paperplane-launch: $*" >&2
	exit 1
}

[ -f "$START" ] || fail "start.sh missing"
sh -n "$START" || fail "start.sh syntax"
grep -q 'mount_games || cannot_start' "$START" || fail "start.sh must mount GAMES or exit 78 with a reason"
grep -q 'exit 78' "$START" || fail "start.sh must exit 78 when it cannot start"
grep -q 'frontend_reason' "$START" || fail "start.sh must write the cannot-start reason"
grep -q 'SLOT_PLATFORM=paperplane' "$START" || fail "start.sh must export SLOT_PLATFORM"
grep -q 'exec /bin/sh "\$SLOT_ROOT/System/linkSlot/shell/launch.sh"' "$START" ||
	fail "start.sh must exec the card-side launcher"
grep -q 'PAPERPLANE_RUN/diag' "$START" ||
	fail "start.sh must request PaperPlane's full boot record"
grep -q 'boot_log.off' "$START" ||
	fail "start.sh must keep the opt-out for timing runs without boot logging"
grep -q 'UPTIME_NOW' "$START" ||
	fail "start.sh startup.log must carry PaperPlane's kernel UPTIME_NOW"
grep -q 'slot-quickboot' "$START" ||
	fail "start.sh must launch the display-only immediate splash helper"
grep -q 'bootanim.played' "$START" ||
	fail "start.sh must not layer quickboot over a really played GBA animation"
grep -q 'fastboot.off' "$START" ||
	fail "start.sh must keep the card-side rollback switch for quickboot"
grep -q 'SLOT_QUICKBOOT_DIR' "$START" ||
	fail "start.sh must export the tmpfs quickboot control directory"
grep -q 'SLOT_QUICKBOOT:-1' "$START" ||
	fail "start.sh must keep the environment rollback switch for quickboot"
# Upstream's static software menu ignores Mesa; its urandom workaround made
# linkSlot's full GLES frontend draw black on RG34XX (db68519).  Never export
# Mesa's cache-disabled words to the real UI; actively clear inherited ones.
if grep -Eq '^[[:space:]]*export[[:space:]].*MESA_SHADER_CACHE_DISABLE' "$START"; then
	fail "start.sh must not disable Mesa's shader cache for linkSlot's GLES frontend"
fi
grep -q '^unset MESA_SHADER_CACHE_DISABLE MESA_DISK_CACHE_MULTI_FILE' "$START" ||
	fail "start.sh must clear Mesa cache-disable overrides before launching linkSlot"
if grep -Eq '^[[:space:]]*uptime_now[[:space:]]*\(\)' "$START"; then
	fail "start.sh must not redefine common.sh's uptime_now (mount_games mark exits rc=2 under set -u)"
fi
[ -x "$START" ] || fail "start.sh is not executable"
grep -q '"wifi_sleep_hook": true' "$SPEC" || fail "wifi_sleep_hook must be true"

CARD="$TMP/games"
RUN="$TMP/run"
PP_RUN="$TMP/paperplane"
mkdir -p "$CARD/System/linkSlot/bin" "$CARD/linkSlot/Logs" "$PP_RUN"
cat > "$CARD/System/linkSlot/bin/linkslot" <<'BIN'
#!/bin/sh
echo "argv=$*"
echo "root=$SLOT_ROOT run=$AGS_RUN platform=$SLOT_PLATFORM"
echo "marker=${SLOT_BOOT_MARKER:-unset}"
echo "request=${PAPERPLANE_REQUEST:-unset} build=${PAPERPLANE_BUILD_ID:-unset}"
echo "device=${SLOT_DEVICE:-unset}"
if [ "${FAKE_HOSTMODE:-0}" = 1 ] && [ ! -f "$FAKE_HOST_FLAG" ]; then
	: > "$FAKE_HOST_FLAG"
	case " $* " in
	*" --host "*) ;;
	*)
		printf 'ui=auto\nroot=%s\n' "$SLOT_ROOT" > "$AGS_RUN/linkdock.request"
		exit 75
		;;
	esac
fi
[ -n "${FAKE_REQUEST:-}" ] && printf '%s\n' "$FAKE_REQUEST" > "$PAPERPLANE_REQUEST"
exit "${FAKE_EXIT:-0}"
BIN
chmod +x "$CARD/System/linkSlot/bin/linkslot"

run_launcher() {
	env -u SLOT_BOOT_MARKER \
		SLOT_ROOT="$CARD" AGS_RUN="$RUN" \
		PAPERPLANE_RUN="$PP_RUN" \
		PAPERPLANE_REQUEST="$PP_RUN/frontend_request" \
		PAPERPLANE_BUILD_ID=testbuild \
		SLOT_PLATFORM=paperplane \
		FAKE_EXIT="${1:-0}" \
		FAKE_REQUEST="${FAKE_REQUEST:-}" \
		FAKE_HOST_FLAG="$TMP/host.flag" \
		sh "$LAUNCH" --ui shelf
}

# A clean exit without a poweroff/reboot request is a bug: the launcher turns
# it into 78 + frontend_reason instead of a bare "last rc=0" failure loop.
set +e
run_launcher 0
status=$?
set -e
[ "$status" -eq 78 ] || fail "exit 0 without a request gave $status (expected 78)"
grep -q 'without a poweroff/reboot request' "$PP_RUN/frontend_reason" ||
	fail "cannot-start reason not written: $(cat "$PP_RUN/frontend_reason" 2>/dev/null)"
out="$(cat "$CARD/linkSlot/Logs/slot.log")"
echo "$out" | grep -q '^argv=--ui shelf$' || fail "argv not forwarded: $out"
echo "$out" | grep -q "^root=$CARD run=$RUN platform=paperplane$" || fail "environment not exported: $out"
echo "$out" | grep -q '^marker=unset$' || fail "SLOT_BOOT_MARKER must not be set on PaperPlane: $out"
echo "$out" | grep -q "request=$PP_RUN/frontend_request build=testbuild" || fail "PaperPlane variables not passed: $out"

trace="$(cat "$CARD/linkSlot/Logs/slot-startup-r2.log")"
echo "$trace" | grep -q 'paperplane=1' || fail "trace does not record PaperPlane mode: $trace"
echo "$trace" | grep -q 'pre-read binary start' || fail "no bounded pre-read in trace"
echo "$trace" | grep -q 'launcher (paperplane)' || fail "trace misses the PaperPlane launcher banner"
if echo "$trace" | grep -q 'led start\|lid start'; then
	fail "BaseOS LED/lid helper loops must not start on PaperPlane"
fi
grep -q 'exec .* (paperplane)' "$CARD/linkSlot/Logs/slot-session.log" || fail "session log misses the PaperPlane exec line"

# Exit 0 with a poweroff request is the normal shutdown handshake and stays 0.
set +e
FAKE_REQUEST=poweroff run_launcher 0
status=$?
set -e
[ "$status" -eq 0 ] || fail "poweroff handshake gave $status (expected 0)"
[ "$(cat "$PP_RUN/frontend_request")" = "poweroff" ] || fail "request file lost"

# The exit code must be linkSlot's own so PaperPlane's supervisor can react
# (0 normal, 78 cannot run, anything else is a crash).
set +e
run_launcher 7
status=$?
set -e
[ "$status" -eq 7 ] || fail "launcher exit code $status (expected 7 from linkslot)"
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log" || fail "second run did not exec linkslot"

# Log rotation still works without `wc` (PaperPlane's BusyBox has none).
mkdir -p "$CARD/linkSlot/Logs"
head -c 70000 /dev/zero | tr '\0' 'x' > "$CARD/linkSlot/Logs/slot-session.log"
FAKE_REQUEST=poweroff run_launcher 0
[ ! -e "$CARD/linkSlot/Logs/slot-session.log.1" ] && fail "large session log did not rotate"
[ -s "$CARD/linkSlot/Logs/slot-session.log.1" ] || fail "rotated session log is empty"
[ "$(grep -c . "$CARD/linkSlot/Logs/slot-session.log")" -ge 1 ] || fail "new session log not started"

# TV host-mode handoff: exit 75 + request file -> --host run, then handheld
# relaunch; the launcher's final exit status is the handheld run's own.
rm -f "$TMP/host.flag" "$CARD/linkSlot/Logs/slot.log"
set +e
FAKE_HOSTMODE=1 FAKE_REQUEST=poweroff run_launcher 0
status=$?
set -e
[ "$status" -eq 0 ] || fail "host handoff final status $status (expected 0)"
[ -f "$TMP/host.flag" ] || fail "handoff never happened"
# Rotation: slot.log.1 holds the first handheld run + the --host run; slot.log
# holds the relaunched handheld run.
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log.1" || fail "first handheld run missing"
grep -q "^argv=--host --ui auto --root $CARD --json$" "$CARD/linkSlot/Logs/slot.log.1" ||
	fail "host run arguments wrong: $(cat "$CARD/linkSlot/Logs/slot.log.1")"
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log" || fail "handheld relaunch did not run"
[ "$(grep -c 'argv=--ui shelf' "$CARD/linkSlot/Logs/slot.log")" -eq 1 ] || fail "handheld relaunch count wrong"

echo "paperplane-launch: all passed"
