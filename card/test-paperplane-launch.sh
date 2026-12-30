#!/bin/sh
# PaperPlane launcher (card/System/linkSlot/shell/launch.sh):
# direct exec, exit status propagation, 74 app-cartridge handoff (request file
# preserved for --supervise-app), 75 TV host-mode handoff, and PaperPlane env.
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
sh -n "$LAUNCH" || fail "launch.sh syntax"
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
grep -q 'QB_WAVE' "$START" ||
	fail "start.sh must gate the default-on --wave flag on boot_intro.conf wave_anim=0 / gba_bios"
grep -q -- '--wave' "$START" ||
	fail "start.sh must pass --wave to slot-quickboot by default"
qb_line="$(grep -n '^[[:space:]]*"\$QUICKBOOT" --root' "$START" | head -n 1 | cut -d: -f1)"
tar_line="$(grep -n 'tar -xof "\$BOOT_MNT/linkslot.tar"' "$START" | head -n 1 | cut -d: -f1)"
if [ -z "$qb_line" ] || [ -z "$tar_line" ] || [ "$qb_line" -ge "$tar_line" ]; then
	fail "start.sh must launch slot-quickboot (line ${qb_line:-none}) before extracting linkslot.tar (line ${tar_line:-none})"
fi
if grep -q 'Installing linkSlot' "$START"; then
	fail "start.sh must not print Installing linkSlot text to the console (fbcon would draw over the splash)"
fi
INJECT="$HERE/../paperplane/scripts/inject-official-image.sh"
grep -q 'SLOT_DISABLE_BOOTLOGO:-1' "$INJECT" ||
	fail "inject-official-image.sh must default SLOT_DISABLE_BOOTLOGO to 1 (logo.nologo)"
if grep -Eq '^[[:space:]]*(export[[:space:]].*)?MESA_(SHADER_CACHE_DISABLE|DISK_CACHE_MULTI_FILE)=' "$START"; then
	fail "start.sh must not set Mesa cache-disable variables for the GLES frontend"
fi
if grep -Eq '^[[:space:]]*uptime_now[[:space:]]*\(\)' "$START"; then
	fail "start.sh must not redefine common.sh's uptime_now (mount_games mark exits rc=2 under set -u)"
fi
[ -x "$START" ] || fail "start.sh is not executable"
grep -q '"wifi_sleep_hook": true' "$SPEC" || fail "wifi_sleep_hook must be true"
# Pure PaperPlane launcher: no BaseOS branch, no ARMHF loader wrapper, no marker loop.
if grep -q -E 'launch_frontend|baseos-led|SLOT_BOOT_MARKER=|ld-linux-aarch64|linkdock\.active' "$LAUNCH"; then
	fail "launch.sh still contains BaseOS launcher code"
fi

CARD="$TMP/games"
RUN="$TMP/run"
PP_RUN="$TMP/paperplane"
mkdir -p "$CARD/System/linkSlot/bin" "$CARD/linkSlot/Logs" "$RUN" "$PP_RUN"
cat > "$CARD/System/linkSlot/bin/linkslot" <<'BIN'
#!/bin/sh
echo "argv=$*"
echo "root=$SLOT_ROOT run=$AGS_RUN platform=$SLOT_PLATFORM"
echo "marker=${SLOT_BOOT_MARKER:-unset}"
echo "request=${PAPERPLANE_REQUEST:-unset} build=${PAPERPLANE_BUILD_ID:-unset}"
echo "device=${SLOT_DEVICE:-unset}"

# Fake --supervise-app: the handoff request file MUST still exist when we start;
# we read and consume it ourselves, just like the real supervisor.
if [ "${1:-}" = "--supervise-app" ]; then
	req="$AGS_RUN/linkslot-app.request"
	if [ ! -f "$req" ]; then
		echo "SUPERVISOR_MISSING_REQUEST"
		exit 1
	fi
	app="$(sed -n 's/^app=//p' "$req" | tail -n 1)"
	echo "supervised app=$app"
	echo "$app" > "${FAKE_APP_DIR}/supervised.txt"
	rm -f "$req"
	exit 0
fi

if [ "${FAKE_APPMODE:-0}" = 1 ] && [ ! -f "${FAKE_APP_DIR}/requested.flag" ]; then
	: > "${FAKE_APP_DIR}/requested.flag"
	printf 'schema=1\napp=poketool\nroot=%s\nrequest_id=fake-1\n' "$SLOT_ROOT" > "$AGS_RUN/linkslot-app.request"
	exit 74
fi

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
		FAKE_EXIT="${FAKE_EXIT:-0}" \
		FAKE_REQUEST="${FAKE_REQUEST:-}" \
		FAKE_HOSTMODE="${FAKE_HOSTMODE:-0}" \
		FAKE_HOST_FLAG="$TMP/host.flag" \
		FAKE_APPMODE="${FAKE_APPMODE:-0}" \
		FAKE_APP_DIR="$TMP/appfake" \
		sh "$LAUNCH" --ui shelf
}

# A clean exit without a poweroff/reboot request is a bug: the launcher turns
# it into 78 + frontend_reason instead of a bare "last rc=0" failure loop.
set +e
run_launcher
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
echo "$trace" | grep -q 'launcher (paperplane)' || fail "trace misses the PaperPlane launcher banner: $trace"
if grep -q 'led start\|lid start' "$CARD/linkSlot/Logs/slot-session.log" 2>/dev/null; then
	fail "BaseOS LED/lid helper loops must not start on PaperPlane"
fi

# Exit 0 with a poweroff request is the normal shutdown handshake and stays 0.
set +e
FAKE_REQUEST=poweroff run_launcher
status=$?
set -e
[ "$status" -eq 0 ] || fail "power handshake gave $status (expected 0)"
[ "$(cat "$PP_RUN/frontend_request")" = "poweroff" ] || fail "request file lost"

# The exit code must be linkSlot's own so PaperPlane's supervisor can react
# (0 normal, 78 cannot run, anything else is a crash).
set +e
FAKE_EXIT=7 run_launcher
status=$?
set -e
[ "$status" -eq 7 ] || fail "launcher exit code $status (expected 7 from linkslot)"
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log" || fail "second run did not exec linkslot"

# Log rotation keeps slot.log.1..4 without needing `wc`.
printf 'boot-marker-old\n' > "$CARD/linkSlot/Logs/slot.log"
FAKE_REQUEST=poweroff run_launcher
grep -q 'boot-marker-old' "$CARD/linkSlot/Logs/slot.log.1" || fail "slot.log was not rotated to slot.log.1"
grep -q 'argv=--ui shelf' "$CARD/linkSlot/Logs/slot.log" || fail "new slot.log not written"

# App-cartridge handoff (regression for launch.sh deleting $APP_REQUEST before
# starting --supervise-app): request file must survive until the supervisor
# consumes it, and the shelf must relaunch afterwards.
rm -rf "$TMP/appfake" "$CARD/linkSlot/Logs/slot.log" "$CARD/linkSlot/Logs/slot.log.1"
mkdir -p "$TMP/appfake"
set +e
FAKE_APPMODE=1 FAKE_REQUEST=menu run_launcher
status=$?
set -e
[ "$status" -eq 0 ] || fail "app handoff final status $status (expected 0)"
[ "$(cat "$TMP/appfake/supervised.txt" 2>/dev/null || true)" = "poketool" ] ||
	fail "supervisor did not receive the app id (request file removed too early?)"
[ ! -e "$RUN/linkslot-app.request" ] || fail "consumed app request file still present"
grep -q 'app handoff app=poketool' "$CARD/linkSlot/Logs/slot-session.log" ||
	fail "app handoff missing from session log"
grep -q 'app session finished; relaunching handheld linkSlot (paperplane)' "$CARD/linkSlot/Logs/slot-session.log" ||
	fail "app session finish line missing from session log"
grep -q 'supervised app=poketool' "$CARD/linkSlot/Logs/slot.log.1" ||
	fail "supervisor output missing from rotated slot.log.1"
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log" ||
	fail "handheld shelf did not relaunch after app session"
[ "$(grep -c 'argv=--ui shelf' "$CARD/linkSlot/Logs/slot.log")" -eq 1 ] ||
	fail "shelf relaunch ran more than once after single app session"

# TV host-mode handoff: exit 75 + request file -> --host run, then handheld
# relaunch; the launcher's final exit status is the handheld run's own.
rm -f "$TMP/host.flag" "$CARD/linkSlot/Logs/slot.log" "$CARD/linkSlot/Logs/slot.log.1"
set +e
FAKE_HOSTMODE=1 FAKE_REQUEST=poweroff run_launcher
status=$?
set -e
[ "$status" -eq 0 ] || fail "host handoff final status $status (expected 0)"
[ -f "$TMP/host.flag" ] || fail "handoff never happened"
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log.1" || fail "first handheld run missing"
grep -q "^argv=--host --ui auto --root $CARD --json$" "$CARD/linkSlot/Logs/slot.log.1" ||
	fail "host run arguments wrong: $(cat "$CARD/linkSlot/Logs/slot.log.1")"
grep -q '^argv=--ui shelf$' "$CARD/linkSlot/Logs/slot.log" || fail "handheld relaunch did not run"
[ "$(grep -c 'argv=--ui shelf' "$CARD/linkSlot/Logs/slot.log")" -eq 1 ] || fail "handheld relaunch count wrong"

echo "paperplane-launch: all passed"
