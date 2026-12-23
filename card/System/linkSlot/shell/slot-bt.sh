#!/bin/sh
# linkSlot 设备端蓝牙控制脚本。
#
# 设计目标：
#   - 只做“设备侧动作”，前端（Rust）负责 UI/状态机/音频路由；
#   - stdout 是机器可读契约，进度/错误只写 stderr（中文）和蓝牙日志；
#   - 原厂 BaseOS 已有 bluetoothctl / bluealsa / setBluetooth.sh，脚本只编排，
#     不打包/不替换这些系统组件；
#   - 与 slot-wifi.sh 共用 /run/slot-wireless.lock，避免两边同时 reload 8821cs。
#
# 用法：
#   slot-bt.sh probe
#   slot-bt.sh status
#   slot-bt.sh start | stop
#   slot-bt.sh scan [seconds]
#   slot-bt.sh pair MAC
#   slot-bt.sh connect MAC
#   slot-bt.sh disconnect MAC
#   slot-bt.sh forget MAC
#   slot-bt.sh route MAC
#   slot-bt.sh unroute
#   slot-bt.sh volume [0-100]
#
# 可用环境变量覆盖（便于测试/极简系统，风格同 slot-wifi.sh）：
#   AGS_BTCTL / AGS_BLUEALSA / AGS_BLUEALSAD / AGS_SYSTEMCTL / AGS_RFKILL
#   AGS_DBUS_DAEMON / AGS_VENDOR_BT / AGS_HCI_PATH / AGS_DBUS_SOCKET
#   AGS_BT_LOCK / AGS_BT_LOCK_WAIT / AGS_BT_LOG / AGS_BT_ALIAS
#   AGS_BT_ALSA_HOME / AGS_BT_BLUEALSA_PID / AGS_BT_SCAN_WAIT / AGS_BT_SCAN_MAX
#   AGS_BT_PAIR_WAIT / AGS_BT_CONNECT_TIMEOUT / AGS_HCICONFIG / AGS_KILLALL / AGS_AMIXER
set -u

SCRIPT_DIR=$(dirname "$0")
# 脚本位于 <卡根>/System/linkSlot/shell/：向上三级才是卡根。
ROOT=$(CDPATH= cd "$SCRIPT_DIR/../../.." 2>/dev/null && pwd) || ROOT=.
if [ -n "${SLOT_ROOT:-}" ]; then
	ROOT="$SLOT_ROOT"
fi
if [ -n "${AGS_BT_ROOT:-}" ]; then
	ROOT="$AGS_BT_ROOT"
fi

LC_ALL=C
export LC_ALL

BTCTL="${AGS_BTCTL:-bluetoothctl}"
BLUEALSA="${AGS_BLUEALSA:-bluealsa}"
BLUEALSAD="${AGS_BLUEALSAD:-bluealsad}"
SYSTEMCTL="${AGS_SYSTEMCTL:-systemctl}"
RFKILL="${AGS_RFKILL:-rfkill}"
DBUS_DAEMON="${AGS_DBUS_DAEMON:-dbus-daemon}"
VENDOR_BT="${AGS_VENDOR_BT:-/mnt/vendor/ctrl/setBluetooth.sh}"
HCI_PATH="${AGS_HCI_PATH:-/sys/class/bluetooth/hci0}"
DBUS_SOCKET="${AGS_DBUS_SOCKET:-/run/dbus/system_bus_socket}"
LOCK="${AGS_BT_LOCK:-/run/slot-wireless.lock}"
LOCK_WAIT="${AGS_BT_LOCK_WAIT:-10}"
ALIAS="${AGS_BT_ALIAS:-linkSlot}"
BLUEALSA_PID_FILE="${AGS_BT_BLUEALSA_PID:-/run/slot-bt-bluealsa.pid}"
# Logs stay with the other linkSlot logs under <card>/linkSlot/Logs.
BLUEALSA_LOG="${AGS_BT_BLUEALSA_LOG:-$ROOT/linkSlot/Logs/bluealsa.log}"
ALSA_HOME="${AGS_BT_ALSA_HOME:-${SLOT_ALSA_HOME:-${HOME:-}}}"
[ -n "$ALSA_HOME" ] || ALSA_HOME="$ROOT/linkSlot"
HCICONFIG="${AGS_HCICONFIG:-hciconfig}"
KILLALL="${AGS_KILLALL:-killall}"
AMIXER="${AGS_AMIXER:-amixer}"
LOG_LEVEL="${LINKSLOT_LOG_LEVEL:-info}"
LOG_FILE="${AGS_BT_LOG:-$ROOT/linkSlot/Logs/bluetooth.log}"
LOG_MAX=1048576
# BaseOS' setBluetooth.sh powers hci0 with the legacy HCI_DEV_UP ioctl.
# BlueZ must own at least one power transition or the kernel never builds the
# BLE SMP context ("SMP security requested but not available"). Remember the
# one forced mgmt cycle across slot-bt.sh invocations until reboot/stop.
MGMT_MARK="${AGS_BT_MGMT_MARK:-/run/slot-bt-mgmt-ok}"

SCAN_WAIT="${AGS_BT_SCAN_WAIT:-15}"
SCAN_MAX="${AGS_BT_SCAN_MAX:-64}"
PAIR_WAIT="${AGS_BT_PAIR_WAIT:-8}"
CONNECT_TIMEOUT="${AGS_BT_CONNECT_TIMEOUT:-10}"
HIDRAW_SYS="${AGS_HIDRAW_SYS:-/sys/class/hidraw}"
HIDRAW_DEV="${AGS_HIDRAW_DEV:-/dev}"

case "$SCAN_WAIT" in '' | *[!0-9]*) SCAN_WAIT=15 ;; esac
case "$SCAN_MAX" in '' | *[!0-9]*) SCAN_MAX=64 ;; esac
case "$PAIR_WAIT" in '' | *[!0-9]*) PAIR_WAIT=8 ;; esac
case "$CONNECT_TIMEOUT" in '' | *[!0-9]*) CONNECT_TIMEOUT=10 ;; esac

# PaperPlane (doc/paperplane-port-design.md §4.7): ppbt owns the radio,
# bluetoothd, its private system D-Bus, bluealsad and the A2DP relay.  The
# script keeps its stdout contract; power on/off go through ppbt and the
# control tools come from PaperPlane's Debian userland on ppbt's bus.
. "$SCRIPT_DIR/slot-paperplane.sh"
PAPERPLANE=0
slot_pp_is_paperplane && PAPERPLANE=1
if [ "$PAPERPLANE" = 1 ]; then
	slot_pp_bt_env
	BTCTL="${AGS_BTCTL:-/usr/bin/bluetoothctl}"
	HCICONFIG="${AGS_HCICONFIG:-/usr/bin/hciconfig}"
	BLUEALSA="${AGS_BLUEALSA:-/usr/bin/bluealsa}"
	BLUEALSAD="${AGS_BLUEALSAD:-/usr/bin/bluealsad}"
	VENDOR_BT="${AGS_VENDOR_BT:-/nonexistent/paperplane-setBluetooth.sh}"
	SYSTEMCTL="${AGS_SYSTEMCTL:-/bin/false}"
fi

MAC_PATTERN='^\([0-9A-Fa-f][0-9A-Fa-f]:\)\{5\}[0-9A-Fa-f][0-9A-Fa-f]$'

mkdir -p "$(dirname "$LOG_FILE")" 2>/dev/null || true
[ -f "$LOG_FILE" ] && [ "$(wc -c <"$LOG_FILE" 2>/dev/null || echo 0)" -gt "$LOG_MAX" ] \
	&& mv -f "$LOG_FILE" "$LOG_FILE.1" 2>/dev/null

log() {
	echo "slot-bt: $*" >&2
	printf '%s %s\n' "$(date '+%F %T')" "$*" >>"$LOG_FILE" 2>/dev/null || true
}

debug() {
	[ "$LOG_LEVEL" = debug ] && log "[debug] $*"
	return 0
}

# --- diagnostics ------------------------------------------------------

one_line() {
	tr '\r\n' '  ' | sed 's/  */ /g'
}

log_file() {
	file=$1
	prefix=$2
	[ -s "$file" ] || return 0
	while IFS= read -r line; do
		log "$prefix: $line"
	done <"$file"
}

debug_file() {
	[ "$LOG_LEVEL" = debug ] && log_file "$1" "$2"
	return 0
}

diag_versions() {
	debug "diag: kernel: $(uname -a 2>/dev/null | one_line)"
	if have "$BTCTL"; then
		debug "diag: bluetoothctl: $(btctl --version 2>&1 | one_line)"
	fi
	if have bluetoothd; then
		debug "diag: bluetoothd: $(run_bounded 5 bluetoothd --version 2>&1 | one_line)"
	fi
	if have "$RFKILL"; then
		debug "diag: rfkill: $(run_bounded 5 "$RFKILL" list bluetooth 2>&1 | one_line)"
	fi
	if have "$BTCTL"; then
		debug "diag: adapter: $(btctl show 2>&1 | one_line)"
	fi
	if [ -f "$ROOT/linkSlot/Logs/crash/cores.log" ]; then
		debug "diag: recent crashes: $(tail -n 3 "$ROOT/linkSlot/Logs/crash/cores.log" 2>/dev/null | one_line)"
	fi
}

diag_device() {
	mac=$1
	have "$BTCTL" || return 0
	debug "diag: info $mac: $(btctl info "$mac" 2>&1 | one_line)"
	debug "diag: paired: $(btctl devices Paired 2>&1 | one_line)"
}

diag_hid() {
	debug "diag: uhid: $(ls -l /dev/uhid 2>&1 | one_line)"
	debug "diag: input nodes: $(ls /dev/input/event* 2>/dev/null | one_line)"
	debug "diag: hidraw: $(ls /sys/class/hidraw 2>/dev/null | one_line)"
	debug "diag: bluetoothd: $(ps w 2>/dev/null | grep '[b]luetoothd' | one_line)"
	for dir in /usr/lib/bluetooth/plugins /usr/libexec/bluetooth/plugins; do
		[ -d "$dir" ] && debug "diag: plugins $dir: $(ls "$dir" 2>/dev/null | one_line)"
	done
	if have dmesg; then
		kernel_bt=$(dmesg 2>/dev/null | grep -iE 'bluetooth|hid|uhid' | tail -n 8 | one_line)
		debug "diag: kernel bt/hid: $kernel_bt"
		case "$kernel_bt" in
		*'SMP security requested but not available'*)
			log "diag: kernel reported BLE SMP not ready (incomplete mgmt power cycle, or the remote did not enter pairing mode; not a definitive kernel limitation)"
			;;
		esac
	fi
}

switch_led_solid() {
	for dir in "$HIDRAW_SYS"/hidraw*; do
		[ -d "$dir" ] || continue
		uevent="$dir/device/uevent"
		[ -f "$uevent" ] || continue
		grep -qiE 'HID_ID=.*057[Ee].*2009|HID_NAME=Pro Controller' "$uevent" 2>/dev/null || continue
		raw="$HIDRAW_DEV/$(basename "$dir")"
		[ -w "$raw" ] || continue
		packet="/tmp/slot-bt-switch-led.$$"
		# HID output report 0x01: subcommand 0x30, all four player LEDs solid.
		printf '\001\000\000\001\100\100\000\001\100\100\060\017' >"$packet" 2>/dev/null || {
			rm -f "$packet" 2>/dev/null || true
			continue
		}
		dd if=/dev/zero bs=1 count=37 >>"$packet" 2>/dev/null || {
			rm -f "$packet" 2>/dev/null || true
			continue
		}
		if dd if="$packet" of="$raw" bs=49 count=1 2>/dev/null; then
			log "switch-led: $raw solid"
		else
			log "switch-led: $raw write failed"
		fi
		rm -f "$packet" 2>/dev/null || true
	done
}

# BLE HID 手柄必须由内核 uhid + BlueZ HOG/input 插件创建 /dev/input 节点。
# 先确保 uhid 模块在；音频不需要它，所以这里只告警不阻断蓝牙开启。
ensure_uhid() {
	[ -e /dev/uhid ] && {
		debug "uhid: /dev/uhid present"
		return 0
	}
	if have modprobe; then
		debug "uhid: modprobe uhid"
		run_bounded 5 modprobe uhid >/dev/null 2>&1 || true
	fi
	if [ -e /dev/uhid ]; then
		log "uhid: loaded /dev/uhid"
		return 0
	fi
	log "uhid: /dev/uhid is missing; Bluetooth gamepads cannot create input nodes"
	return 1
}

pair_reason() {
	file=$1
	if grep -q 'Pairing successful' "$file" 2>/dev/null; then
		printf '配对过程成功但随后 bond 被取消/手柄掉线：检查手柄是否仍处于配对模式，并确认适配器没有在配对后立刻断开 BLE 链路'
	elif grep -q 'AuthenticationCanceled' "$file" 2>/dev/null; then
		printf 'AuthenticationCanceled：手柄取消了认证，通常是没有进入配对模式，或仍连着/配对着其它主机'
	elif grep -q 'AuthenticationFailed' "$file" 2>/dev/null; then
		printf 'AuthenticationFailed：认证失败，检查手柄配对模式和旧配对记录'
	elif grep -q 'AuthenticationRejected' "$file" 2>/dev/null; then
		printf 'AuthenticationRejected：手柄拒绝了配对请求'
	elif grep -q 'ConnectionTimeout' "$file" 2>/dev/null; then
		printf 'ConnectionTimeout：手柄没有响应'
	elif grep -q 'AlreadyExists' "$file" 2>/dev/null; then
		printf 'AlreadyExists：BlueZ 里已有残留设备记录'
	elif grep -q 'org.bluez.Error' "$file" 2>/dev/null; then
		grep -o 'org\.bluez\.Error\.[A-Za-z]*' "$file" | head -n 1
	else
		printf '未识别的 bluetoothctl 失败原因'
	fi
}

pair_hint() {
	log "pair hint: 让手柄进入配对模式；Xbox 手柄开机后长按顶部配对键（Pair）约 3 秒，直到 Xbox 灯快速闪烁；先在手机/电脑上移除旧配对；若仍失败，请关闭再开启蓝牙或重启设备后重试"
}

have() { command -v "$1" >/dev/null 2>&1; }

sleep_short() {
	sleep 0.25 2>/dev/null || sleep 1
}

# 把一次系统调用限制在 $1 秒内；没有 timeout 时退化为直接执行（由 Rust Job
# 的总超时兜底）。
run_bounded() {
	seconds=$1
	shift
	if have timeout; then
		timeout "$seconds" "$@"
		return $?
	fi
	"$@" </dev/null
}

btctl() { run_bounded "${BTCTL_TIMEOUT:-5}" "$BTCTL" "$@"; }
btctl_long() {
	seconds=${1:-20}
	shift
	run_bounded "$seconds" "$BTCTL" "$@"
}

valid_mac() {
	expr "${1:-}" : "$MAC_PATTERN" >/dev/null 2>&1
}

# --- 锁 ---------------------------------------------------------------

LOCK_HELD=0
release_lock() {
	[ "$LOCK_HELD" = 1 ] || return 0
	rm -rf "$LOCK" 2>/dev/null || true
	LOCK_HELD=0
}

acquire_lock() {
	[ "$LOCK_HELD" = 1 ] && return 0
	tries=0
	while ! mkdir "$LOCK" 2>/dev/null; do
		pid=$(cat "$LOCK/pid" 2>/dev/null || true)
		if [ -n "$pid" ] && ! kill -0 "$pid" 2>/dev/null; then
			log "removing stale lock from pid $pid"
			rm -rf "$LOCK" 2>/dev/null || true
			continue
		fi
		tries=$((tries + 1))
		if [ "$tries" -ge "$LOCK_WAIT" ]; then
			log "wireless module is busy (lock $LOCK)"
			return 1
		fi
		sleep_short
	done
	printf '%s\n' "$$" >"$LOCK/pid" 2>/dev/null || true
	LOCK_HELD=1
	trap 'release_lock' EXIT HUP INT TERM
	return 0
}

# --- 组件探测 ---------------------------------------------------------

vendor_present() { [ -x "$VENDOR_BT" ]; }
hci_present() { [ -e "$HCI_PATH" ]; }

pick_bluealsa() {
	if have "$BLUEALSA"; then
		BLUEALSA_BIN="$BLUEALSA"
		return 0
	fi
	if have "$BLUEALSAD"; then
		BLUEALSA_BIN="$BLUEALSAD"
		return 0
	fi
	return 1
}

bluealsa_running() {
	if [ -f "$BLUEALSA_PID_FILE" ]; then
		pid=$(cat "$BLUEALSA_PID_FILE" 2>/dev/null || true)
		if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
			return 0
		fi
	fi
	have pidof || return 1
	pidof bluealsa >/dev/null 2>&1 || pidof bluealsad >/dev/null 2>&1
}

probe_supported() {
	if ! have "$BTCTL"; then
		PROBE_REASON="缺少 $BTCTL"
		return 1
	fi
	if [ "$PAPERPLANE" = 1 ]; then
		if [ -x "$SLOT_PPBT" ] && [ "$(slot_pp_bt_field available)" = 1 ]; then
			return 0
		fi
		if [ -r /etc/ppbt/device.conf ]; then
			return 0
		fi
		PROBE_REASON="PaperPlane 镜像没有蓝牙（/etc/ppbt/device.conf）"
		return 1
	fi
	if ! hci_present && ! vendor_present; then
		PROBE_REASON="没有蓝牙适配器，也缺少 $VENDOR_BT"
		return 1
	fi
	return 0
}

# --- 上电 -------------------------------------------------------------

ensure_dbus() {
	if [ "$PAPERPLANE" = 1 ]; then
		# ppbt starts the private system bus together with bluetoothd.
		[ -e "$DBUS_SOCKET" ]
		return
	fi
	[ -e "$DBUS_SOCKET" ] && return 0
	if ! have "$DBUS_DAEMON"; then
		log "system D-Bus socket $DBUS_SOCKET is missing and $DBUS_DAEMON is unavailable"
		return 1
	fi
	mkdir -p "$(dirname "$DBUS_SOCKET")" 2>/dev/null || true
	log "starting system D-Bus"
	# dbus-daemon --system stays in the foreground; own it as a background
	# process and wait for the socket instead of timing it out.
	"$DBUS_DAEMON" --system >/dev/null 2>&1 &
	i=0
	while [ ! -e "$DBUS_SOCKET" ] && [ "$i" -lt 20 ]; do
		sleep_short
		i=$((i + 1))
	done
	[ -e "$DBUS_SOCKET" ]
}

wait_hci() {
	limit=${1:-7}
	i=0
	while ! hci_present && [ "$i" -lt "$limit" ]; do
		sleep_short
		i=$((i + 1))
	done
	hci_present
}

attach_vendor() {
	if [ "$PAPERPLANE" = 1 ]; then
		# ppbt loads the chip modules and binds hci0; nothing to attach here.
		return 0
	fi
	if hci_present; then
		debug "hci0 already present"
		return 0
	fi
	if ! vendor_present; then
		log "no hci0 and no vendor Bluetooth script"
		return 1
	fi
	# vendor 脚本自己用 /tmp/.init_bt 防重入；中断后残留会让它拒绝初始化。
	rm -f /tmp/.init_bt 2>/dev/null || true
	log "attaching Bluetooth UART via $VENDOR_BT"
	if ! run_bounded 10 /bin/sh "$VENDOR_BT" init >/dev/null 2>&1; then
		log "vendor Bluetooth init failed"
		return 1
	fi
	if ! wait_hci 7; then
		log "timed out waiting for $HCI_PATH"
		return 1
	fi
	if ! run_bounded 10 /bin/sh "$VENDOR_BT" enable >/dev/null 2>&1; then
		log "vendor Bluetooth enable failed (adapter is present, continuing)"
	fi
	return 0
}

start_bluealsa() {
	if [ "$PAPERPLANE" = 1 ]; then
		# ppbt runs bluealsad (A2DP source) and the loopback relay itself.
		bluealsa_running || sleep_short
		return 0
	fi
	if ! pick_bluealsa; then
		log "bluealsa/bluealsad is missing; Bluetooth audio will be unavailable"
		return 1
	fi
	if bluealsa_running; then
		debug "bluealsa already running"
		return 0
	fi
	mkdir -p "$(dirname "$BLUEALSA_LOG")" 2>/dev/null || true
	: >"$BLUEALSA_LOG" 2>/dev/null || true
	# 原厂 bluealsa 5.x：A2DP source；不要加 --a2dp-volume（原厂 BlueZ 的
	# transport Volume 属性可能晚于连接出现，部分耳机会被拉到 0）。
	"$BLUEALSA_BIN" -p a2dp-source --initial-volume=100 </dev/null >>"$BLUEALSA_LOG" 2>&1 &
	bp=$!
	printf '%s\n' "$bp" >"$BLUEALSA_PID_FILE" 2>/dev/null || true
	i=0
	while [ "$i" -lt 20 ]; do
		if ! kill -0 "$bp" 2>/dev/null; then
			log "bluealsa exited during startup"
			tail -n 20 "$BLUEALSA_LOG" 2>/dev/null | while IFS= read -r line; do log "bluealsa: $line"; done
			rm -f "$BLUEALSA_PID_FILE" 2>/dev/null || true
			return 1
		fi
		# 让守护进程完成 D-Bus 注册；route 侧还有重试兜底。
		if [ "$i" -ge 2 ]; then
			log "bluealsa A2DP source is ready"
			return 0
		fi
		sleep_short
		i=$((i + 1))
	done
	log "bluealsa did not stay up"
	rm -f "$BLUEALSA_PID_FILE" 2>/dev/null || true
	return 1
}

stop_bluealsa() {
	if [ "$PAPERPLANE" = 1 ]; then
		# ppbt's off stops bluealsad and the relay in its own order.
		return 0
	fi
	if [ -f "$BLUEALSA_PID_FILE" ]; then
		pid=$(cat "$BLUEALSA_PID_FILE" 2>/dev/null || true)
		[ -n "$pid" ] && kill "$pid" 2>/dev/null || true
		rm -f "$BLUEALSA_PID_FILE" 2>/dev/null || true
	fi
	if have "$KILLALL"; then
		"$KILLALL" bluealsa >/dev/null 2>&1 || true
		"$KILLALL" bluealsad >/dev/null 2>&1 || true
	fi
}

ensure_adapter() {
	if [ "$PAPERPLANE" = 1 ]; then
		slot_pp_bt_on || return 1
		wait_hci 6 || true
		powered=0
		i=0
		while [ "$i" -lt 20 ]; do
			if btctl show 2>/dev/null | grep -q 'Powered: yes'; then
				powered=1
				break
			fi
			btctl power on >/dev/null 2>&1 || true
			sleep_short
			i=$((i + 1))
		done
		[ "$powered" = 1 ]
		return
	fi
	if ! hci_present; then
		attach_vendor || return 1
	fi
	if ! have "$SYSTEMCTL"; then
		if have bluetoothd; then
			debug "systemctl missing; starting bluetoothd directly"
			bluetoothd >/dev/null 2>&1 &
		fi
	else
		run_bounded 10 "$SYSTEMCTL" start bluetooth >/dev/null 2>&1 || true
	fi
	powered=0
	i=0
	while [ "$i" -lt 20 ]; do
		if btctl show 2>/dev/null | grep -q 'Powered: yes'; then
			powered=1
			break
		fi
		btctl power on >/dev/null 2>&1 || true
		sleep_short
		i=$((i + 1))
	done
	[ "$powered" = 1 ] || return 1
	if [ ! -e "$MGMT_MARK" ]; then
		# The legacy hciconfig up in BaseOS' setBluetooth.sh leaves the SMP
		# context uninitialised. A verified BlueZ-management power cycle
		# repairs it. bluetoothctl 5.66 occasionally segfaults mid-command, so
		# wait for Powered:no / Powered:yes and retry once instead of assuming
		# the cycle happened and writing the marker anyway.
		log "adapter was powered outside BlueZ; forcing one mgmt power cycle for BLE SMP"
		mgmt_ok=0
		attempt=0
		while [ "$attempt" -lt 2 ] && [ "$mgmt_ok" = 0 ]; do
			attempt=$((attempt + 1))
			btctl power off >/dev/null 2>&1 || true
			off=0
			i=0
			while [ "$i" -lt 8 ]; do
				if btctl show 2>/dev/null | grep -q 'Powered: no'; then
					off=1
					break
				fi
				sleep_short
				i=$((i + 1))
			done
			if [ "$off" != 1 ]; then
				log "mgmt power cycle: adapter did not power off (attempt $attempt)"
				sleep_short
				continue
			fi
			btctl power on >/dev/null 2>&1 || true
			i=0
			while [ "$i" -lt 16 ]; do
				if btctl show 2>/dev/null | grep -q 'Powered: yes'; then
					mgmt_ok=1
					break
				fi
				sleep_short
				i=$((i + 1))
			done
			if [ "$mgmt_ok" != 1 ]; then
				log "mgmt power cycle: adapter did not power back on (attempt $attempt)"
			fi
		done
		if [ "$mgmt_ok" != 1 ]; then
			log "mgmt power cycle failed; BLE SMP may remain unavailable until Bluetooth restarts"
			btctl power on >/dev/null 2>&1 || true
		fi
		: >"$MGMT_MARK" 2>/dev/null || true
	fi
	return 0
}

# --- 设备信息 ---------------------------------------------------------

device_name() {
	out=$1
	name=$(printf '%s\n' "$out" | sed -n 's/^[[:space:]]*Name:[[:space:]]*//p' | head -n 1)
	if [ -z "$name" ]; then
		name=$(printf '%s\n' "$out" | sed -n 's/^[[:space:]]*Alias:[[:space:]]*//p' | head -n 1)
	fi
	printf '%s' "$name"
}

device_kind() {
	out=$1
	icon=$(printf '%s\n' "$out" | sed -n 's/^[[:space:]]*Icon:[[:space:]]*//p' | head -n 1)
	case "$icon" in
	audio-*) printf 'audio'; return 0 ;;
	input-gaming* | input-joystick* | input-gamepad*) printf 'pad'; return 0 ;;
	esac
	class=$(printf '%s\n' "$out" | sed -n 's/^[[:space:]]*Class:[[:space:]]*//p' | head -n 1)
	class=${class#0x}
	class=$(printf '%s' "$class" | sed 's/^0*//')
	case "$class" in
	24* | 04*) printf 'audio'; return 0 ;;
	25* | 05*) printf 'pad'; return 0 ;;
	esac
	printf 'other'
}

device_a2dp() {
	out=$1
	printf '%s\n' "$out" | grep -qi '0000110a-0000-1000-8000-00805f9b34fb' && {
		printf '1'
		return 0
	}
	printf '%s\n' "$out" | grep -qi '0000110b-0000-1000-8000-00805f9b34fb' && printf '1' || printf '0'
}

sanitize_name() {
	printf '%s' "$1" | tr '\n\t|' '  /'
}

print_device() {
	mac=$1
	info=$2
	name=$(sanitize_name "$(device_name "$info")")
	[ -n "$name" ] || name="$mac"
	kind=$(device_kind "$info")
	paired=0
	connected=0
	printf '%s\n' "$info" | grep -q 'Paired: yes' && paired=1
	printf '%s\n' "$info" | grep -q 'Connected: yes' && connected=1
	a2dp=0
	[ "$connected" = 1 ] && a2dp=$(device_a2dp "$info")
	printf 'dev=%s|%s|%s|%s|%s|%s\n' "$mac" "$name" "$kind" "$paired" "$connected" "$a2dp"
}

# --- 路由 -------------------------------------------------------------

write_route() {
	mac=$1
	mkdir -p "$ALSA_HOME" 2>/dev/null || true
	tmp="$ALSA_HOME/.asoundrc.slot-bt.$$"
	if [ "$PAPERPLANE" = 1 ]; then
		# ppbt's relay copies what programs play to the loopback card
		# (run/ppbt/summary audio_card=N) to the connected A2DP device.
		card=$(slot_pp_bt_audio_card)
		if [ -n "$card" ]; then
			cat >"$tmp" <<EOF2
# slot-bt: PaperPlane A2DP relay output (remove this file to return to the speaker)
pcm.!default {
    type plug
    slave.pcm "plughw:$card,0"
}

ctl.!default {
    type hw
    card $card
}
EOF2
			if ! mv -f "$tmp" "$ALSA_HOME/.asoundrc" 2>/dev/null; then
				rm -f "$tmp" 2>/dev/null || true
				log "cannot write $ALSA_HOME/.asoundrc"
				return 1
			fi
			sync 2>/dev/null || true
			return 0
		fi
	fi
	cat >"$tmp" <<EOF
# slot-bt: Bluetooth A2DP output (remove this file to return to the speaker)
defaults.bluealsa.device "$mac"

pcm.!default {
    type plug
    slave.pcm {
        type bluealsa
        device "$mac"
        profile "a2dp"
        delay 0
    }
}

ctl.!default {
    type bluealsa
}
EOF
	if ! mv -f "$tmp" "$ALSA_HOME/.asoundrc" 2>/dev/null; then
		rm -f "$tmp" 2>/dev/null || true
		log "cannot write $ALSA_HOME/.asoundrc"
		return 1
	fi
	# Let ALSA see the file on a card that may have been remounted.
	sync 2>/dev/null || true
	return 0
}

remove_route() {
	rm -f "$ALSA_HOME/.asoundrc" 2>/dev/null || true
	return 0
}

# --- 子命令 -----------------------------------------------------------

do_probe() {
	printf 'supported=%s\n' "$(probe_supported && echo yes || echo no)"
	if probe_supported; then :; else printf 'reason=%s\n' "${PROBE_REASON:-unsupported}"; fi
	if pick_bluealsa; then printf 'audio=ready\n'; else printf 'audio=missing\n'; fi
	if vendor_present; then printf 'vendor=present\n'; else printf 'vendor=absent\n'; fi
	if hci_present; then printf 'adapter=present\n'; else printf 'adapter=absent\n'; fi
	return 0
}

do_status() {
	adapter=absent
	hci_present && adapter=present
	state=off
	if btctl show 2>/dev/null | grep -q 'Powered: yes'; then
		state=on
		adapter=present
	fi
	audio=missing
	bluealsa_running && audio=ready
	debug "status: state=$state adapter=$adapter audio=$audio"
	printf 'state=%s\nadapter=%s\naudio=%s\n' "$state" "$adapter" "$audio"

	if [ "$adapter" = absent ] || ! have "$BTCTL"; then
		return 0
	fi
	paired=$(btctl devices Paired 2>/dev/null || true)
	if [ -z "$paired" ] || ! printf '%s\n' "$paired" | grep -q '^Device '; then
		paired=$(btctl paired-devices 2>/dev/null || true)
	fi
	printf '%s\n' "$paired" | while IFS= read -r line; do
		case "$line" in
		'Device '*)
			rest=${line#Device }
			mac=${rest%% *}
			valid_mac "$mac" || continue
			info=$(btctl info "$mac" 2>/dev/null || true)
			print_device "$mac" "$info"
			;;
		esac
	done
	return 0
}

do_start() {
	acquire_lock || return 1
	if ! probe_supported; then
		log "Bluetooth unsupported: ${PROBE_REASON:-unknown}"
		return 1
	fi
	if [ "$PAPERPLANE" = 1 ]; then
		if ! slot_pp_bt_on; then
			log "ppbt did not turn Bluetooth on"
			return 1
		fi
		slot_pp_bt_env
		audio=missing
		bluealsa_running && audio=ready
		ensure_uhid || true
		printf 'state=on\nadapter=present\naudio=%s\n' "$audio"
		return 0
	fi
	ensure_dbus || {
		log "system D-Bus is unavailable"
		return 1
	}
	if have "$RFKILL"; then
		run_bounded 5 "$RFKILL" unblock bluetooth >/dev/null 2>&1 || true
	fi
	if ! hci_present; then
		# 共享 8821cs 还在枚举时，vendor 脚本会挂不上；给无线模块一点时间。
		wait_hci 4 || true
	fi
	attach_vendor || return 1
	ensure_adapter || {
		log "adapter exists but BlueZ did not power it on"
		return 1
	}
	ensure_uhid || true
	diag_versions
	btctl pairable on >/dev/null 2>&1 || true
	btctl discoverable on >/dev/null 2>&1 || true
	btctl system-alias "$ALIAS" >/dev/null 2>&1 || true

	audio=missing
	start_bluealsa && audio=ready
	printf 'state=on\nadapter=present\naudio=%s\n' "$audio"
	return 0
}

do_stop() {
	acquire_lock || return 1
	remove_route
	if [ "$PAPERPLANE" = 1 ]; then
		slot_pp_bt_off || log "ppbt did not turn Bluetooth off"
		printf 'state=off\n'
		return 0
	fi
	stop_bluealsa
	debug "stop: powering adapter off"
	have "$BTCTL" && btctl scan off >/dev/null 2>&1 || true
	have "$BTCTL" && btctl power off >/dev/null 2>&1 || true
	if have "$SYSTEMCTL"; then
		run_bounded 10 "$SYSTEMCTL" stop bluetooth >/dev/null 2>&1 || true
	fi
	have "$HCICONFIG" && "$HCICONFIG" hci0 down >/dev/null 2>&1 || true
	if have "$KILLALL"; then
		"$KILLALL" rtk_hciattach >/dev/null 2>&1 || true
	fi
	have "$RFKILL" && run_bounded 5 "$RFKILL" block bluetooth >/dev/null 2>&1 || true
	rm -f /tmp/.init_bt "$MGMT_MARK" 2>/dev/null || true
	printf 'state=off\n'
	return 0
}

do_scan() {
	acquire_lock || return 1
	if ! have "$BTCTL"; then
		log "missing $BTCTL"
		return 1
	fi
	wait=${1:-$SCAN_WAIT}
	case "$wait" in '' | *[!0-9]*) wait=$SCAN_WAIT ;; esac
	if ! btctl show 2>/dev/null | grep -q 'Powered: yes'; then
		log "Bluetooth is off; power it on before scanning"
		return 1
	fi
	debug "scan: wait=${wait}s adapter=$(btctl show 2>/dev/null | one_line)"
	tmp="${TMPDIR:-/tmp}/slot-bt-scan.$$"
	: >"$tmp" 2>/dev/null || tmp=/tmp/slot-bt-scan.$$
	rc=0
	if have timeout; then
		{
			printf 'scan on\n'
			sleep "$wait" 2>/dev/null || sleep 1
			printf 'devices\n'
			printf 'scan off\n'
			printf 'quit\n'
		} | timeout "$((wait + 15))" "$BTCTL" >"$tmp" 2>&1 || rc=$?
	else
		{
			printf 'scan on\n'
			sleep "$wait" 2>/dev/null || sleep 1
			printf 'devices\n'
			printf 'scan off\n'
			printf 'quit\n'
		} | "$BTCTL" >"$tmp" 2>&1 || rc=$?
	fi
	debug "scan: rc=$rc lines=$(wc -l <"$tmp" 2>/dev/null || echo 0)"
	debug_file "$tmp" "scan raw"
	count=0
	grep '^Device ' "$tmp" 2>/dev/null | awk '!seen[$2]++' | while IFS= read -r line; do
		rest=${line#Device }
		mac=${rest%% *}
		name=${rest#* }
		[ "$name" = "$rest" ] && name=
		valid_mac "$mac" || continue
		count=$((count + 1))
		[ "$count" -gt "$SCAN_MAX" ] && break
		info=$(btctl info "$mac" 2>/dev/null || true)
		kind=$(device_kind "$info")
		[ -n "$name" ] || name=$(device_name "$info")
		[ -n "$name" ] || name="$mac"
		name=$(sanitize_name "$name")
		debug "scan: candidate $mac '$name' kind=$kind"
		printf '%s\t%s\t%s\n' "$mac" "$name" "$kind"
	done
	rm -f "$tmp" 2>/dev/null || true
	return 0
}

validate_mac() {
	valid_mac "${1:-}" && return 0
	log "invalid Bluetooth address: ${1:-}"
	return 1
}

do_pair() {
	mac=${1:-}
	validate_mac "$mac" || return 2
	acquire_lock || return 1
	ensure_adapter || return 1
	ensure_uhid || true
	diag_versions
	diag_device "$mac"
	btctl pairable on >/dev/null 2>&1 || true
	if btctl info "$mac" 2>/dev/null | grep -q 'Paired: yes'; then
		btctl trust "$mac" >/dev/null 2>&1 || true
		log "pair: $mac is already paired"
		printf 'paired=1\n'
		return 0
	fi
	pair_out="/tmp/slot-bt-pair.$$"
	# 交互会话放在前面：Xbox 手柄在 BLE 上会先报 Pairing successful，再立刻
	# Paired:no；agent 必须一直活着，pair 后立即 trust + connect 才能把 bond
	# 留住。一次性 --agent pair 退出得太早，正好错过这个窗口。
	log "pair: interactive with scan on"
	rc=0
	if have timeout; then
		{
			printf 'pairable on\n'
			printf 'agent NoInputNoOutput\n'
			# 注册 agent 是异步 D-Bus 调用；不等它落定就发 default-agent，
			# bluetoothctl 会先报 "No agent is registered"。
			sleep_short
			printf 'default-agent\n'
			sleep_short
			printf 'scan on\n'
			sleep 1 2>/dev/null || sleep_short
			printf 'pairable on\n'
			printf 'trust %s\n' "$mac"
			printf 'pair %s\n' "$mac"
			sleep 1 2>/dev/null || sleep_short
			printf 'trust %s\n' "$mac"
			printf 'connect %s\n' "$mac"
			sleep "$PAIR_WAIT" 2>/dev/null || sleep 1
			printf 'info %s\n' "$mac"
			printf 'scan off\n'
			printf 'quit\n'
		} | timeout "$((PAIR_WAIT + 20))" "$BTCTL" >"$pair_out" 2>&1 || rc=$?
	else
		{
			printf 'pairable on\n'
			printf 'agent NoInputNoOutput\n'
			# 注册 agent 是异步 D-Bus 调用；不等它落定就发 default-agent，
			# bluetoothctl 会先报 "No agent is registered"。
			sleep_short
			printf 'default-agent\n'
			sleep_short
			printf 'scan on\n'
			sleep 1 2>/dev/null || sleep_short
			printf 'pairable on\n'
			printf 'trust %s\n' "$mac"
			printf 'pair %s\n' "$mac"
			sleep 1 2>/dev/null || sleep_short
			printf 'trust %s\n' "$mac"
			printf 'connect %s\n' "$mac"
			sleep "$PAIR_WAIT" 2>/dev/null || sleep 1
			printf 'info %s\n' "$mac"
			printf 'scan off\n'
			printf 'quit\n'
		} | "$BTCTL" >"$pair_out" 2>&1 || rc=$?
	fi
	log "pair: interactive rc=$rc"
	debug_file "$pair_out" "pair interactive"
	diag_hid
	# BlueZ 有时先报 Paired: yes，再在同一秒把 bond 删掉。给它一拍再判定。
	sleep 1 2>/dev/null || sleep_short
	if ! btctl info "$mac" 2>/dev/null | grep -q 'Paired: yes'; then
		# 其它设备仍可回退到一次性 --agent pair。
		log "pair: interactive did not stick; one-shot retry"
		fallback_out="/tmp/slot-bt-pair-fallback.$$"
		rc=0
		btctl_long 10 --agent NoInputNoOutput pair "$mac" >"$fallback_out" 2>&1 || rc=$?
		log "pair: one-shot rc=$rc"
		debug_file "$fallback_out" "pair one-shot"
		cat "$fallback_out" >>"$pair_out" 2>/dev/null || true
		rm -f "$fallback_out" 2>/dev/null || true
	fi
	if ! btctl info "$mac" 2>/dev/null | grep -q 'Paired: yes'; then
		log "pairing $mac failed"
		tail -n 20 "$pair_out" 2>/dev/null | while IFS= read -r line; do log "pair: $line"; done
		log "pair: reason: $(pair_reason "$pair_out")"
		log "pair: info: $(btctl info "$mac" 2>/dev/null | one_line)"
		log "pair: adapter: $(btctl show 2>/dev/null | one_line)"
		pair_hint
		diag_device "$mac"
		rm -f "$pair_out" "/tmp/slot-bt-pair-fallback.$$" 2>/dev/null || true
		return 1
	fi
	btctl trust "$mac" >/dev/null 2>&1 || true
	log "pair: $mac paired"
	diag_hid
	switch_led_solid
	debug_file "$pair_out" "pair success"
	rm -f "$pair_out" "/tmp/slot-bt-pair-fallback.$$" 2>/dev/null || true
	printf 'paired=1\n'
	return 0
}

do_connect() {
	mac=${1:-}
	validate_mac "$mac" || return 2
	acquire_lock || return 1
	ensure_adapter || return 1
	diag_device "$mac"
	btctl trust "$mac" >/dev/null 2>&1 || true
	connect_out="/tmp/slot-bt-connect.$$"
	connected=0
	attempt=0
	# BlueZ 偶尔会返回 rc=0 却没有真正连上（connect: Attempting... 后
	# Connected 仍是 no）。每次最多等 CONNECT_TIMEOUT 秒并自动重试一次，
	# 两次预算仍落在 Rust 侧 25 秒任务超时之内。
	while [ "$attempt" -lt 2 ]; do
		attempt=$((attempt + 1))
		rc=0
		btctl_long "$CONNECT_TIMEOUT" connect "$mac" >"$connect_out" 2>&1 || rc=$?
		log "connect: $mac attempt=$attempt rc=$rc"
		debug_file "$connect_out" "connect"
		if btctl info "$mac" 2>/dev/null | grep -q 'Connected: yes'; then
			connected=1
			break
		fi
		if [ "$attempt" -lt 2 ]; then
			sleep_short
		fi
	done
	if [ "$connected" = 1 ]; then
		log "connect: $mac connected"
		diag_hid
		sleep_short
		switch_led_solid
		rm -f "$connect_out" 2>/dev/null || true
		printf 'connected=1\n'
		return 0
	fi
	log "connecting $mac failed"
	tail -n 20 "$connect_out" 2>/dev/null | while IFS= read -r line; do log "connect: $line"; done
	log "connect: info: $(btctl info "$mac" 2>/dev/null | one_line)"
	diag_device "$mac"
	diag_hid
	rm -f "$connect_out" 2>/dev/null || true
	return 1
}

do_disconnect() {
	mac=${1:-}
	validate_mac "$mac" || return 2
	acquire_lock || return 1
	log "disconnect: $mac"
	diag_device "$mac"
	btctl disconnect "$mac" >/dev/null 2>&1 || true
	debug "disconnect: info after: $(btctl info "$mac" 2>/dev/null | one_line)"
	printf 'connected=0\n'
	return 0
}

do_forget() {
	mac=${1:-}
	validate_mac "$mac" || return 2
	acquire_lock || return 1
	log "forget: $mac"
	if [ -f "$ALSA_HOME/.asoundrc" ] && grep -q "$mac" "$ALSA_HOME/.asoundrc" 2>/dev/null; then
		remove_route
	fi
	btctl disconnect "$mac" >/dev/null 2>&1 || true
	btctl remove "$mac" >/dev/null 2>&1 || true
	printf 'paired=0\n'
	return 0
}

do_route() {
	mac=${1:-}
	validate_mac "$mac" || return 2
	acquire_lock || return 1
	if ! pick_bluealsa; then
		log "bluealsa/bluealsad is missing; cannot route audio"
		return 1
	fi
	start_bluealsa || return 1
	if ! write_route "$mac"; then
		return 1
	fi
	printf 'route=bluealsa\n'
	return 0
}

do_unroute() {
	remove_route
	printf 'route=default\n'
	return 0
}

do_volume() {
	value=${1:-100}
	case "$value" in '' | *[!0-9]*) value=100 ;; esac
	[ "$value" -le 100 ] || value=100
	if ! have "$AMIXER"; then
		return 0
	fi
	ctl=$("$AMIXER" -D bluealsa scontrols 2>/dev/null | sed -n "s/^Simple mixer control '\([^']*\)'.*/\1/p" | head -n 1)
	[ -n "$ctl" ] || return 0
	"$AMIXER" -D bluealsa sset "$ctl" -M "${value}%" >/dev/null 2>&1 || true
	return 0
}

case "${1:-}" in
probe) do_probe ;;
status) do_status ;;
start) do_start ;;
stop) do_stop ;;
scan)
	shift
	do_scan "${1:-}"
	;;
pair)
	shift
	do_pair "${1:-}"
	;;
connect)
	shift
	do_connect "${1:-}"
	;;
disconnect)
	shift
	do_disconnect "${1:-}"
	;;
forget)
	shift
	do_forget "${1:-}"
	;;
route)
	shift
	do_route "${1:-}"
	;;
unroute) do_unroute ;;
volume)
	shift
	do_volume "${1:-}"
	;;
*)
	echo "usage: slot-bt.sh probe|status|start|stop|scan [s]|pair MAC|connect MAC|disconnect MAC|forget MAC|route MAC|unroute|volume [n]" >&2
	exit 2
	;;
esac
