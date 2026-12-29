#!/bin/sh
# linkSlot 按需联网脚本（PaperPlane：ppwifi）。
#
# 用法：
#   linkslot-net.sh status    # 检查 ppwifi 是否已联网（wpa_state=COMPLETED 且有 IP）
#   linkslot-net.sh up        # 连接指定 SSID（LINKSLOT_WIFI_SSID/PSK）或开启 Wi-Fi 射频
#
# 进度/错误只写 stderr，stdout 保持为空（契约由调用方 CLI 负责）。
#   AGS_LINKSLOT_SSID / LINKSLOT_WIFI_SSID          Wi-Fi SSID（CLI 注入）
#   AGS_LINKSLOT_PSK  / LINKSLOT_WIFI_PSK           Wi-Fi 密码（CLI 注入）
set -u

. "$(dirname "$0")/slot-paperplane.sh"

SSID="${AGS_LINKSLOT_SSID:-${LINKSLOT_WIFI_SSID:-}}"
PSK="${AGS_LINKSLOT_PSK:-${LINKSLOT_WIFI_PSK:-}}"

log() {
	echo "linkslot-net: $*" >&2
}

case "${1:-}" in
status)
	if [ "$(slot_pp_wifi_state)" != on ]; then
		log "Wi-Fi 未连接（ppwifi 未开启）"
		exit 1
	fi
	ws=$(slot_pp_wifi_field wpa_state)
	ip=$(slot_pp_wifi_field ip)
	if [ "$ws" = COMPLETED ] && [ -n "$ip" ]; then
		log "已连接：ssid=$(slot_pp_wifi_field ssid) ip=$ip"
		exit 0
	fi
	log "Wi-Fi 未关联（wpa_state=${ws:-unknown}）"
	exit 1
	;;
up)
	if [ -n "$SSID" ]; then
		if slot_pp_wifi_connect "$SSID" "$PSK"; then
			log "网络已连接：ip=$(slot_pp_wifi_field ip)"
			exit 0
		fi
		log "连接 Wi-Fi 失败：$SSID"
		exit 1
	fi
	if slot_pp_wifi_radio_on; then
		exit 0
	fi
	log "开启 Wi-Fi 失败（ppwifi）"
	exit 1
	;;
*)
	echo "usage: linkslot-net.sh status|up" >&2
	exit 2
	;;
esac
