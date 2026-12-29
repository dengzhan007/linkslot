# linkSlot on PaperPlane

PaperPlane 底座接入配置。设计见 [`doc/paperplane-port-design.md`](../doc/paperplane-port-design.md)。

## 组成

| 路径 | 作用 |
|---|---|
| `frontend/frontend.json` | PaperPlane frontend 描述（`name=linkslot`，overlay，GAMES 目录骨架） |
| `frontend/overlay/frontend/linkslot/start.sh` | rootfs 里唯一的文件：挂载 GAMES、导出环境、exec 卡上的 `System/linkSlot/shell/launch.sh` |
| `scripts/frontend.sh` | PaperPlane 前端仓库入口（`build quick\|full\|none`、`verify FOLDER`、`check IMAGE ROOTFS`） |
| `tests/check_frontend.py` | 校验前端目录；给了 PaperPlane checkout 时直接跑它的 `load_frontend` / `check_game_dirs` |

应用本体仍在 GAMES 卡上（`System/linkSlot/**`、`Games/**`、`linkSlot/**`），首期不搬进只读 rootfs，
现有 zip 覆盖升级继续可用。

> 提交到 git 时保留 `paperplane/frontend/overlay/frontend/linkslot/start.sh` 的可执行位
> （`git update-index --chmod=+x paperplane/frontend/overlay/frontend/linkslot/start.sh`），
> PaperPlane 镜像构建器按源文件权限把 overlay 拷进只读 rootfs。

## 构建镜像

PaperPlane 官方要求 macOS Apple silicon + Docker。在 PaperPlane 仓库里：

```sh
# 1) 准备卡内容：把现有 linkSlot 发布包（linkslot-vX.Y.Z-h700.zip）解压到 GAMES 根
# 2) 组镜像：rootfs 只加 /frontend/linkslot/start.sh
python3 -I tools/build_image.py --device rg34xx \
    --frontend /path/to/linkslot/paperplane/frontend
```

或在 PaperPlane fork 的 `tools/make_image.sh` 里把 `linkslot` 映射到
`paperplane/scripts/frontend.sh`（返回 `FRONTEND_DIR=...`）。

### 本地基于官方 PaperPlane 底包注入（`scripts/inject-official-image.sh`）

`inject-official-image.sh <官方底包.img.xz> <输出.img.xz> <start.sh> <payload目录> <slot-quickboot>`：
- **默认注入绿灯 U-Boot**（`prebuilt/uboot-green/u-boot-sunxi-with-spl.bin`，`CONFIG_LED_STATUS_BIT=268` = PI12 绿灯），
  避免官方原版 U-Boot（`267` = PI11 红灯）在上电到 `start.sh` 之间亮红灯。注入前会校验 eGON 魔数/长度/校验和、
  体积上限及同名 `.sha256` 旁车文件，并同步重写 `SYSTEM-A` 里的 `/etc/paperplane-loader`
  （`LOADER_SECTORS` / `LOADER_SHA256` 按 PaperPlane 官方 `loader_conf` 算法计算），保证系统日志 loader 自检 `match=yes`。
- `SLOT_UBOOT_BIN=<路径>` 指定其它 U-Boot；显式 `SLOT_UBOOT_BIN=""` 或 `SLOT_KEEP_STOCK_UBOOT=1` 才保留底包原版 U-Boot（会打印醒目 WARNING）。
- `build-green-uboot.sh` 支持可选 `SLOT_UBOOT_DL_CACHE=<目录>`：缓存中 sha256 匹配源码 tar 包直接复用，便于离线/弱网重编。

设备识别：`/etc/paperplane-device` 的 `PP_DEVICE_NAME`（`Anbernic RG34XX` 等）由
`slot-device` 读取并映射到 linkSlot 的 target；`start.sh` 也透传 `SLOT_DEVICE`。

## 运行时行为（PaperPlane 契约）

- **关机/重启**：不执行 `poweroff`/`reboot`，写 `$PAPERPLANE_REQUEST`（`poweroff` / `reboot`）后退出；
  PaperPlane 的 `boot.sh` 负责卸载 GAMES、停服务并执行。交接前先 `set_backlight(0)` 熄灭背光：`paperplane_request()`
  以 `process::exit(0)` 结束，不会运行 KMS/EGL 析构，不熄屏会让最后一帧在 PaperPlane 停 Wi‑Fi、卸载分区的约 1.6 秒内继续显示，看起来像卡在菜单页。
- **启动**：卡上 `System/linkSlot/shell/launch.sh` 只跑 PaperPlane（导出 `SLOT_PLATFORM=paperplane`、`SLOT_ROOT=/mnt/games`），
  单循环拉起 `linkslot`：退出码 0 按 `$PAPERPLANE_REQUEST` 交还 PaperPlane（无有效请求则报 78 防止系统误判），
  74 拉起 `--supervise-app` 跑应用卡带后回到书架，75 拉起 `--host` 跑 TV 主机模式后回到手持前端。
- **开机日志**：`start.sh` 默认写入 `$PAPERPLANE_RUN/diag`，打开 PaperPlane 自带的 Diagnostic logs，使每次启动在
  首帧后由系统 logger 写出 `GAMES/PaperPlane/logs/system-<n>.txt` 与 `.csv`（含 U-Boot/内核启动标记和
  `/run/paperplane` 各阶段 uptime），Web 一键导出会连同 `PaperPlane/run/**` 一起打包。需做无插桩的正式性能对比时，
  在卡上创建空文件 `linkSlot/Config/boot_log.off` 即可关闭系统记录（该次启动会在 `startup.log` 留一行说明）。
  `startup.log` 自身每行也带 `/proc/uptime`，可与 `slot-startup-r2.log`、`slot.log` 对齐。
- **内置手柄（H700 主线）**：`gpio-keys-gamepad`（以及带摇杆机型的 `H700 Gamepad`）发射 Linux `BTN_*` 码，
  但 A/B/X/Y 等以机壳上的印刷标签为准（例如 A=305、B=304、X=308、Y=307、方向键=544–547）。
  linkSlot 内置手柄使用 `PadMap::PaperPlane` 表解码，外置 USB/蓝牙手柄使用 `PadMap::Standard` 表。
- **显示**：PaperPlane 上使用 DRM/KMS + GBM + Mesa 的 `KmsSurface`（`eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR)`、
  页翻转等待 vblank），显示后端仅此一条 KMS 路径，无 fbdev 分支。
- **TV 主机模式**：PaperPlane 上走 DRM 路径（`session::begin_host_drm` + `NativeSurface::new_kms_hdmi`），
  由 DRM 选 HDMI connector 与 host 模式（优先 1280x720，其次 1920x1080），不碰 vendor `/dev/disp`；
  自检读 `/sys/class/drm/card*-HDMI-A-*/status` 与外接电源。`launch.sh` 处理退出码 75：
  运行 `--host` 后自动回到手持前端。
- **Wi-Fi 休眠钩子**：linkSlot 不做 suspend-to-RAM，因此 `frontend.json` 声明 `wifi_sleep_hook: true`（条件为空成立，
  `ppwifi` 允许打开 Wi-Fi）。**如果以后实现休眠，必须在进入/退出休眠前后调用 `ppwifi suspend` / `ppwifi resume`**。
- **Wi-Fi**：`slot-wifi.sh` / `linkslot-net.sh` 通过 `slot-paperplane.sh` 调用 `ppwifi`（`status/on/off/scan/
  scan_results/connect_hex`），用 ppwifi 的 `/run/ppwifi/wpa` 控制口与 `/usr/sbin/wpa_cli`；不再自起 supplicant/udhcpc。
  **热点/P2P（`linkslot-link.sh link host|join`）**：PaperPlane 的 wpa_supplicant 不含 AP/P2P，host 模式改用
  **随卡携带的 `hostapd 2.10`**（`paperplane/hostapd/`，构建时复制到 `System/linkSlot/hostapd/{sbin,lib}`，含
  libnl/OpenSSL 共享库，以 `LD_LIBRARY_PATH` 运行，不改 rootfs；见 `HOSTAPD.md`）在 wlan0 起 5 GHz AP，
  join 走 ppwifi 关联 + 静态 10.42.0.x/24；`link down` 清理并恢复 ppwifi。
- **休眠（§4.4）**：`POST /api/suspend`（或 `linkslot --suspend`）写 `$AGS_RUN/suspend.request`，主循环 flush 存档后
  执行 `ppwifi suspend` → `ppbt suspend` → 写 `/sys/power/state` 的 `mem`（阻塞到唤醒）→ `ppbt resume` → `ppwifi resume`，
  再重新 `make_current` 继续渲染；`frontend.json` 的 `wifi_sleep_hook: true` 对应这套真实钩子。
- **蓝牙**：`slot-bt.sh` 通过 `slot-paperplane.sh` 调 `ppbt` 开关/等待状态，`bluetoothctl`/`hciconfig` 用
  PaperPlane rootfs 的 Debian 版并走 ppbt 的私有系统总线（`DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket`）；
  A2DP 路由写 ppbt 的 relay 回环卡（`run/ppbt/summary` 的 `audio_card=N`）。
- **LED**：`led.rs` 只使用 sysfs LED 类（`led_available()` 检查是否存在可用的 sysfs 指示灯，按名字 `work/green`、
  `lowpwr/red`、`chg/charge/orange` 发现），`SysfsPwm` 以 10 ms 软件 PWM 实现 BlinkSlow/BlinkFast/Breathe 与 BGM 律动亮度
  （2.2 伽马，绿/红/交替）；不调用外部 LED 命令，也不写 `/dev/mem` GPIO。
- **系统更新**：`system_update.rs` 封装 `/usr/sbin/ppupdate`（`check/online/download/install`）并解析行协议；
  Web 端提供 `GET /api/system-update`、`POST /api/system-update/{check,download,install}`（install 只接受
  `GAMES/Update/*.update`）。应用层 zip 升级（`/api/upgrade`）不变。
- **开机画面**：`inject-official-image.sh` 默认 `SLOT_DISABLE_BOOTLOGO=1`（内核 cmdline 加 `logo.nologo`，与 CI
  `disable_bootlogo: true` 一致），关闭 PaperPlane 官方内核内置的像素纸飞机 logo；`start.sh` 在 `mount_games` 之后、
  首启 `linkslot.tar` 解包与前端启动之前立即后台启动 `slot-quickboot`（向 `/dev/tty0` 不打印文字以免 fbcon 覆盖画面）。
  `slot-quickboot` 内嵌原生 640×480 `bootlogo.bmp`（RGB565 RLE，无 320×240 降采样模糊），按 `cover` 等比裁切 +
  双线性插值满屏绘制到 `/dev/fb0`（720×480 面板无左右黑边，上下仅裁背景安全边距），一直保留到 `slot` 首帧 KMS
  提交后写 `committed` 无缝退出。设 `SLOT_DISABLE_BOOTLOGO=0` 可保留 PaperPlane 内核 logo；`SLOT_QUICKBOOT=0` 或
  `linkSlot/Config/fastboot.off` 可关闭 quickboot。`scripts/make-kernel-logo.py` 仍可用于改写 PaperPlane 源码树的
  内核 logo 补丁（仅重编内核时生效，不影响官方底包）。**GBA BIOS 开机动画**由前端内的 `PaperPlaneIntroPlayer` 播放
  （卡上 `linkSlot/Metadata/gba_boot.anim` 且 `linkSlot/Config/boot_intro.conf` 为 `mode = gba_bios` 时），此时 `start.sh`
  写 `bootanim.played` 抑制静态 `slot-quickboot`；若该配置在首启解包 `linkslot.tar` 后才出现，解包后会立即写 `committed`
  让已启动的 quickboot 退出，避免遮挡 BIOS 动画。

## 校验

```sh
python3 paperplane/tests/check_frontend.py                 # 结构自检（不需要 PaperPlane 仓库）
python3 paperplane/tests/check_frontend.py ../paperplane   # 用 PaperPlane 的 load_frontend 校验
sh card/test-paperplane-launch.sh                          # launch.sh 启动与交接循环（含 host / 应用交接）
sh card/test-paperplane-wireless.sh                        # WiFi/BT 适配层（mock ppwifi/ppbt）
python3 paperplane/scripts/make-kernel-logo.py --height 200 --out /tmp/logo.ppm
sh paperplane/scripts/frontend.sh build quick              # 打印 FRONTEND_DIR=...
sh tools/probe-paperplane.sh > probe.txt                   # 真机 /sys 清单（开放问题 §9）
```
