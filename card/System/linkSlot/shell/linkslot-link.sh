#!/bin/sh
set -u

NET="${AGS_NET_SYS:-/sys/class/net}"
RUN="${AGS_RUN:-/run}"

LINK_SSID="${AGS_LINK_SSID:-slotlink}"
LINK_PSK="${AGS_LINK_PSK:-slotlink0}"
LINK_FREQ="${AGS_LINK_FREQ:-5745}"
LINK_HOST_IP="${AGS_LINK_HOST_IP:-10.42.0.1/24}"
LINK_PEER_IP="${AGS_LINK_PEER_IP:-}"
LINK_WAIT_S="${AGS_LINK_WAIT_S:-10}"
LINK_PIN_WAIT_S="${AGS_LINK_PIN_WAIT_S:-20}"
LINK_RESCAN="${AGS_LINK_RESCAN:-2}"
LINK_AP_GLOBAL="${AGS_LINK_AP_GLOBAL:-}"
LINK_TRACE="${AGS_LINK_TRACE:-}"
LINK_ROOT="${SLOT_ROOT:-/mnt/games}"
LINK_PAUSE_HOME_WIFI="${AGS_LINK_PAUSE_HOME_WIFI:-1}"
LINK_RESTORE_WIFI="${AGS_LINK_RESTORE_WIFI:-1}"
LINK_MARK="$RUN/slotlink.session"
LINK_WIFI_PAUSED="$RUN/slotlink-wifi-paused"
LINK_WIFI_RESTORING="$RUN/slotlink-wifi-restoring"

WPA_SUPPLICANT="${AGS_WPA_SUPPLICANT:-wpa_supplicant}"
WPA_CLI="${AGS_WPA_CLI:-wpa_cli}"
IP="${AGS_IP:-ip}"
UPTIME="${AGS_UPTIME:-/proc/uptime}"
CTRL_DIR="${AGS_CTRL_DIR:-/var/run/wpa_supplicant}"

# PaperPlane bridge (doc §4.6): ppwifi owns the radio; hotspot mode uses
# hostapd on wlan0 because PaperPlane's wpa_supplicant is built without AP/P2P.
. "$(dirname "$0")/slot-paperplane.sh"

trace() {
	[ -n "$LINK_TRACE" ] || return 0
	printf '%s [debug] [link] slotlink %s\n' \
		"$(date '+%Y-%m-%dT%H:%M:%S' 2>/dev/null)" "$*" >> "$LINK_TRACE" 2>/dev/null
	return 0
}

addr_of() {
	[ -n "$LINK_TRACE" ] || return 0
	$IP addr show dev "$1" 2>/dev/null | awk '/inet / { print $2; exit }'
}

# Hotspot mode has no DHCP server.  Give every joiner its own 10.42.0.x
# address derived from its wlan0 MAC; otherwise two peers both use
# 10.42.0.2 and the second one cannot take part in a 3/4-player room.
link_peer_ip() {
	if [ -n "$LINK_PEER_IP" ]; then
		printf '%s\n' "$LINK_PEER_IP"
		return 0
	fi
	mac=$(cat "$NET/wlan0/address" 2>/dev/null | tr -d ':\n' 2>/dev/null)
	last=$(printf '%s' "$mac" | tail -c 4)
	if [ -n "$last" ]; then
		n=$(printf '%d' "0x$last" 2>/dev/null || printf '0')
		printf '10.42.0.%d/24\n' $((n % 252 + 2))
	else
		printf '10.42.0.2/24\n'
	fi
}


supplicant_stop() {
	if $WPA_CLI -p "$1" -i "$2" terminate >/dev/null 2>&1; then
		s=0
		while [ -e "$1/$2" ] && [ "$s" -lt 8 ]; do
			sleep 0.25 2>/dev/null || sleep 1
			s=$((s + 1))
		done
		trace "$2: supplicant terminated"
	elif [ -e "$1/$2" ]; then
		trace "$2: stale socket removed"
		/bin/rm -f "$1/$2"
	fi
	return 0
}

link_clear() {
	trace "clear: begin wlan0=$(addr_of wlan0) wlan1=$(addr_of wlan1)"
	supplicant_stop "$RUN/wpa_ap" wlan1
	$IP addr flush dev wlan1 2>/dev/null || true
	/bin/rm -f "$RUN/slotlink-ap.conf"
	if [ -f "$RUN/slotlink-sta.conf" ]; then
		trace "clear: stale join config; taking wlan0 away from home WiFi"
		supplicant_stop "$CTRL_DIR" wlan0
		$IP addr flush dev wlan0 2>/dev/null || true
		/bin/rm -f "$RUN/slotlink-sta.conf"
	else
		trace "clear: no stale join config; leaving wlan0 alone"
	fi
	trace "clear: end"
}


# --- PaperPlane hotspot / link mode --------------------------------------
# PaperPlane's wpa_supplicant has no CONFIG_AP / CONFIG_P2P, and the mainline
# driver exposes one netdev (wlan0).  Hosting therefore uses hostapd on wlan0
# while ppwifi keeps the chip modules loaded; joining uses ppwifi's STA path
# and a static peer IP (the hotspot has no DHCP server on either platform).
PP_HOSTAPD_PID="$RUN/slotlink-hostapd.pid"
PP_HOSTAPD_CONF="$RUN/slotlink-hostapd.conf"

paperplane_hostapd() {
	if [ -n "${AGS_HOSTAPD:-}" ] && [ -x "${AGS_HOSTAPD}" ]; then
		printf '%s\n' "$AGS_HOSTAPD"
		return 0
	fi
	if command -v hostapd >/dev/null 2>&1; then
		command -v hostapd
		return 0
	fi
	for p in /usr/sbin/hostapd "$LINK_ROOT/System/linkSlot/hostapd/sbin/hostapd" "$LINK_ROOT/System/linkSlot/bin/hostapd"; do
		if [ -x "$p" ]; then
			printf '%s\n' "$p"
			return 0
		fi
	done
	return 1
}

paperplane_link_host() {
	echo "$$" > "$LINK_MARK"
	trace "host(pp): asked"
	if ! slot_pp_wifi_radio_on; then
		trace "host(pp): ppwifi radio on failed"
		return 1
	fi
	if [ "$(slot_pp_wifi_field enabled)" = 1 ]; then
		: > "$LINK_WIFI_PAUSED"
	fi
	K="${AGS_KILLALL:-killall}"
	"$K" wpa_supplicant >/dev/null 2>&1 || true
	"$K" udhcpc >/dev/null 2>&1 || true
	sleep 0.5 2>/dev/null || sleep 1
	hostapd=$(paperplane_hostapd) || {
		printf 'slotlink: PaperPlane 热点需要 hostapd：请把 hostapd 加入 PaperPlane 镜像（或放到 System/linkSlot/bin/hostapd）\n' >&2
		trace "host(pp): hostapd missing"
		return 1
	}
	mkdir -p "$RUN/hostapd" 2>/dev/null || true
	{
		echo "interface=wlan0"
		echo "driver=nl80211"
		echo "ctrl_interface=$RUN/hostapd"
		echo "ssid=$LINK_SSID"
		echo "hw_mode=a"
		echo "channel=149"
		echo "wpa=2"
		echo "wpa_passphrase=$LINK_PSK"
		echo "wpa_key_mgmt=WPA-PSK"
		echo "rsn_pairwise=CCMP"
	} > "$PP_HOSTAPD_CONF"
	"$IP" link set wlan0 up 2>/dev/null || true
	rm -f "$PP_HOSTAPD_PID" 2>/dev/null || true
	# The card bundle under System/linkSlot/hostapd carries its own libnl and
	# OpenSSL shared libraries, so the read-only PaperPlane rootfs needs no
	# hostapd package; prefer that lib/ dir whenever it is present.
	hostapd_lib="$LINK_ROOT/System/linkSlot/hostapd/lib"
	if [ -d "$hostapd_lib" ]; then
		LD_LIBRARY_PATH="$hostapd_lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
			"$hostapd" -B -P "$PP_HOSTAPD_PID" "$PP_HOSTAPD_CONF" >/dev/null 2>&1
	else
		"$hostapd" -B -P "$PP_HOSTAPD_PID" "$PP_HOSTAPD_CONF" >/dev/null 2>&1
	fi
	rc=$?
	if [ "$rc" -ne 0 ]; then
		trace "host(pp): hostapd exit=$rc"
		return 1
	fi
	sleep 0.5 2>/dev/null || sleep 1
	pid=$(cat "$PP_HOSTAPD_PID" 2>/dev/null || true)
	if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
		trace "host(pp): hostapd not running pid=${pid:-none}"
		return 1
	fi
	"$IP" addr add "$LINK_HOST_IP" dev wlan0 2>/dev/null || true
	trace "host(pp): ready iface=wlan0 pid=$pid"
	return 0
}

paperplane_link_join() {
	echo "$$" > "$LINK_MARK"
	trace "join(pp): asked"
	if ! slot_pp_wifi_associate "$LINK_SSID" "$LINK_PSK"; then
		trace "join(pp): associate failed state=$(slot_pp_wifi_state)"
		return 3
	fi
	K="${AGS_KILLALL:-killall}"
	"$K" udhcpc >/dev/null 2>&1 || true
	peer_ip=$(link_peer_ip)
	"$IP" addr flush dev wlan0 2>/dev/null || true
	"$IP" addr add "$peer_ip" dev wlan0 2>/dev/null || true
	trace "join(pp): ready ip=$peer_ip"
	return 0
}

paperplane_link_down() {
	trace "down(pp): begin"
	link_clear
	if [ -f "$PP_HOSTAPD_PID" ]; then
		pid=$(cat "$PP_HOSTAPD_PID" 2>/dev/null || true)
		[ -n "$pid" ] && kill "$pid" 2>/dev/null || true
		rm -f "$PP_HOSTAPD_PID" 2>/dev/null || true
	fi
	"$IP" addr flush dev wlan0 2>/dev/null || true
	"$IP" link set wlan0 down 2>/dev/null || true
	if [ "$(slot_pp_wifi_state)" != off ]; then
		slot_pp_wifi_radio_off || true
	fi
	if [ -f "$LINK_WIFI_PAUSED" ] || [ "$(slot_pp_wifi_field enabled)" = 1 ]; then
		slot_pp_wifi_radio_on || true
	fi
	rm -f "$LINK_WIFI_PAUSED" 2>/dev/null || true
	rm -f "$LINK_MARK" 2>/dev/null || true
	trace "down(pp): end"
	return 0
}

paperplane_link_warm() {
	slot_pp_wifi_radio_on
}

case "${1:-} ${2:-}" in
"link host") paperplane_link_host ;;
"link join") paperplane_link_join ;;
"link down") paperplane_link_down ;;
"link warm") paperplane_link_warm ;;
"link cool") exit 0 ;;
*)
	echo "usage: slotlink.sh link [host|join|down|warm|cool]" >&2
	exit 2
	;;
esac
