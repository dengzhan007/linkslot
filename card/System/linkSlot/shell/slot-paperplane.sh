#!/bin/sh
# PaperPlane bridge shared by slot-wifi.sh, linkslot-net.sh and slot-bt.sh.
# Sourced, not executed.  On PaperPlane the system owns Wi-Fi (`ppwifi`) and
# Bluetooth (`ppbt`): they load the radio modules, run wpa_supplicant /
# bluetoothd / bluealsad and stop them in the right order.  linkSlot must not
# start a second wpa_supplicant or bluetoothd; these helpers talk to ppwifi /
# ppbt and expose the control sockets the scripts already use.
#
# No `sort`/`mktemp`/`rfkill` here: PaperPlane's BusyBox stages only its
# required applets (plus sed/awk/wc/cmp/devmem).

slot_pp_is_paperplane() {
	case "${SLOT_PLATFORM:-}" in
	paperplane) return 0 ;;
	esac
	[ -n "${PAPERPLANE_RUN:-}" ] && return 0
	[ -n "${PAPERPLANE_REQUEST:-}" ] && return 0
	return 1
}

SLOT_PPWIFI="${SLOT_PPWIFI:-/lib/paperplane/ppwifi}"
SLOT_PPBT="${SLOT_PPBT:-/lib/paperplane/ppbt}"
SLOT_PPWIFI_RUN="${SLOT_PPWIFI_RUN:-/run/ppwifi}"
SLOT_PPWIFI_CTRL="${SLOT_PPWIFI_CTRL:-$SLOT_PPWIFI_RUN/wpa}"
SLOT_PPWIFI_WPA_CLI="${SLOT_PPWIFI_WPA_CLI:-/usr/sbin/wpa_cli}"
SLOT_PPBT_RUN="${SLOT_PPBT_RUN:-/run/ppbt}"
SLOT_PPBT_DBUS="${SLOT_PPBT_DBUS:-unix:path=/run/dbus/system_bus_socket}"

# The wireless interface from PaperPlane's /etc/ppwifi/device.conf (wlan0).
slot_pp_wifi_iface() {
	_iface=
	if [ -r /etc/ppwifi/device.conf ]; then
		_iface=$(sed -n "s/^PPWIFI_IFACE='\(.*\)'\$/\1/p" /etc/ppwifi/device.conf 2>/dev/null | head -n 1)
	fi
	[ -n "$_iface" ] || _iface=wlan0
	printf '%s\n' "$_iface"
}

# --- Wi-Fi through ppwifi -------------------------------------------------

# The ppwifi state word: off | starting | on | stopping | stuck.
slot_pp_wifi_state() {
	"$SLOT_PPWIFI" status 2>/dev/null | sed -n 's/^state=//p' | head -n 1
}

slot_pp_wifi_field() {
	"$SLOT_PPWIFI" status 2>/dev/null | sed -n "s/^$1=//p" | head -n 1
}

_slot_pp_wifi_wait() { # state tenths-of-second-limit
	_want=$1
	_lim=$2
	_i=0
	while [ "$_i" -lt "$_lim" ]; do
		[ "$(slot_pp_wifi_state)" = "$_want" ] && return 0
		sleep 0.25 2>/dev/null || sleep 1
		_i=$((_i + 1))
	done
	return 1
}

slot_pp_wifi_radio_on() {
	[ "$(slot_pp_wifi_state)" = on ] && return 0
	"$SLOT_PPWIFI" on >/dev/null 2>&1 || true
	_slot_pp_wifi_wait on "${SLOT_PPWIFI_ON_WAIT:-120}"
}

slot_pp_wifi_radio_off() {
	[ "$(slot_pp_wifi_state)" = off ] && return 0
	"$SLOT_PPWIFI" off >/dev/null 2>&1 || true
	_slot_pp_wifi_wait off "${SLOT_PPWIFI_OFF_WAIT:-80}"
}

# Connect SSID [PSK] through ppwifi (detached; waits for an IPv4 address).
# The SSID is passed as hex so any UTF-8 / space survives the shell.
slot_pp_wifi_connect() {
	_ssid=$1
	_psk=${2:-}
	slot_pp_wifi_radio_on || return 1
	_hex=$(printf '%s' "$_ssid" | od -An -tx1 | tr -d ' \n')
	[ -n "$_hex" ] || return 1
	if [ -n "$_psk" ]; then
		"$SLOT_PPWIFI" connect_hex "$_hex" "$_psk" >/dev/null 2>&1 || return 1
	else
		"$SLOT_PPWIFI" connect_hex "$_hex" >/dev/null 2>&1 || return 1
	fi
	_i=0
	_lim=${SLOT_PPWIFI_CONNECT_WAIT:-240}
	while [ "$_i" -lt "$_lim" ]; do
		_status=$("$SLOT_PPWIFI" status 2>/dev/null)
		_ws=$(printf '%s\n' "$_status" | sed -n 's/^wpa_state=//p' | head -n 1)
		_ip=$(printf '%s\n' "$_status" | sed -n 's/^ip=//p' | head -n 1)
		if [ "$_ws" = COMPLETED ] && [ -n "$_ip" ]; then
			return 0
		fi
		_st=$(printf '%s\n' "$_status" | sed -n 's/^state=//p' | head -n 1)
		case "$_st" in
		off | stuck) return 1 ;;
		esac
		_cs=$(printf '%s\n' "$_status" | sed -n 's/^connect=//p' | head -n 1)
		case "$_cs" in
		error* | failed*) return 1 ;;
		esac
		sleep 0.25 2>/dev/null || sleep 1
		_i=$((_i + 1))
	done
	return 1
}

# Associate to an AP and wait for wpa_state=COMPLETED only (no DHCP wait):
# linkSlot's P2P hotspot has no DHCP server and assigns a static peer IP.
slot_pp_wifi_associate() {
	_ssid=$1
	_psk=${2:-}
	slot_pp_wifi_radio_on || return 1
	_hex=$(printf '%s' "$_ssid" | od -An -tx1 | tr -d ' \n')
	[ -n "$_hex" ] || return 1
	if [ -n "$_psk" ]; then
		"$SLOT_PPWIFI" connect_hex "$_hex" "$_psk" >/dev/null 2>&1 || return 1
	else
		"$SLOT_PPWIFI" connect_hex "$_hex" >/dev/null 2>&1 || return 1
	fi
	_i=0
	_lim=${SLOT_PPWIFI_ASSOC_WAIT:-160}
	while [ "$_i" -lt "$_lim" ]; do
		[ "$(slot_pp_wifi_field wpa_state)" = COMPLETED ] && return 0
		case "$(slot_pp_wifi_state)" in
		off | stuck) return 1 ;;
		esac
		sleep 0.25 2>/dev/null || sleep 1
		_i=$((_i + 1))
	done
	return 1
}

# --- Bluetooth through ppbt ----------------------------------------------

# Export the address of ppbt's private system bus for bluetoothctl & friends.
slot_pp_bt_env() {
	DBUS_SYSTEM_BUS_ADDRESS="${DBUS_SYSTEM_BUS_ADDRESS:-$SLOT_PPBT_DBUS}"
	export DBUS_SYSTEM_BUS_ADDRESS
}

slot_pp_bt_state() {
	"$SLOT_PPBT" status 2>/dev/null | sed -n 's/^state=//p' | head -n 1
}

slot_pp_bt_field() {
	"$SLOT_PPBT" status 2>/dev/null | sed -n "s/^$1=//p" | head -n 1
}

slot_pp_bt_on() {
	slot_pp_bt_env
	[ "$(slot_pp_bt_state)" = on ] && return 0
	"$SLOT_PPBT" on >/dev/null 2>&1 || true
	_i=0
	_lim=${SLOT_PPBT_ON_WAIT:-160}
	while [ "$_i" -lt "$_lim" ]; do
		[ "$(slot_pp_bt_state)" = on ] && return 0
		sleep 0.25 2>/dev/null || sleep 1
		_i=$((_i + 1))
	done
	return 1
}

slot_pp_bt_off() {
	[ "$(slot_pp_bt_state)" = off ] && return 0
	"$SLOT_PPBT" off >/dev/null 2>&1 || true
	_i=0
	_lim=${SLOT_PPBT_OFF_WAIT:-120}
	while [ "$_i" -lt "$_lim" ]; do
		[ "$(slot_pp_bt_state)" = off ] && return 0
		sleep 0.25 2>/dev/null || sleep 1
		_i=$((_i + 1))
	done
	return 1
}

# The loopback card ppbt's relay plays into while an A2DP device is connected
# (run/ppbt/summary audio_card=N), empty when none.
slot_pp_bt_audio_card() {
	card=
	if [ -r "$SLOT_PPBT_RUN/summary" ]; then
		card=$(sed -n 's/^audio_card=//p' "$SLOT_PPBT_RUN/summary" 2>/dev/null | head -n 1)
	fi
	printf '%s\n' "$card"
}
