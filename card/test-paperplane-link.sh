#!/bin/sh
# PaperPlane link/hotspot mode of linkslot-link.sh with mocked ppwifi, ip,
# hostapd and killall: hostapd owns wlan0 for hosting, ppwifi's STA path is
# used for joining, and down restores ppwifi + kills hostapd.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM

fail() {
	echo "paperplane-link: $*" >&2
	exit 1
}

CARD="$TMP/card"
RUN="$TMP/run"
NET="$TMP/net"
mkdir -p "$CARD/linkSlot/Logs" "$TMP/bin" "$RUN" "$NET/wlan0" "$TMP/wifi"
cp -R "$HERE/System" "$CARD/"
printf '02:00:00:00:00:2a\n' > "$NET/wlan0/address"

cat > "$TMP/bin/ppwifi" <<'MOCK'
#!/bin/sh
D="${MOCK_WIFI_DIR:?}"
st=$(cat "$D/state" 2>/dev/null || echo off)
case "${1:-status}" in
status)
	echo "available=1"
	echo "state=$st"
	echo "enabled=$(cat "$D/enabled" 2>/dev/null || echo 1)"
	if [ "$st" = on ]; then
		echo "wpa_state=COMPLETED"
		echo "ssid=Home"
		echo "ip=192.168.1.5"
	fi
	;;
on) echo on > "$D/state" ;;
off) echo off > "$D/state" ;;
connect_hex)
	printf '%s %s\n' "$2" "${3:-}" > "$D/connect.args"
	echo on > "$D/state"
	;;
esac
MOCK
chmod +x "$TMP/bin/ppwifi"
echo off > "$TMP/wifi/state"
echo 1 > "$TMP/wifi/enabled"

cat > "$TMP/bin/ip" <<'MOCK'
#!/bin/sh
printf '%s\n' "$*" >> "${MOCK_IP_LOG:?}"
exit 0
MOCK
chmod +x "$TMP/bin/ip"

cat > "$TMP/bin/hostapd" <<'MOCK'
#!/bin/sh
pidfile=
conf=
while [ $# -gt 0 ]; do
	case "$1" in
	-P) pidfile=$2; shift 2 ;;
	-B) shift ;;
	*) conf=$1; shift ;;
	esac
done
[ -n "$conf" ] && cp "$conf" "${MOCK_HOSTAPD_CONF:?}"
( sleep 30 ) &
[ -n "$pidfile" ] && echo $! > "$pidfile"
exit 0
MOCK
chmod +x "$TMP/bin/hostapd"

link_env() {
	env SLOT_PLATFORM=paperplane SLOT_ROOT="$CARD" AGS_RUN="$RUN" \
		AGS_NET_SYS="$NET" \
		AGS_LINK_TRACE="$TMP/link.trace" \
		AGS_HOSTAPD="$TMP/bin/hostapd" \
		AGS_IP="$TMP/bin/ip" \
		AGS_KILLALL=true \
		SLOT_PPWIFI="$TMP/bin/ppwifi" \
		SLOT_PPWIFI_RUN="$TMP/wifi-ctrl" \
		MOCK_WIFI_DIR="$TMP/wifi" \
		MOCK_IP_LOG="$TMP/ip.log" \
		MOCK_HOSTAPD_CONF="$TMP/hostapd.conf" \
		"$@"
}

# --- host mode -------------------------------------------------------------
link_env sh "$CARD/System/linkSlot/shell/linkslot-link.sh" link host ||
	fail "link host failed"
[ "$(cat "$TMP/wifi/state")" = on ] || fail "host did not bring ppwifi up"
grep -q '^ssid=slotlink$' "$TMP/hostapd.conf" || fail "hostapd conf ssid: $(cat "$TMP/hostapd.conf")"
grep -q '^channel=149$' "$TMP/hostapd.conf" || fail "hostapd conf channel"
grep -q '^wpa_passphrase=slotlink0$' "$TMP/hostapd.conf" || fail "hostapd conf psk"
grep -q '^interface=wlan0$' "$TMP/hostapd.conf" || fail "hostapd conf iface"
grep -q 'addr add 10.42.0.1/24 dev wlan0' "$TMP/ip.log" || fail "host IP not assigned: $(cat "$TMP/ip.log")"
pid=$(cat "$RUN/slotlink-hostapd.pid" 2>/dev/null || true)
[ -n "$pid" ] && kill -0 "$pid" 2>/dev/null || fail "hostapd pid not running"

link_env sh "$CARD/System/linkSlot/shell/linkslot-link.sh" link down ||
	fail "link down failed"
if kill -0 "$pid" 2>/dev/null; then fail "hostapd still running after down"; fi
grep -q 'addr flush dev wlan0' "$TMP/ip.log" || fail "down did not flush wlan0"
[ "$(cat "$TMP/wifi/state")" = on ] || fail "down did not restore ppwifi on (paused marker)"
grep -q 'host(pp): ready' "$TMP/link.trace" || fail "host trace missing"

# --- join mode -------------------------------------------------------------
echo off > "$TMP/wifi/state"
rm -f "$TMP/wifi/connect.args" "$TMP/ip.log"
link_env sh "$CARD/System/linkSlot/shell/linkslot-link.sh" link join ||
	fail "link join failed"
[ "$(cat "$TMP/wifi/connect.args")" = "736c6f746c696e6b slotlink0" ] ||
	fail "join connect_hex args: $(cat "$TMP/wifi/connect.args")"
# MAC ends in :2a -> 42 % 252 + 2 = 44
grep -q 'addr add 10.42.0.44/24 dev wlan0' "$TMP/ip.log" || fail "join static IP wrong: $(cat "$TMP/ip.log")"
link_env sh "$CARD/System/linkSlot/shell/linkslot-link.sh" link down >/dev/null

# --- host without hostapd fails cleanly ------------------------------------
if env SLOT_PLATFORM=paperplane SLOT_ROOT="$CARD" AGS_RUN="$RUN" \
	AGS_NET_SYS="$NET" AGS_LINK_TRACE="$TMP/link.trace" \
	AGS_HOSTAPD=/nonexistent/hostapd AGS_IP="$TMP/bin/ip" AGS_KILLALL=true \
	SLOT_PPWIFI="$TMP/bin/ppwifi" MOCK_WIFI_DIR="$TMP/wifi" MOCK_IP_LOG="$TMP/ip.log" \
	sh "$CARD/System/linkSlot/shell/linkslot-link.sh" link host >/dev/null 2>&1; then
	fail "host should fail when hostapd is missing"
fi

echo "paperplane-link: all passed"
