#!/bin/sh
# linkSlot 设备端 Wi-Fi 控制脚本（PaperPlane：ppwifi + wpa_cli）。
#
# 用法：
#   slot-wifi.sh status            # stdout: state=connected|disconnected / ssid= / ip=
#   slot-wifi.sh scan              # stdout: 每行 SSID<TAB>信号<TAB>加密(1/0)
#   slot-wifi.sh radio-status      # stdout: radio=on|off（Wi-Fi 无线电是否开启）
#   slot-wifi.sh radio on|off      # 开/关 Wi-Fi 无线电（rfkill + ip link），stdout: radio=on|off
#   slot-wifi.sh connect SSID PSK  # 委托 System/linkSlot/shell/linkslot-net.sh up 联网（空 PSK=开放网络）
#
# stdout 是给 slot 前端的机器可读契约；进度/错误只写 stderr（中文）。
# status/radio-status 永远 exit 0；scan/connect/radio on|off 失败返回非 0。
# radio off 后 scan 直接报错；connect 由 ppwifi 负责关联与联网。
#
# 可用环境变量覆盖（便于测试/无命令的极简系统，风格同 linkslot-net.sh）：
#   AGS_LINKSLOT_WLAN=wlan0                无线网卡名
#   AGS_WPA_CLI=wpa_cli                    wpa_cli 路径
#   AGS_WPA_SUPPLICANT=wpa_supplicant       wpa_supplicant 路径
#   AGS_IP=ip                              ip 命令路径
#   AGS_SLOT_WIFI_SCAN_WAIT_S=40           等待扫描结果的最多轮数（每轮 0.25s）
set -u

SCRIPT_DIR=$(dirname "$0")
# 脚本位于 <卡根>/System/linkSlot/shell/：向上三级才是卡根。
# （重构前脚本在 <卡根>/System/shell/，只向上两级——这正是 Wi-Fi 连不上的原因。）
ROOT=$(CDPATH= cd "$SCRIPT_DIR/../../.." 2>/dev/null && pwd) || ROOT=.
if [ -n "${SLOT_ROOT:-}" ]; then
	ROOT="$SLOT_ROOT"
fi
if [ -n "${AGS_SLOT_WIFI_ROOT:-}" ]; then
	ROOT="$AGS_SLOT_WIFI_ROOT"
fi

# 排序/去重只依赖数字键，C locale 可避免不同设备的 collation 差异。
LC_ALL=C
export LC_ALL

WLAN="${AGS_LINKSLOT_WLAN:-wlan0}"
WPA_CLI="${AGS_WPA_CLI:-wpa_cli}"
WPA_SUPPLICANT="${AGS_WPA_SUPPLICANT:-wpa_supplicant}"
IP="${AGS_IP:-ip}"
RFKILL="${AGS_RFKILL:-rfkill}"
CTRL_DIR="${AGS_CTRL_DIR:-/var/run/wpa_supplicant}"
TMP_CTRL="${AGS_SLOT_WIFI_CTRL:-/run/slot-wifi}"
TMP_CONF="${AGS_SLOT_WIFI_CONF:-$TMP_CTRL/wpa.conf}"
NET_SCRIPT="${AGS_SLOT_WIFI_NET_SCRIPT:-$ROOT/System/linkSlot/shell/linkslot-net.sh}"

# PaperPlane adapter (doc/paperplane-port-design.md §4.6): ppwifi owns
# wpa_supplicant there (ctrl_interface /run/ppwifi/wpa, wpa_cli in /usr/sbin,
# config GAMES/PaperPlane/wifi/wpa_supplicant.conf).  Radio on/off and connect
# go through ppwifi; status/scan use the same wpa_cli control socket.
. "$ROOT/System/linkSlot/shell/slot-paperplane.sh"
	CTRL_DIR="${AGS_CTRL_DIR:-$SLOT_PPWIFI_CTRL}"
	if [ -z "${AGS_WPA_CLI:-}" ] && [ -x "$SLOT_PPWIFI_WPA_CLI" ]; then
		WPA_CLI="$SLOT_PPWIFI_WPA_CLI"
	fi
	WLAN="${AGS_LINKSLOT_WLAN:-$(slot_pp_wifi_iface)}"

SCAN_WAIT="${AGS_SLOT_WIFI_SCAN_WAIT_S:-40}"
case "$SCAN_WAIT" in
'' | *[!0-9]*) SCAN_WAIT=40 ;;
esac

TAB=$(printf '\t')
SCAN_TEMP=0
LOG_LEVEL="${LINKSLOT_LOG_LEVEL:-info}"

log() {
	echo "slot-wifi: $*" >&2
}

debug() {
	[ "$LOG_LEVEL" = debug ] && echo "[debug] slot-wifi: $*" >&2
}

sleep_short() {
	sleep 0.25 2>/dev/null || sleep 1
}

# --- radio ----------------------------------------------------------------

# True (exit 0) 表示 Wi-Fi 无线电已开启。
# 优先 `rfkill list wifi`：任一 Soft/Hard blocked yes → off；有 wifi 设备且
# 未 blocked → on。rfkill 不存在/不识别 wifi 类型时退化为 `ip link show`
# 是否存在且处于 UP（无网卡则 off）。
radio_state() {
	[ "$(slot_pp_wifi_state)" = on ]
	return
}

do_radio_status() {
	debug "radio status requested"
	if radio_state; then
		printf 'radio=on\n'
	else
		printf 'radio=off\n'
	fi
	return 0
}

do_radio_on() {
	debug "radio on: before rfkill/link state"
	if slot_pp_wifi_radio_on; then
		printf 'radio=on\n'
		log "Wi-Fi 无线电已开启（ppwifi）"
		return 0
	fi
	log "开启 WiFi 失败（ppwifi 未就绪）"
	return 1
}

do_radio_off() {
	debug "radio off: before rfkill/link state"
	if slot_pp_wifi_radio_off; then
		printf 'radio=off\n'
		log "Wi-Fi 无线电已关闭（ppwifi）"
		return 0
	fi
	log "关闭 WiFi 失败（ppwifi 未就绪）"
	return 1
}

# --- status ---------------------------------------------------------------

wpa_state() {
	"$WPA_CLI" -p "$CTRL_DIR" -i "$WLAN" status 2>/dev/null |
		sed -n 's/^wpa_state=//p' | head -n 1
}

wpa_ssid() {
	"$WPA_CLI" -p "$CTRL_DIR" -i "$WLAN" status 2>/dev/null |
		sed -n 's/^ssid=//p' | head -n 1
}

wpa_ip() {
	"$WPA_CLI" -p "$CTRL_DIR" -i "$WLAN" status 2>/dev/null |
		sed -n 's/^ip_address=//p' | head -n 1
}

# 输出第一个可用的 IPv4 地址（排除 127/8 与 169.254/16）。
# 与 linkslot-net.sh 一致：不用 -o/-4，BusyBox 的 ip applet 未必实现。
wlan_ipv4() {
	ips=$("$IP" addr show dev "$WLAN" 2>/dev/null |
		sed -n 's/.*[[:space:]]inet[[:space:]]\([0-9][0-9.]*\)\/.*/\1/p')
	[ -n "$ips" ] || return 1
	for ip in $ips; do
		case "$ip" in
		127.* | 169.254.*) ;;
		*)
			echo "$ip"
			return 0
			;;
		esac
	done
	return 1
}

do_status() {
	debug "status: wpa_state=$(wpa_state || true) ssid=$(wpa_ssid || true) ip=$(wlan_ipv4 || true) rfkill=$(radio_state && echo on || echo off)"
	state=$(wpa_state || true)
	ssid=$(wpa_ssid || true)
	ip=$(wlan_ipv4 || true)
	[ -n "$ip" ] || ip=$(wpa_ip || true)
	if [ "$state" = COMPLETED ] && [ -n "$ip" ]; then
		printf 'state=connected\nssid=%s\nip=%s\n' "$ssid" "$ip"
		log "已连接：ssid=$ssid ip=$ip"
	else
		printf 'state=disconnected\nssid=\nip=\n'
		log "未连接：wpa_state=${state:-unknown}"
	fi
	return 0
}

# --- scan -----------------------------------------------------------------


# PaperPlane scan: ppwifi runs the scan and returns wpa_cli-shaped rows
# (bssid<TAB>freq<TAB>signal<TAB>flags<TAB>ssid).  Parsed with awk only:
# PaperPlane's BusyBox has no `sort`/`mktemp`.
parse_pp_scan_results() {
	awk -F '\t' '
		NF >= 5 && $1 != "bssid" && $5 != "" {
			ssid = $5
			gsub(/\t/, " ", ssid)
			sig = $3 + 0
			sec = ($4 ~ /WPA|RSN|WEP|SAE|OWE|EAP|802\.1X/) ? 1 : 0
			if (!(ssid in best)) { n++; names[n] = ssid; best[ssid] = sig; secv[ssid] = sec }
			else if (sig > best[ssid]) { best[ssid] = sig; secv[ssid] = sec }
		}
		END {
			for (i = 1; i <= n; i++)
				for (j = i + 1; j <= n; j++)
					if (best[names[j]] > best[names[i]]) { t = names[i]; names[i] = names[j]; names[j] = t }
			for (i = 1; i <= n; i++) printf "%s\t%d\t%d\n", names[i], best[names[i]], secv[names[i]]
		}'
}

do_scan() {
	SCAN_TEMP=0
	# 无线电关闭时没必要（也不应该）启动临时 supplicant。
	if ! radio_state; then
		log "WiFi 已关闭，无法扫描网络"
		return 1
	fi
	"$SLOT_PPWIFI" scan >/dev/null 2>&1 || true
	results=
	i=0
	while :; do
		if results=$("$SLOT_PPWIFI" scan_results 2>/dev/null); then
			if printf '%s\n' "$results" | sed -n '2p' | grep -q '[^[:space:]]'; then
				break
			fi
		fi
		[ "$i" -ge "$SCAN_WAIT" ] && break
		sleep_short
		i=$((i + 1))
	done
	if [ -z "$results" ]; then
		log "读取 Wi-Fi 扫描结果失败"
		return 1
	fi
	parse_pp_scan_results <<CTRL
$results
CTRL
	return $?
}

# --- connect --------------------------------------------------------------

do_connect() {
	ssid="${1:-}"
	psk="${2:-}"
	if [ -z "$ssid" ]; then
		log "用法：slot-wifi.sh connect SSID [PSK]"
		return 2
	fi
	log "正在连接 Wi-Fi：$ssid（ppwifi）"
	if slot_pp_wifi_connect "$ssid" "$psk"; then
		log "Wi-Fi 已连接：$ssid"
		return 0
	fi
	log "连接 Wi-Fi 失败：$ssid"
	return 1
}

case "${1:-}" in
status) do_status ;;
scan) do_scan ;;
radio-status) do_radio_status ;;
radio)
	shift
	case "${1:-}" in
	on) do_radio_on ;;
	off) do_radio_off ;;
	*)
		log "用法：slot-wifi.sh radio on|off"
		exit 2
		;;
	esac
	;;
connect)
	shift
	do_connect "$@"
	;;
*)
	echo "usage: slot-wifi.sh status|scan|radio-status|radio on|off|connect SSID [PSK]" >&2
	exit 2
	;;
esac
