#!/bin/sh
# PaperPlane adapters of slot-wifi.sh / linkslot-net.sh / slot-bt.sh with
# mocked ppwifi, ppbt and wpa_cli/bluetoothctl: the stdout contracts and the
# delegation to PaperPlane's single Wi-Fi/Bluetooth managers must hold.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM

fail() {
	echo "paperplane-wireless: $*" >&2
	exit 1
}

CARD="$TMP/card"
mkdir -p "$CARD/linkSlot/Logs" "$TMP/bin" "$TMP/wifi" "$TMP/bt" "$TMP/run"
cp -R "$HERE/System" "$CARD/"

# ---- mock ppwifi ---------------------------------------------------------
cat > "$TMP/bin/ppwifi" <<'MOCK'
#!/bin/sh
D="${MOCK_WIFI_DIR:?}"
case "${1:-status}" in
status)
	st=$(cat "$D/state" 2>/dev/null || echo off)
	echo "available=1"
	echo "state=$st"
	if [ "$st" = on ]; then
		echo "wpa_state=COMPLETED"
		echo "ssid=TestNet"
		echo "ip=192.168.1.5"
	fi
	;;
on) echo on > "$D/state" ;;
off) echo off > "$D/state" ;;
scan) echo scan > "$D/scan.called" ;;
scan_results)
	printf 'bssid / frequency / signal level / flags / ssid\n'
	printf 'aa:bb:cc:dd:ee:01\t2412\t-70\t[WPA2-PSK-CCMP][ESS]\tHomeNet\n'
	printf 'aa:bb:cc:dd:ee:02\t2437\t-40\t[WPA2-PSK-CCMP][ESS]\tHomeNet\n'
	printf 'aa:bb:cc:dd:ee:03\t5180\t-55\t[ESS]\tCafe\n'
	;;
connect_hex) printf '%s %s\n' "$2" "${3:-}" > "$D/connect.args" ;;
esac
MOCK
chmod +x "$TMP/bin/ppwifi"
echo off > "$TMP/wifi/state"

cat > "$TMP/bin/wpa_cli" <<'MOCK'
#!/bin/sh
D="${MOCK_WIFI_DIR:?}"
[ "$(cat "$D/state" 2>/dev/null || echo off)" = on ] || exit 1
if [ "$(cat "$D/state")" = on ]; then
	echo "wpa_state=COMPLETED"
	echo "ssid=TestNet"
	echo "ip_address=192.168.1.5"
fi
MOCK
chmod +x "$TMP/bin/wpa_cli"

wifi_env() {
	env SLOT_PLATFORM=paperplane SLOT_ROOT="$CARD" \
		SLOT_PPWIFI="$TMP/bin/ppwifi" \
		SLOT_PPWIFI_WPA_CLI="$TMP/bin/wpa_cli" \
		AGS_CTRL_DIR="$TMP/wifi-ctrl" \
		MOCK_WIFI_DIR="$TMP/wifi" \
		LINKSLOT_LOG_LEVEL=info "$@"
}

out=$(wifi_env sh "$CARD/System/linkSlot/shell/slot-wifi.sh" radio-status)
[ "$out" = "radio=off" ] || fail "radio-status off: $out"
out=$(wifi_env sh "$CARD/System/linkSlot/shell/slot-wifi.sh" radio on)
[ "$out" = "radio=on" ] || fail "radio on: $out"
[ "$(cat "$TMP/wifi/state")" = on ] || fail "radio on did not delegate to ppwifi on"

out=$(wifi_env sh "$CARD/System/linkSlot/shell/slot-wifi.sh" status)
printf '%s\n' "$out" | grep -q '^state=connected$' || fail "status connected: $out"
printf '%s\n' "$out" | grep -q '^ssid=TestNet$' || fail "status ssid: $out"
printf '%s\n' "$out" | grep -q '^ip=192.168.1.5$' || fail "status ip: $out"

out=$(wifi_env sh "$CARD/System/linkSlot/shell/slot-wifi.sh" scan)
[ -f "$TMP/wifi/scan.called" ] || fail "scan did not call ppwifi scan"
lines=$(printf '%s\n' "$out" | grep -c .)
[ "$lines" -eq 2 ] || fail "scan should dedupe HomeNet and keep Cafe: $out"
first=$(printf '%s\n' "$out" | sed -n 1p)
second=$(printf '%s\n' "$out" | sed -n 2p)
[ "$first" = "$(printf 'HomeNet\t-40\t1')" ] || fail "scan first line: $first"
[ "$second" = "$(printf 'Cafe\t-55\t0')" ] || fail "scan second line: $second"

wifi_env sh "$CARD/System/linkSlot/shell/slot-wifi.sh" connect "My Net" "secret123" >/dev/null 2>&1 ||
	fail "connect failed"
[ "$(cat "$TMP/wifi/connect.args")" = "4d79204e6574 secret123" ] ||
	fail "connect_hex args: $(cat "$TMP/wifi/connect.args")"

out=$(wifi_env sh "$CARD/System/linkSlot/shell/slot-wifi.sh" radio off)
[ "$out" = "radio=off" ] || fail "radio off: $out"
[ "$(cat "$TMP/wifi/state")" = off ] || fail "radio off did not delegate to ppwifi off"

# linkslot-net.sh: `up` with SSID/PSK goes through ppwifi connect_hex; `status` reads ppwifi.
wifi_env LINKSLOT_WIFI_SSID="LinkNet" LINKSLOT_WIFI_PSK="pw" \
	sh "$CARD/System/linkSlot/shell/linkslot-net.sh" up >/dev/null 2>&1 ||
	fail "linkslot-net up failed"
[ "$(cat "$TMP/wifi/connect.args")" = "4c696e6b4e6574 pw" ] ||
	fail "linkslot-net connect_hex args: $(cat "$TMP/wifi/connect.args")"
wifi_env sh "$CARD/System/linkSlot/shell/linkslot-net.sh" status >/dev/null 2>&1 ||
	fail "linkslot-net status should report connected through ppwifi"
echo off > "$TMP/wifi/state"
if wifi_env sh "$CARD/System/linkSlot/shell/linkslot-net.sh" status >/dev/null 2>&1; then
	fail "linkslot-net status should fail when ppwifi is off"
fi

# ---- mock ppbt + bluetoothctl -------------------------------------------
cat > "$TMP/bin/ppbt" <<'MOCK'
#!/bin/sh
D="${MOCK_BT_DIR:?}"
case "${1:-status}" in
status)
	st=$(cat "$D/state" 2>/dev/null || echo off)
	echo "available=1"
	echo "state=$st"
	[ "$st" = on ] && echo "connected=0"
	;;
on) echo on > "$D/state" ;;
off) echo off > "$D/state" ;;
esac
MOCK
chmod +x "$TMP/bin/ppbt"
echo off > "$TMP/bt/state"
echo "audio_card=7" > "$TMP/bt/summary"

cat > "$TMP/bin/bluetoothctl" <<'MOCK'
#!/bin/sh
D="${MOCK_BT_DIR:?}"
st=$(cat "$D/state" 2>/dev/null || echo off)
case "${1:-}" in
show)
	[ "$st" = on ] && echo "Controller AA:BB:CC:DD:EE:00 (public)"
	[ "$st" = on ] && echo "	 Powered: yes" || echo "	 Powered: no"
	;;
devices)
	echo "Device AA:BB:CC:DD:EE:FF Test Pad"
	;;
info)
	printf 'Device %s\n	Name: Test Pad\n	Paired: yes\n	Connected: yes\n	Icon: input-gaming\n	UUID: Audio Sink (0000110b-0000-1000-8000-00805f9b34fb)\n' "${2:-}"
	;;
power) [ "${2:-}" = on ] && [ "$st" = on ] && echo "Changing power on succeeded" ;;
pairable | discoverable | trust | system-alias | scan) exit 0 ;;
esac
exit 0
MOCK
chmod +x "$TMP/bin/bluetoothctl"
printf '#!/bin/sh\nexit 0\n' > "$TMP/bin/bluealsad"
chmod +x "$TMP/bin/bluealsad"

bt_env() {
	env SLOT_PLATFORM=paperplane SLOT_ROOT="$CARD" \
		SLOT_PPBT="$TMP/bin/ppbt" \
		SLOT_PPBT_RUN="$TMP/bt" \
		AGS_BTCTL="$TMP/bin/bluetoothctl" \
		AGS_HCICONFIG=/nonexistent/hciconfig \
		AGS_BLUEALSAD="$TMP/bin/bluealsad" \
		AGS_BT_ALSA_HOME="$TMP/alsa" \
		AGS_BT_LOCK="$TMP/bt.lock" \
		AGS_BT_MGMT_MARK="$TMP/bt.mgmt" \
		AGS_HIDRAW_SYS="$TMP/hidraw" \
		MOCK_BT_DIR="$TMP/bt" \
		LINKSLOT_LOG_LEVEL=info "$@"
}

out=$(bt_env sh "$CARD/System/linkSlot/shell/slot-bt.sh" probe)
printf '%s\n' "$out" | grep -q '^supported=yes$' || fail "bt probe supported: $out"
printf '%s\n' "$out" | grep -q '^audio=ready$' || fail "bt probe audio: $out"

out=$(bt_env sh "$CARD/System/linkSlot/shell/slot-bt.sh" start)
printf '%s\n' "$out" | grep -q '^state=on$' || fail "bt start: $out"
printf '%s\n' "$out" | grep -q '^adapter=present$' || fail "bt start adapter: $out"
[ "$(cat "$TMP/bt/state")" = on ] || fail "bt start did not delegate to ppbt on"

out=$(bt_env sh "$CARD/System/linkSlot/shell/slot-bt.sh" status)
printf '%s\n' "$out" | grep -q '^state=on$' || fail "bt status: $out"
printf '%s\n' "$out" | grep -q '^dev=AA:BB:CC:DD:EE:FF|Test Pad|pad|1|1|1$' || fail "bt status device: $out"

out=$(bt_env sh "$CARD/System/linkSlot/shell/slot-bt.sh" route AA:BB:CC:DD:EE:FF)
[ "$out" = "route=bluealsa" ] || fail "bt route: $out"
grep -q 'plughw:7,0' "$TMP/alsa/.asoundrc" || fail "bt route did not pick ppbt's relay card: $(cat "$TMP/alsa/.asoundrc")"

out=$(bt_env sh "$CARD/System/linkSlot/shell/slot-bt.sh" stop)
[ "$out" = "state=off" ] || fail "bt stop: $out"
[ "$(cat "$TMP/bt/state")" = off ] || fail "bt stop did not delegate to ppbt off"

# PaperPlane rootfs has no /usr/bin/bluetoothctl: without AGS_BTCTL the
# script must fall back to the card's bundled System/linkSlot/bluez copy.
mkdir -p "$CARD/System/linkSlot/bluez/bin"
cp "$TMP/bin/bluetoothctl" "$CARD/System/linkSlot/bluez/bin/bluetoothctl"
chmod +x "$CARD/System/linkSlot/bluez/bin/bluetoothctl"
out=$(bt_env AGS_BTCTL= sh "$CARD/System/linkSlot/shell/slot-bt.sh" probe)
printf '%s\n' "$out" | grep -q '^supported=yes$' ||
	fail "bt probe should fall back to bundled bluetoothctl: $out"
out=$(bt_env AGS_BTCTL= sh "$CARD/System/linkSlot/shell/slot-bt.sh" start)
printf '%s\n' "$out" | grep -q '^state=on$' || fail "bt start with bundled bluetoothctl: $out"
out=$(bt_env AGS_BTCTL= sh "$CARD/System/linkSlot/shell/slot-bt.sh" status)
printf '%s\n' "$out" | grep -q '^dev=AA:BB:CC:DD:EE:FF|Test Pad|pad|1|1|1$' ||
	fail "bt status with bundled bluetoothctl: $out"

echo "paperplane-wireless: all passed"
