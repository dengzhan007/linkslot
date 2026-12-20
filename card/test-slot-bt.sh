#!/bin/sh
# Off-device tests for card/System/linkSlot/shell/slot-bt.sh using fake commands.
# No real Bluetooth is touched: bluetoothctl / bluealsa / systemctl / rfkill /
# dbus-daemon / the vendor attach script are faked under a temp directory.
# Run with: sh card/test-slot-bt.sh
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
SCRIPT="$HERE/System/linkSlot/shell/slot-bt.sh"
TMP="$(mktemp -d)"
trap 'cleanup' EXIT HUP INT TERM
FAILS=0
RC=0

cleanup() {
	if [ -f "$TMP/state/bluealsa.pid" ]; then
		kill "$(cat "$TMP/state/bluealsa.pid" 2>/dev/null)" 2>/dev/null || true
	fi
	rm -rf "$TMP"
}

fail() {
	echo "FAIL: $*"
	FAILS=$((FAILS + 1))
}

pass() {
	echo "ok: $*"
}

make_fakes() {
	mkdir -p "$TMP/bin" "$TMP/state/bt" "$TMP/vendor/ctrl" "$TMP/alsa" "$TMP/root"
	cat >"$TMP/bin/bluetoothctl" <<'EOF'
#!/bin/sh
set -u
S="$FAKE_BT_STATE"
has() { grep -qxF "$1" "$S/$2" 2>/dev/null; }
add() { has "$1" "$2" || printf '%s\n' "$1" >>"$S/$2"; }
del() { grep -vxF "$1" "$S/$2" >"$S/$2.tmp" 2>/dev/null || true; mv -f "$S/$2.tmp" "$S/$2" 2>/dev/null || true; }
name_of() {
	case "$1" in
	AA:BB:CC:DD:EE:01) printf 'Test Headset' ;;
	AA:BB:CC:DD:EE:02) printf 'Test Pad' ;;
	AA:BB:CC:DD:EE:03) printf 'Pro Controller' ;;
	*) printf 'Unknown Device' ;;
	esac
}
class_of() {
	case "$1" in
	AA:BB:CC:DD:EE:01) printf '0x240404' ;;
	AA:BB:CC:DD:EE:02) printf '0x2508' ;;
	AA:BB:CC:DD:EE:03) printf '0x00002508' ;;
	*) printf '0x000000' ;;
	esac
}
icon_of() {
	case "$1" in
	AA:BB:CC:DD:EE:01) printf 'audio-card' ;;
	AA:BB:CC:DD:EE:02) printf 'input-gaming' ;;
	AA:BB:CC:DD:EE:03) printf 'unknown' ;;
	*) printf 'unknown' ;;
	esac
}
info() {
	mac=$1
	name=$(name_of "$mac")
	printf 'Device %s (public)\n' "$mac"
	printf 'Name: %s\n' "$name"
	printf 'Alias: %s\n' "$name"
	printf 'Class: %s\n' "$(class_of "$mac")"
	printf 'Icon: %s\n' "$(icon_of "$mac")"
	if has "$mac" paired; then printf 'Paired: yes\n'; else printf 'Paired: no\n'; fi
	if has "$mac" connected; then printf 'Connected: yes\n'; else printf 'Connected: no\n'; fi
	printf 'Trusted: yes\n'
	case "$mac" in
	AA:BB:CC:DD:EE:01) printf 'UUID: Audio Sink (0000110b-0000-1000-8000-00805f9b34fb)\n' ;;
	esac
}
pair_one() {
	if [ "${FAKE_PAIR_FAIL:-0}" = 1 ]; then
		printf 'Failed to pair: org.bluez.Error.AuthenticationFailed\n'
		return 1
	fi
	add "$1" paired
	name=$(name_of "$1")
	printf 'Device %s %s\n' "$1" "$name" >>"$S/paired-list"
	printf 'Pairing successful\n'
}
args=$*
case "${1:-}" in
--version)
	printf 'bluetoothctl: 5.54\n'
	exit 0
	;;
--agent)
	shift 2
	set -- "$@"
	;;
esac
case "${1:-}" in
show)
	printf 'Controller FA:KE:00:00:00:01 (public)\n'
	if [ "$(cat "$S/powered" 2>/dev/null || echo 0)" = 1 ]; then
		printf 'Powered: yes\n'
	else
		printf 'Powered: no\n'
	fi
	printf 'Pairable: yes\n'
	;;
power)
	if [ "${2:-}" = off ] && [ "${FAKE_POWER_OFF_CRASH_ONCE:-0}" = 1 ] && [ ! -e "$S/power-off-crashed" ]; then
		: >"$S/power-off-crashed"
		kill -SEGV $$ 2>/dev/null || exit 139
	fi
	if [ "${2:-}" = on ]; then printf '1\n' >"$S/powered"; else printf '0\n' >"$S/powered"; fi
	printf 'Changing power %s succeeded\n' "${2:-}"
	;;
pairable | discoverable)
	printf 'Changing %s succeeded\n' "${1:-}"
	;;
system-alias)
	printf 'Changing system-alias succeeded\n'
	;;
paired-devices)
	cat "$S/paired-list" 2>/dev/null || true
	;;
devices)
	if [ "${2:-}" = Paired ]; then
		cat "$S/paired-list" 2>/dev/null || true
	else
		cat "$S/devices" 2>/dev/null || true
	fi
	;;
info)
	info "${2:-}"
	;;
pair)
	if [ -n "${FAKE_PAIR_VIA_STDIN:-0}" ]; then :; else pair_one "${2:-}"; fi
	;;
trust)
	add "${2:-}" trusted
	printf 'trust succeeded\n'
	;;
connect)
	if [ "${FAKE_CONNECT_SILENT_ONCE:-0}" = 1 ] && [ ! -e "$S/connect-silent-once" ]; then
		: >"$S/connect-silent-once"
		printf 'Attempting to connect to %s\n' "${2:-}"
		exit 0
	fi
	add "${2:-}" connected
	printf 'Connection successful\n'
	;;
disconnect)
	del "${2:-}" connected
	printf 'Successful disconnected\n'
	;;
remove)
	del "${2:-}" paired
	del "${2:-}" connected
	grep -vxF "Device ${2:-} $(name_of "${2:-}")" "$S/paired-list" >"$S/paired-list.tmp" 2>/dev/null || true
	mv -f "$S/paired-list.tmp" "$S/paired-list" 2>/dev/null || true
	printf 'Device has been removed\n'
	;;
scan)
	printf 'Discovery %s\n' "${2:-}"
	;;
"")
	# Interactive session (the pairing fallback): register an agent and pair.
	while IFS= read -r line; do
		set -- $line
		case "${1:-}" in
		devices) cat "$S/devices" 2>/dev/null || true ;;
		pair) pair_one "${2:-}" ;;
		trust) add "${2:-}" trusted ;;
		quit) exit 0 ;;
		esac
	done
	exit 0
	;;
esac
exit 0
EOF

	cat >"$TMP/bin/bluealsa" <<'EOF'
#!/bin/sh
sleep 60
EOF

	cat >"$TMP/bin/systemctl" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >>"$FAKE_STATE/systemctl.log"
exit 0
EOF

	cat >"$TMP/bin/rfkill" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >>"$FAKE_STATE/rfkill.log"
if [ "${1:-}" = list ]; then
	printf '0: hci0: Bluetooth\n'
	printf '\tSoft blocked: no\n'
	printf '\tHard blocked: no\n'
fi
exit 0
EOF

	cat >"$TMP/bin/dbus-daemon" <<'EOF'
#!/bin/sh
: >"$FAKE_STATE/dbus.socket"
exit 0
EOF

	cat >"$TMP/bin/hciconfig" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >>"$FAKE_STATE/hciconfig.log"
exit 0
EOF

	cat >"$TMP/bin/killall" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >>"$FAKE_STATE/killall.log"
exit 0
EOF

	cat >"$TMP/bin/amixer" <<'EOF'
#!/bin/sh
if [ "${1:-}" = -D ] && [ "${3:-}" = scontrols ]; then
	printf "Simple mixer control 'A2DP',0\n"
fi
printf '%s\n' "$*" >>"$FAKE_STATE/amixer.log"
exit 0
EOF

	cat >"$TMP/bin/pidof" <<'EOF'
#!/bin/sh
if [ -f "$FAKE_STATE/bluealsa.pid" ]; then
	pid=$(cat "$FAKE_STATE/bluealsa.pid" 2>/dev/null)
	if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
		printf '%s\n' "$pid"
		exit 0
	fi
fi
exit 1
EOF

	cat >"$TMP/vendor/ctrl/setBluetooth.sh" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >>"$FAKE_STATE/vendor.log"
case "${1:-}" in
init)
	: >"$FAKE_HCI"
	;;
enable) : ;;
esac
exit 0
EOF

	chmod +x "$TMP/bin/"* "$TMP/vendor/ctrl/setBluetooth.sh"
}

reset_state() {
	rm -rf "$TMP/state"
	mkdir -p "$TMP/state/bt" "$TMP/alsa"
	printf '0\n' >"$TMP/state/bt/powered"
	: >"$TMP/state/bt/paired"
	: >"$TMP/state/bt/connected"
	: >"$TMP/state/bt/paired-list"
	: >"$TMP/state/bt/devices"
	: >"$TMP/state/bt/trusted"
	rm -f "$TMP/state/hci0" "$TMP/state/dbus.socket" "$TMP/state/bluealsa.pid" "$TMP/alsa/.asoundrc" "$TMP/state/mgmt-ok"
}

bt() {
	PATH="$TMP/bin:$PATH" \
	FAKE_BT_STATE="$TMP/state/bt" FAKE_STATE="$TMP/state" FAKE_HCI="$TMP/state/hci0" \
	AGS_BTCTL="$TMP/bin/bluetoothctl" \
	AGS_BLUEALSA="$TMP/bin/bluealsa" \
	AGS_SYSTEMCTL="$TMP/bin/systemctl" \
	AGS_RFKILL="$TMP/bin/rfkill" \
	AGS_DBUS_DAEMON="$TMP/bin/dbus-daemon" \
	AGS_VENDOR_BT="$TMP/vendor/ctrl/setBluetooth.sh" \
	AGS_HCI_PATH="$TMP/state/hci0" \
	AGS_DBUS_SOCKET="$TMP/state/dbus.socket" \
	AGS_BT_LOCK="$TMP/state/lock" \
	AGS_BT_LOCK_WAIT=2 \
	AGS_BT_LOG="$TMP/state/bluetooth.log" \
	AGS_BT_ALSA_HOME="$TMP/alsa" \
	AGS_BT_BLUEALSA_PID="$TMP/state/bluealsa.pid" \
	AGS_BT_BLUEALSA_LOG="$TMP/state/bluealsa.log" \
	AGS_BT_SCAN_WAIT=1 \
	AGS_BT_PAIR_WAIT=1 \
	AGS_BT_CONNECT_TIMEOUT=2 \
	AGS_HCICONFIG="$TMP/bin/hciconfig" \
	AGS_KILLALL="$TMP/bin/killall" \
	AGS_AMIXER="$TMP/bin/amixer" \
	AGS_BT_ROOT="$TMP/root" \
	AGS_BT_MGMT_MARK="$TMP/state/mgmt-ok" \
	AGS_HIDRAW_SYS="$TMP/hidraw" \
	AGS_HIDRAW_DEV="$TMP/dev" \
	sh "$SCRIPT" "$@"
}

expect_contains() {
	label=$1
	needle=$2
	text=$3
	case "$text" in
	*"$needle"*) pass "$label" ;;
	*) fail "$label: expected '$needle' in: $text" ;;
	esac
}

make_fakes

# 1. Missing components must be reported, not guessed.
reset_state
out=$(PATH="$TMP/bin:$PATH" AGS_BTCTL="$TMP/missing/bluetoothctl" \
	AGS_VENDOR_BT="$TMP/missing/setBluetooth.sh" AGS_HCI_PATH="$TMP/state/no-hci0" \
	AGS_BT_LOG="$TMP/state/bluetooth.log" AGS_BT_ROOT="$TMP/root" \
	sh "$SCRIPT" probe 2>/dev/null || true)
expect_contains "probe reports unsupported without bluetoothctl" "supported=no" "$out"
expect_contains "probe gives a reason" "reason=" "$out"

# 2. Full probe.
reset_state
out=$(bt probe 2>/dev/null || true)
expect_contains "probe reports supported with fakes" "supported=yes" "$out"
expect_contains "probe sees the vendor script" "vendor=present" "$out"
expect_contains "probe sees audio" "audio=ready" "$out"

# 3. Start attaches hci0, powers the adapter, starts bluealsa.
reset_state
out=$(bt start 2>/dev/null || true)
expect_contains "start reports on" "state=on" "$out"
expect_contains "start reports audio ready" "audio=ready" "$out"
[ -e "$TMP/state/hci0" ] && pass "start attached hci0" || fail "start did not attach hci0"
[ "$(cat "$TMP/state/bt/powered")" = 1 ] && pass "start powered the adapter" || fail "start did not power the adapter"
[ -f "$TMP/state/bluealsa.pid" ] && pass "start wrote the bluealsa pid" || fail "start did not start bluealsa"
[ ! -d "$TMP/state/lock" ] && pass "start released the wireless lock" || fail "start left the lock behind"

# 3b. A bluetoothctl crash during the first SMP power-off must be retried
# and only marked done once the adapter really went off and back on.
reset_state
out=$(FAKE_POWER_OFF_CRASH_ONCE=1 bt start 2>/dev/null || true)
expect_contains "start recovers when first mgmt power-off crashes" "state=on" "$out"
[ -f "$TMP/state/bt/power-off-crashed" ] && pass "first mgmt power-off crashed as simulated" || fail "power-off crash was not exercised"
[ -f "$TMP/state/mgmt-ok" ] && pass "mgmt cycle marker set after verified cycle" || fail "mgmt cycle marker missing after retry"
[ "$(cat "$TMP/state/bt/powered")" = 1 ] && pass "adapter on after retried mgmt cycle" || fail "adapter left off after retried mgmt cycle"
if grep -q 'adapter did not power off (attempt 1)' "$TMP/state/bluetooth.log"; then
	pass "mgmt retry logged the failed first attempt"
else
	fail "mgmt retry did not log the failed first attempt"
fi

# 4. Status sees the running adapter and audio.
out=$(bt status 2>/dev/null || true)
expect_contains "status is on" "state=on" "$out"
expect_contains "status sees the adapter" "adapter=present" "$out"
expect_contains "status sees audio" "audio=ready" "$out"

# 5. Pair a headset and list it as paired, not connected.
reset_state
headset=AA:BB:CC:DD:EE:01
bt start >/dev/null 2>&1 || true
out=$(bt pair "$headset" 2>/dev/null || true)
expect_contains "pair succeeds" "paired=1" "$out"
out=$(bt status 2>/dev/null || true)
expect_contains "status lists the headset" "dev=$headset|Test Headset|audio|1|0|0" "$out"

# 6. Connect and expose the A2DP flag.
out=$(bt connect "$headset" 2>/dev/null || true)
expect_contains "connect succeeds" "connected=1" "$out"
out=$(bt status 2>/dev/null || true)
expect_contains "status shows connected + a2dp" "dev=$headset|Test Headset|audio|1|1|1" "$out"

# 6b. A connect that returns rc=0 without bringing the link up is retried once.
reset_state
: >"$TMP/state/hci0"
bt start >/dev/null 2>&1 || true
out=$(FAKE_CONNECT_SILENT_ONCE=1 bt connect "$headset" 2>/dev/null || true)
expect_contains "connect retries after a silent no-op" "connected=1" "$out"
[ -f "$TMP/state/bt/connect-silent-once" ] && pass "first connect was a silent no-op" || fail "silent connect marker missing"
grep -q 'connect: .* attempt=2 rc=' "$TMP/state/bluetooth.log" && pass "connect retry attempt was logged" || fail "connect retry attempt was not logged"

# 7. Scan returns kind=audio/pad.
reset_state
printf 'Device %s Test Headset\nDevice %s Test Pad\n' "$headset" "AA:BB:CC:DD:EE:02" >"$TMP/state/bt/devices"
bt start >/dev/null 2>&1 || true
out=$(bt scan 1 2>/dev/null || true)
TAB=$(printf '\t')
expect_contains "scan finds the headset" "$headset${TAB}Test Headset${TAB}audio" "$out"
expect_contains "scan finds the pad" "AA:BB:CC:DD:EE:02${TAB}Test Pad${TAB}pad" "$out"

# A noisy BLE room must not hide a controller that appears late in the scan.
reset_state
{
	for n in $(seq 1 30); do
		printf 'Device AA:BB:CC:DD:EF:%02X Unknown %s\n' "$n" "$n"
	done
	printf 'Device AA:BB:CC:DD:EE:03 Pro Controller\n'
} >"$TMP/state/bt/devices"
bt start >/dev/null 2>&1 || true
out=$(bt scan 1 2>/dev/null || true)
expect_contains "scan finds a pad after noisy BLE devices" \
	"AA:BB:CC:DD:EE:03${TAB}Pro Controller${TAB}pad" "$out"

# 7b. Connecting a Switch Pro sends the solid player-LED HID report.
reset_state
mkdir -p "$TMP/hidraw/hidraw0/device" "$TMP/dev"
printf 'HID_ID=0005:0000057E:00002009\nHID_NAME=Pro Controller\n' \
	>"$TMP/hidraw/hidraw0/device/uevent"
: >"$TMP/dev/hidraw0"
bt start >/dev/null 2>&1 || true
out=$(bt connect "AA:BB:CC:DD:EE:03" 2>/dev/null || true)
expect_contains "connect succeeds for the Switch pad" "connected=1" "$out"
size=$(wc -c <"$TMP/dev/hidraw0" 2>/dev/null | tr -d ' ')
[ "$size" = 49 ] && pass "Switch LED report is 49 bytes" || fail "Switch LED report size is ${size:-missing}"
got=$(od -An -tx1 -N12 "$TMP/dev/hidraw0" 2>/dev/null | tr -d ' \n\r')
[ "$got" = "01000001404000014040300f" ] \
	&& pass "Switch LED report sets all four LEDs solid" \
	|| fail "unexpected Switch LED report: $got"

# 8. Route writes the ALSA override; unroute removes it.
reset_state
bt start >/dev/null 2>&1 || true
out=$(bt route "$headset" 2>/dev/null || true)
expect_contains "route reports bluealsa" "route=bluealsa" "$out"
if [ -f "$TMP/alsa/.asoundrc" ] && grep -q "$headset" "$TMP/alsa/.asoundrc"; then
	pass "route writes the headset MAC"
else
	fail "route did not write .asoundrc"
fi
grep -q 'type bluealsa' "$TMP/alsa/.asoundrc" 2>/dev/null && pass "route names bluealsa" || fail "route does not name bluealsa"
out=$(bt unroute 2>/dev/null || true)
expect_contains "unroute reports default" "route=default" "$out"
[ ! -f "$TMP/alsa/.asoundrc" ] && pass "unroute removes .asoundrc" || fail "unroute left .asoundrc"

# 9. Stop tears everything down.
out=$(bt stop 2>/dev/null || true)
expect_contains "stop reports off" "state=off" "$out"
[ "$(cat "$TMP/state/bt/powered")" = 0 ] && pass "stop powered the adapter off" || fail "stop left the adapter powered"
[ ! -f "$TMP/state/bluealsa.pid" ] && pass "stop removed the bluealsa pid" || fail "stop left the bluealsa pid"
[ ! -f "$TMP/alsa/.asoundrc" ] && pass "stop removed the route" || fail "stop left the route"
[ ! -d "$TMP/state/lock" ] && pass "stop released the lock" || fail "stop left the lock"

# 10. Bad addresses are rejected before touching the system.
reset_state
set +e
bt pair "not-a-mac" >/dev/null 2>&1
rc=$?
set -e
[ "$rc" = 2 ] && pass "pair rejects a malformed address" || fail "pair accepted a malformed address (rc=$rc)"
[ ! -s "$TMP/state/bt/paired" ] && pass "pair did not change state for a bad address" || fail "pair changed state for a bad address"

# 11. An already-attached hci0 works without the vendor script.
reset_state
: >"$TMP/state/hci0"
set +e
out=$(PATH="$TMP/bin:$PATH" FAKE_BT_STATE="$TMP/state/bt" FAKE_STATE="$TMP/state" FAKE_HCI="$TMP/state/hci0" \
	AGS_BTCTL="$TMP/bin/bluetoothctl" AGS_BLUEALSA="$TMP/bin/bluealsa" \
	AGS_SYSTEMCTL="$TMP/bin/systemctl" AGS_RFKILL="$TMP/bin/rfkill" \
	AGS_VENDOR_BT="$TMP/does-not-exist" AGS_HCI_PATH="$TMP/state/hci0" \
	AGS_DBUS_SOCKET="$TMP/state/dbus.socket" AGS_BT_LOCK="$TMP/state/lock" \
	AGS_BT_LOG="$TMP/state/bluetooth.log" AGS_BT_ALSA_HOME="$TMP/alsa" \
	AGS_BT_BLUEALSA_PID="$TMP/state/bluealsa.pid" AGS_BT_BLUEALSA_LOG="$TMP/state/bluealsa.log" \
	AGS_BT_ROOT="$TMP/root" \
	AGS_BT_MGMT_MARK="$TMP/state/mgmt-ok" \
	sh "$SCRIPT" start 2>/dev/null)
rc=$?
set -e
[ "$rc" = 0 ] && expect_contains "start works with an attached hci0" "state=on" "$out" || fail "start failed with an attached hci0 (rc=$rc): $out"

# 12. Pairing fallback through the interactive agent.
reset_state
: >"$TMP/state/hci0"
out=$(FAKE_PAIR_VIA_STDIN=1 bt pair "$headset" 2>/dev/null || true)
expect_contains "interactive pairing succeeds" "paired=1" "$out"

# --- summary ---------------------------------------------------------
echo
if [ "$FAILS" -eq 0 ]; then
	echo "all slot-bt tests passed"
	exit 0
fi
echo "$FAILS slot-bt test(s) failed"
exit 1
