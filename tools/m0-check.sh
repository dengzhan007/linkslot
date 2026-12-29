#!/bin/sh
# PaperPlane 真机前置环境探针：一次性收集 linkSlot 集成所需的环境事实。
# 用法（在 PaperPlane 掌机上执行）：
#   sh /mnt/games/System/linkSlot/tools/m0-check.sh > /mnt/games/m0-check.log 2>&1
# 然后把 m0-check.log 取回开发机。本脚本只读，不修改任何配置。

ROOT="${SLOT_ROOT:-/mnt/games}"
SD="$ROOT"

section() {
	echo
	echo "===== $* ====="
}

run() {
	echo "--- $*"
	"$@" 2>&1
}

section "paperplane"
cat /etc/paperplane-device 2>&1
cat /etc/paperplane-build-id 2>&1
cat /etc/os-release 2>&1
run uname -a

section "storage"
cat /proc/mounts 2>&1 | grep -E 'games|mmc|ext4|vfat|exfat'
run df -h "$SD"
run df -h /

section "clock"
run date
run date -u
ls -l /dev/rtc* 2>&1

section "network interfaces"
run ip addr show
run ip route
/lib/paperplane/ppwifi status 2>&1
wpa_cli -p /run/ppwifi/wpa -i wlan0 status 2>&1
cat /etc/resolv.conf 2>&1

section "tools"
ls -l /usr/bin/curl /usr/sbin/wpa_cli /bin/ip /lib/paperplane/ppwifi /lib/paperplane/ppbt 2>&1
command -v sha256sum 2>&1
command -v wget 2>&1

section "frontend files"
ls -l /frontend/linkslot/start.sh "$SD/System/linkSlot/bin/linkslot" "$SD/System/linkSlot/shell/launch.sh" "$SD/System/linkSlot/shell/linkslot.sh" 2>&1
ls -l /lib/ld-linux-aarch64.so.1 2>&1

section "resource"
run free
cat /proc/cpuinfo 2>&1 | grep -E 'model name|Hardware|Processor' | head -3

section "summary"
echo "把上面输出（或 m0-check.log）交给开发机，用于确认："
echo "  1) PaperPlane 设备型号与构建号（/etc/paperplane-device、paperplane-build-id）"
echo "  2) GAMES（/mnt/games）文件系统与挂载参数"
echo "  3) ppwifi 网络连接状态与时钟"
echo "  4) System/linkSlot 启动脚本与动态 loader 是否就位"
