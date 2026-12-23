# PaperPlane 热点（hostapd）

PaperPlane 的 `wpa_supplicant` 构建**故意不含 `CONFIG_AP` / `CONFIG_P2P`**
（见 `packages/wpa-supplicant/wpa_supplicant.config`），并且 rootfs 的
`packages/` 清单里没有 `hostapd`。为此 linkSlot **已在卡内随包携带 hostapd**：

- `paperplane/hostapd/`（Debian 13 trixie arm64 的 `hostapd 2.10` +
  `libnl-3/-genl-3/-route-3` 与 `libssl3/libcrypto3`，来源与许可证见
  `paperplane/hostapd/NOTICE.md`，已用 Debian trixie arm64 容器验证
  `hostapd -v` 正常运行）；
- `build/dist.sh` 与 `build/aarch64-linux.sh` 会把它复制到卡上
  `System/linkSlot/hostapd/{sbin,lib}`；
- `linkslot-link.sh` 的 PaperPlane 分支查找顺序：`$AGS_HOSTAPD`、`PATH`、
  `/usr/sbin/hostapd`、`System/linkSlot/hostapd/sbin/hostapd`、
  `System/linkSlot/bin/hostapd`；使用卡内那份时以
  `LD_LIBRARY_PATH=System/linkSlot/hostapd/lib` 运行，**不需要改 PaperPlane rootfs**。

运行时流程：`ppwifi on` 让模块/接口就绪 → 停 ppwifi 的 `wpa_supplicant`/`udhcpc`
→ `hostapd -B -P run/slotlink-hostapd.pid` 以 `nl80211` 在 `wlan0` 起
5 GHz AP（SSID `slotlink` / PSK `slotlink0`，频道 149）→
`ip addr add 10.42.0.1/24 dev wlan0`。热点没有 DHCP 服务器：
加入端 `link join` 通过 ppwifi 关联（不等 DHCP）后按 MAC 计算静态
`10.42.0.x/24`。`link down` 杀 hostapd、flush 地址，并按保存的 `enabled`
恢复 ppwifi。

兼容性：主线的 rtw88（8821cs）驱动需支持 AP 模式；若实机 `hostapd` 启动失败
（`host(pp): hostapd exit=…`），把 `link.trace` 与 `dmesg` 一并附上，必要时退回
「同一 Wi-Fi 路由器」联机模式。只在没有卡内 bundle（旧卡）且 rootfs 也没有
hostapd 时 `link host` 才会明确失败。
