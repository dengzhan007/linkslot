# Changelog

## v1.5.4（2026-12-30 构建）
**Web 设置页信息架构重组、OS 波浪开机动画默认开启，并包含 1.5.3 后的应用开发文档、Web 关于页作者卡片、应用内置配置页、模拟器快进与网页服务退出等修复。**

- **Web 设置页信息架构重组**：设置页由「通用 / 声音 / 游戏平台 / 主机 / 网络 / 维护 / 关于」重排为「启动 / 主界面外观 / 游戏与模拟器 / 声音与灯效 / 网络 / 系统 / 关于」7 个子标签；合并网络 WiFi 连接卡、语言与时间卡、日志与诊断卡；为设置卡片添加生效时机徽章（即时生效 / 保存后生效 / 重启后生效等）与警示条，低频选项折叠（开机动画、服务日志等）；窄屏标签栏支持横向滚动；新增根据当前可见卡片动态生成的吸顶页内目录（少于 3 张自动隐藏）与平滑跳转；中英文翻译同步补齐，旧翻译 key 保留。版本号保持 `1.5.4` 不变。
- **OS 波浪开机动画默认开启**：开机等待期间（quickboot 首帧）底部 OS 胶囊里的红色液面以 16 帧循环 / 20 fps 轻晃，保留原 Logo 与文字清晰；可在 Web「设置 → 启动 → 开机画面 → OS 波浪开机动画」开关控制，默认开启，显式关闭会写入 `wave_anim=0`；仅静态 Logo 模式生效，GBA BIOS 开机动画模式下自动关闭且不叠加；书架或续玩首帧一就绪立即切换，不强制播完动画，几乎不增加开机等待；Web 端提供实时预览。版本号保持 `1.5.4` 不变。
- **掌机网络服务器地址页按 B 退出增加二次确认**：地址/端口显示页按 B（以及此前等价的 A/M）不再直接停止服务，而是弹出确认框，提供「直接关闭」（停止网络服务器并隐藏弹窗）与「后台运行，只关闭弹窗」（保留服务并回到主界面）两个选项；按 B 取消确认返回地址页。该确认框与「网络服务器自启」开关无关：自启开启且服务已在后台运行时重新打开「网络服务器」仍立即显示 IP/端口地址页；选择「直接关闭」后会抑制自启在本次 Wi-Fi 连接内立刻重新拉起服务，直到下次 Wi-Fi 连接、手动打开网络服务器或切换自启开关。弹出确认/关闭操作保持非阻塞，并补充中英文翻译与渲染/交互回归测试；版本号保持 `1.5.4` 不变。
- **Web 关于页新增作者卡片**：在「关于」标签页补齐与掌机端关于/感谢页面一致的作者信息——作者 `@bilibili 泡面loading`、当前项目版本、免费使用声明、本机名称、构建号/日期、项目地址链接，以及感谢名单（`@Bilibili 仲冬临沧的十一月`、`@bilibili CrazySix`、`@QQ 林中一滴水`、测试人员 `@QQ 无聊的乌贼`）；`/api/status` 增加 `build.serial/dirty/date` 字段供页面显示构建信息，中英文翻译同步补齐。版本号保持 `1.5.4` 不变。
- **应用卡带开发与配置文档（Web `/app-docs`）**：为应用开发者补充完整中文指南 `doc/app-cart-developer-guide.md`，覆盖 `.lsa` 与 `app.json` 字段/限制（2 GiB 总解压、256 MiB 单文件、4096 条目、64 KiB 清单、8 MiB 封面）、PaperPlane 运行时环境（`SLOT_APP_*`、`ctl.sock` JSON Lines 协议 `hello`/`grant`/`first_frame`/`exit`）、DRM/KMS dumb buffer 显示与 evdev 内置/外置手柄键码、数据目录与日志、应用内置 Web 配置页（`config_page`、`/app-ui` CSP、`LinkSlotApp.files.list/read/write/delete` SDK、任意格式配置与 TOML/二进制完整示例）、移植检查清单及常见问题排查。构建时由该 Markdown 生成独立的 Web 页面 `/app-docs`（支持 `/app-docs/guide.md` 下载 Markdown），嵌入二进制并兼容 `external-assets` 设备分支；`/apps` 顶栏和警告下方增加「应用开发文档」入口。版本号保持 `1.5.4` 不变。
- **mGBA 核心 2 倍快进卡顿修复**：真机反馈 mGBA 开 2 倍速时画面有点卡，Slot-Lite 1.9.0-R31 不明显；排查确认不是 SD 卡速度问题（快进期间 ROM 已在内存、倒带快照也全在 RAM，不读写存储卡）。根因是 `emu.rs` 快进期间仍每 2 次呈现调用一次 `core.serialize()` 并同步 `RewindThread::push`：mGBA GBA 存档状态约 405 KB，序列化耗时比模拟一帧还长，且这段耗时被算进 `post_cost`，把 `span` 推成 2（每 2 个刷新周期才呈现一次，约 30 Hz 跳帧），倒带线程忙时还会阻塞模拟线程；Slot-Lite R31 在 `Speed::Fast` 下跳过快照，因此更顺。修复：快进期间快照间隔从每 2 次呈现放宽到每 8 次呈现（正常速度仍为每 2 次，保留“快进段内也能倒带”的既有行为），使用新增的 `RewindThread::try_push` 在倒带线程忙时丢弃本次快照而不阻塞，且 `post_cost` 计算排除快照耗时；`RewindThread` 增加非阻塞推入方法，`fast_forward_records_a_coarse_rewind_history` 回归通过。版本号保持 `1.5.4` 不变。
- **网页服务按 B 退出卡顿（需要多次按 B）修复**：根因是 `linkslot-web` 守护进程的监听 socket 以阻塞 `accept()` 运行，而 `Shared::request_shutdown()` 依赖 `127.0.0.1` 回环自连来唤醒 `accept`；PaperPlaneOS 不启用 `lo`，自连失败后守护进程无法及时退出，`Supervisor::stop()` 在主线程同步等满 `STOP_GRACE`（3 秒）再强杀子进程，期间画面和输入都卡住，表现为地址弹窗按 B 没反应、要反复按多次。修复：`web::serve()` 与守护进程启动时把监听设为非阻塞并移除回环自连依赖，`accept_loop` 每 25 ms 检查停止标记，IPC 收到 `Shutdown` 后约 25 ms 正常退出；`App::stop_web` 与取消启动分支将 `WebServer::stop()` 放到 `slot-web-stop` 线程执行，先清弹窗和状态让主循环立即重绘，停止耗时超过 100 ms 时记录 `slot: web: stop finished in … ms`。新增 `serve_stops_without_a_loopback_wakeup`、daemon 1 秒内停止及 Web 地址弹窗 B 关闭回归测试；版本号保持 `1.5.4` 不变。
- **主机模式 / 应用切换时面板显示 `^[[26~` 神秘代码修复（2026-12-30 真机反馈）**：根因是内核虚拟控制台 tty1 的键盘处理器仍在接收按键并回显转义序列（`^[[26~` 即 F14），在 DRM master 交接或退出应用恢复 `KD_TEXT` 的窗口被 fbcon 重绘到 720×480 面板。`slot-gfx::kms::console_graphics(true)` 进入图形模式时新增 `KDSKBMODE=K_OFF` 关闭 VT 键盘处理，并清空 tty1 控制台缓冲后立刻切 `KD_GRAPHICS`；`sanguo`、`poketool` 退出时不再恢复 `KD_TEXT`，保持 `KD_GRAPHICS` 交给书架/监督进程接手，避免交接瞬间翻出文本控制台。版本号保持 `1.5.4` 不变。
- **应用卡带内置 Web 配置页**：`app.json` 新增可选 `config_page`（必须位于包内 `web/` 下，如 `web/config.html`；安装与扫描时校验为普通文件）。Web `/apps` 改为列表封面 + 详情弹窗：点击应用卡片或「详情」进入详情，展示封面/版本/权限/体积/数据大小，并可查看日志、卸载和加载应用配置。应用提供 `config_page` 时以 `sandbox="allow-scripts"` 无同源权限 iframe 加载 `/app-ui/<id>/...` 静态资源（16 MiB/文件、HTML 带严格 CSP）；通过 `/app-ui/sdk.js` 暴露 `LinkSlotApp.files.list/read/write/delete`，按应用隔离读写 `apps-data/<id>/` 内任意相对路径文件（支持文本与 base64 二进制、单文件默认 ≤ 16 MiB，可在 `linkSlot/Config/web.toml` 的 `app_file_max_mb` 或 Web 设置页调整为 1–256 MB、自动建父目录、原子写入、拒绝符号链接/越界路径，应用运行中拒绝写入，不开放其它 `/api/**`），配置格式由应用自行决定（JSON/TOML/INI/二进制等均可）。未提供配置页的应用在详情中显示默认提示「该应用未提供内置配置页面，使用默认设置」；版本号保持 `1.5.4` 不变。

## v1.5.3（2026-12-30 构建）
**合入 1.4.14 开机连续崩溃熔断与 gpSP VRAM 执行修复，并包含蓝牙随卡 bluetoothctl、自签 A/B 系统升级、PaperPlane-only 清理、开机 logo/日志修改及模拟器暂停停顿修复。**

- **开机连续崩溃熔断（合入 test v1.4.14）**：新增 `linkSlot/Config/boot-fail.txt` 计数。上次异常退出且开机将自动续玩时计数 +1，前 2 次仍自动 Fast-Resume；第 3 次放弃自动续玩，清空 `slot.state` 中的卡带指针并立即落盘、清除 `last-run.txt` 与计数，回到主界面货架（日志记录 `boot: auto-resume stopped after 3 consecutive crashes`）。正常开机、正常退出/关机/重启/修复都会清零计数；单卡设备同样生效，避免单个核心/存档反复崩溃导致开机无限重启。
- **gpSP 修复从 VRAM 执行代码崩溃（合入 test v1.4.14）**：合入上游 PR #289，GBA 游戏把代码写入并跳转到 VRAM（0x06xxxxxx）时由解释器执行、离开后回到 dynarec，修复此前 dynarec 返回全 1 哨兵地址导致宿主跳到 `0xffffffffffffffff` 并触发 SIGBUS（`pc`/`addr` 均为全 1）的问题。另对仍不支持的其他代码区域记录 `bad jump: unsupported pc=… region=…` 便于继续定位。
- **PaperPlane 蓝牙页显示「本机不支持蓝牙」修复（随卡携带 bluetoothctl）**：根因是 PaperPlane rootfs 只带 `bluetoothd`/`bluealsad`（`bt-libs` 明确不打包 `bluetoothctl`），而 `slot-bt.sh` 的 `probe` 首先检查 `/usr/bin/bluetoothctl`，失败即返回 `supported=no`（真机日志 `Bluetooth unsupported: 缺少 /usr/bin/bluetoothctl`）。现新增 `paperplane/bluez/` 随卡携带与 rootfs `bluez` 同版本（`5.82-1.1`）的 Debian trixie arm64 `bluetoothctl`（`NOTICE.md` + `licenses/bluez.copyright`），`build/dist.sh` 复制到 `System/linkSlot/bluez/`；`slot-bt.sh` 在 `AGS_BTCTL` 未指定且 rootfs 无 `/usr/bin/bluetoothctl` 时自动回退到 `$ROOT/System/linkSlot/bluez/bin/bluetoothctl`（其依赖的 libglib/libdbus/libreadline/libtinfo/glibc 均已在 PaperPlane rootfs 内，不改 rootfs）。`card/test-paperplane-wireless.sh` 增加随卡回退回归用例，版本号保持 `1.5.3` 不变。
- **linkSlot OS 自签 A/B 系统升级（完整自签基线 + Web 上传 + 掌机实体按键确认 OTA）**：
  - 基线与双产物：`inject-official-image.sh` 支持 `SLOT_OS_SIGN_KEY` 自签模式（`0.0.x` 走 `development` key、`>=0.1.0` 走 `release` key，角色不匹配直接报错），向 `SYSTEM-A` 写入 `/etc/linkslot-os-release` 并用我方公钥替换 `/etc/paperplane-update-keys`（不再信任 PaperPlane 官方公钥，可用 `SLOT_OS_EXTRA_TRUST_PUBKEY` 追加测试公钥），同源生成完整可刷写镜像 `linkslotOS-<机型>-<版本>.img.xz` 与升级包 `linkslotOS-<机型>-<版本>-update.zip`（L1 上游签名 `.update` + L2 `System/linkSlot/**`、`linkSlot/version.json`）。未传 `SLOT_OS_SIGN_KEY` 时 fail-closed：信任密钥列表为空、不写 `/etc/linkslot-os-release`、不产出升级 zip。打包侧 vendor 固定上游 `make_update.py` 并通过 `zstd_compat.py` ctypes 调系统 libzstd。
  - 开发自测包命名固定约定（`SLOT_OS_FILE_TAG`）：外层文件名统一为 `linkslotOS-<机型>-<目标版本>-dev-<NNN>.img.xz` 与 `...-dev-<NNN>-update.zip`（如 `1.5.2-dev-001`），与内部开发版本 `0.0.N` 1 对 1 映射（`dev-001` ↔ `0.0.1`，`NNN` 取 `001..999`），用 `development` key 签名，`BUILD_ID` 写入 `linkslot-<tag>-<commit>`；rootfs `VERSION`、`version.json` 与 zip 内 L1 保持纯数字 `X.Y.Z`（带 `-dev` 后缀的内部版本会被 `make_update`/`ppupdate`/`version_sequence` 拒绝）。`dev-001` 整刷基线后，后续 `dev-002` 等递增包直接网页上传 OTA 无需重刷；正式包不设置 `SLOT_OS_FILE_TAG`，仍用 `linkslotOS-<机型>-<版本>` 命名与 `release` key。
  - P0 安全封堵与 Web 上传/状态：`/api/system-update/check`、`download`、`install` 全部硬 409 封堵（`code=system_update_web_disabled`，绝不拉起 `ppupdate`），保留 `GET /api/system-update` 只读信息；上传上限提升至 1024 MiB 并流式落盘，按 `linkslot-os-update.json` 自动分流 `kind="os"` 与旧 `kind="app"`（L2 zip 继续兼容）；OS 包暂存前校验签名、设备/芯片、版本高于当前 OS 与外层 `min_baseline`（低于最低可升级基线直接 400 且不破坏已暂存的包），`applying`/`rebooting` 期间上传返回 409。Web「设置 → 维护 → 上传系统更新」展示 OS 类型、兼容性与 `applying` 阶段进度轮询、重启断网提示与 `done`/`rolled_back`/`failed` 结果。
  - 底层执行与断电安全（`slot-card-ops::os_upgrade` + `os_apply.sh`）：脚本先备份 `System/linkSlot` 与 `version.json` 到 `backup-os`，两段提交更新 L2（含 `/lib/ld-linux-aarch64.so.1 .../linksave version` 自检、L2 已是目标版本幂等跳过），L2 失败自动恢复原界面；随后调用真 `/usr/sbin/ppupdate install` 写入非运行系统槽（`O_DIRECT`、周期 `syncfs`、回读 sha256、写 ext4 label 后才提交 `ppbootctl trial`），流式解析 `progress` 映射到总进度 40→98，仅在退出码 0 且收到 `ready` 时写 `state=rebooting` 退出 0，**脚本自身绝不重启**。`reconcile` 按真实 rootfs `VERSION`/`SEQUENCE` 判定试启动结果：成功写 `done`（`progress=100`），回退写 `rolled_back` 并从备份恢复 L2，两者均置 `notice_pending`。
  - 掌机「安装更新」状态机扩展（掌机快捷菜单 `M → 系统 → 维护与更新 → 安装更新`，所有文案走 `device.app.upgrade.*` 中英 i18n）：无包与只读卡改为清晰说明弹窗替代一闪而过 toast；`compatible=false` 进入 `Blocked`（只显示原因，不显示开始按钮，A/B 返回）；按 A 前硬检查电源（电量 <30% 且未接充电器进 `PowerLow`，插上充电器按 A 直接重试开始）；`Confirm` 显示 `{from}`→`{to}` OS 版本；`Applying` 按 `stage_step`（`app`/`system`/`finalize`）与 `progress` 实时刷新阶段文字和百分比，按键全忽略；`Rebooting` 走既有 `self.restarting` 干净重启；`Failed` 在暂存完整可重试时显示「重试」胶囊支持按 A 免重传重试、B 返回；进入书架空闲且启动满 4 秒后一次性核对 `reconcile` 并弹「系统更新完成」或「系统已回退」通知，展示后调用 `mark_notice_shown` 清除 `notice_pending` 不重复打扰。`Cargo.toml` 版本号保持 `1.5.3` 不变。
- **应用卡带启动修复（方案 B）**：修复 PaperPlane 真机「应用」架启动 `.lsa` 秒退回书架的问题。根因是卡上 `launch.sh` 在退出码 74 分支先删除 `/run/linkslot-app.request` 再启动 `linkslot --supervise-app`，监督进程读不到请求后写出 `app_id=""` 的失败结果，前端消费后报错回架。现在 `launch.sh` 改为纯 PaperPlane 单循环且保留请求文件交给监督进程消费；`app_supervisor` 新增 `run_in`，对缺失或损坏的请求只清理现场并返回非零退出码（不写结果文件），避免向书架投递无 `app_id` 的结果，并补充对应单测。
- **PaperPlane-only 清理（移除不再使用的 BaseOS 代码）**：
  - 移除 `slot-device` 的 `baseos_version`（`/etc/baseos-release`、`/run/baseos.conf` 解析）与 BaseOS 启动失败分支，`paperplane_build` 作为系统构建信息接入 Web 关于页；Web 资源与 i18n key 同步改为 `aboutPaperPlane` / `web.about.paperplaneUnknown`。
  - LED 只走 sysfs（`led_available()` 改由 `sysfs_leds_available()` 判定），删除 `baseos-led` 调用与 `/dev/mem` GPIO PWM 引擎；修复此前因以 `baseos-led` 为门控导致 PaperPlane 上 Web 指示灯接口返回 409 的问题。
  - 显示只保留 DRM/KMS（移除 `slot-gfx` fbdev 与 `slot-host` `hw/` 下 fbdev/disp 探测模块），TV 主机模式统一集成在 `linkslot --host`，清理独立 `linkdock` 相关残留。
  - 输入只保留 `PadMap::PaperPlane`（内置）与 `PadMap::Standard`（外置），删除 BaseOS `Vendor` 按键表；电源休眠钩子固定执行 `ppwifi`/`ppbt` suspend/resume 序列；移除 BaseOS 开机 Logo/证据与存储卡修复 UI/脚本路径。
  - 卡根默认路径统一为 PaperPlane GAMES 挂载点 `/mnt/games`；构建与升级校验 glibc 上限更新为 2.41（PaperPlane Debian 13），升级必需文件改为 `System/linkSlot/shell/launch.sh`。
  - 精简卡上 shell：`launch.sh`、`linkslot.sh`、`linkslot-net.sh`、`slot-wifi.sh`、`slot-bt.sh`、`linkslot-link.sh` 只保留 `ppwifi`/`ppbt` 路径并删除死函数与不再使用的辅助脚本（`led.sh`/`lid.sh`/`coresave.sh`/`repair.sh`、`System/launch_frontend.sh`、`bin/fsck.exfat`、旧 `build/aarch64-linux.sh/.ps1` 及对应 BaseOS 专属测试）；同步更新 CI、`taskfile.yml`、Go 卡升级工具、PaperPlane 文档与脚本默认值。
- **真机日志排查修复（2026-12-29 日志包）**：
  - LinkSave 日志报错与并发写撕裂：未配置存储 `webdav.url` 时同步页 `read_caches` 直接读本地缓存文件视图，不再拉起必报「`webdav.url` 不能为空」的 `linksave cache query`；`engine_caches` 增加 single-flight 互斥（查缓存与跑子进程全程互斥）与失败结果缓存（TTL 内不重复拉起子进程），消除并发 HTTP 请求同时启动多个 `linksave` 子进程并发写坏 `linksave.log` 日志行的问题。
  - 主机模式外接电源误判：`external_power_in` 跳过 `type=Battery` 的电池电源节点，不再把纯电池供电时电池自身的 `online=1`（或满电 `status=Full`）误判为已连接外接电源。
  - 主机模式进入 HDMI 瞬态误判：新增 `hdmi_connected_entry` 进入去抖（100 ms 间隔、最多 8 次重试，测到即提前返回，保留 `disconnected` 与 `unknown` 区分），`linkdock::probe` 与 `session::begin_host_drm` 统一使用，避免交接瞬间 `status` 单点采样瞬态翻转导致 `enter failed with code 2` 并中断正在玩的游戏退回书架；失败日志附带最终状态详情。
  - `menu-diag` 菜单调试日志默认关闭：新增 `SLOT_MENU_DIAG` 环境变量开关（`1`/`true`/`yes` 开启，默认关闭）；关闭时所有 `menu_diag::log` 调用点的字符串格式化、`menu_diag_state` 快照与菜单画面 RGBA FNV-1a64 像素哈希均短路跳过。
- **开机亮红灯回归修复（本地注入未打绿灯 U-Boot）**：
  - 根因：此前开机绿灯修复（`c0c291c`）把 U-Boot 绿灯补丁（`build-green-uboot.sh`，`CONFIG_LED_STATUS_BIT` 从 267/PI11 红灯改为 268/PI12 绿灯）只接到了 CI `release.yml` 的 `green_power_led` 分支；`inject-official-image.sh` 只有显式传入 `SLOT_UBOOT_BIN` 才替换 loader，本地出包未传该变量，镜像里的 U-Boot 仍是官方原版（与原版逐字节一致、真机 `record.txt` 中 `loader` 哈希与原版 `16+1090` 扇区哈希一致），导致上电后到 `start.sh` 把 `green:status` 写 0、`green:power` 写满之前的阶段红灯亮起。
  - 预置并默认注入绿灯 U-Boot：新增 `paperplane/prebuilt/uboot-green/u-boot-sunxi-with-spl.bin`（按 PaperPlane `v0.1.0` 锁死 sha256 的源码用 `build-green-uboot.sh` 构建，通过官方 `build_loader_h700.sh check`，附 `.sha256` 旁车与 README）。`inject-official-image.sh` 在未设 `SLOT_UBOOT_BIN` 时默认注入该绿灯 U-Boot（不再静默退回原版），并在改动分区前提前校验体积、`eGON.BT0` 魔数、512 字节对齐长度、校验和及 `.sha256`。
  - 同步 `/etc/paperplane-loader`：注入 U-Boot 时按 PaperPlane 官方 `loader_conf` 规则重写 `SYSTEM-A` 的 `/etc/paperplane-loader`（`LOADER_FIRST_SECTOR=16` / `LOADER_SECTORS` / 512B 补齐后 `LOADER_SHA256`），保证 `logger.sh` 的 loader 自检为 `match=yes`；显式传 `SLOT_UBOOT_BIN=""` 或 `SLOT_KEEP_STOCK_UBOOT=1` 才保留底包原版（带 WARNING）。`build-green-uboot.sh` 增加 `SLOT_UBOOT_DL_CACHE` 离线源码 tar 包缓存复用。
  - `slot-power` Mono 指示灯加固：`DevicePlatform` 选单颗电源灯时排除 `status`/`lowpwr`/`red` 名称（兼容 RG34XX 主线 DTB 把红灯 PI11 错标为 `green:status` 的情况），并支持 `power` 名称匹配；新增双节点（`green:power` + `green:status`）与纯 `status` 节点不选红灯的单测。
- **PaperPlane 开机未全程显示 linkSlot OS 开机图修复**：
  - 根因一（PaperPlane 纸飞机 logo 抢屏）：PaperPlane 官方底包内核内置了 171×153 的像素纸飞机 logo（由 `fbcon` 在约 0.49s 画到 fb0，`boot.sh` 首次启动前端时特意保留不清屏），CI 默认 `disable_bootlogo: true` 会加 `logo.nologo` 关掉它，但本地 `inject-official-image.sh` 的 `SLOT_DISABLE_BOOTLOGO` 默认是 `0`（不追加 `logo.nologo`），导致开机从约 0.49s 先显示 PaperPlane 纸飞机 logo，直到 quickboot 覆盖（首启解包时更久）。
  - 根因二（quickboot 画质与左右黑边、启动偏晚）：`slot-quickboot` 把 640×480 `bootlogo.bmp` 先降采样到 320×240 再整数倍最近邻放大，且按 `aspect-fit` 放在 640×480 居中框内（720×480 面板左右各留 40px 黑边/缝隙）；同时 `start.sh` 把 quickboot 启动放在首启 `linkslot.tar` 解压之后，首启时屏幕会先亮内核 logo 且向 `/dev/tty0` 打印 `Installing linkSlot...` 文字（fbcon 叠字）。
  - 修复：本地注入 `SLOT_DISABLE_BOOTLOGO` 默认改为 `1`（与 CI 一致加 `logo.nologo`，显式传 `0/false/no/off` 可保留 PaperPlane 内核 logo）；`slot-quickboot` 改为内嵌原生 640×480 RGB565 RLE（约 40KB），渲染改为 `cover` 等比源裁切 + 双线性插值全屏铺满（720×480 左右 0 黑边、上下各只裁 27px 纯背景边距，`OS` 徽章与 `PLEASE WAIT` 完整保留）；`start.sh` 把 GBA BIOS 判断与 `slot-quickboot` 启动前移到 `mount_games` 后、首启 `linkslot.tar` 解压之前，删除往 TTY 打印 `Installing linkSlot...` 的语句，并在解包后补检 GBA BIOS 配置（若刚解出的配置启用 GBA 开机动画，立即写 `committed` 让 quickboot 退出以免遮挡）；补充 `test-paperplane-launch.sh` 顺序/默认值回归断言。
- 版本号保持 `1.5.3` 不变。

## v1.5.1（2026-12-28 构建）
**新增应用卡带（第三方应用 `.lsa`）与 Web 应用管理，合入 1.4.11/1.4.12 修复及 PaperPlane 续航、背光、GPU 切频优化。**

- **应用卡带（新增）**：
  - 掌机书架新增「应用」架：仅当卡内装有兼容应用时出现，固定在 NeoGeo 之后；方向键左右循环选应用，A/Insert 启动，L1/R1 换架，QuickMenu 打开快捷菜单；展示应用封面（或首字占位）、名称、版本、作者、简介与已存数据标记；卡片视图由 `slot-ui::app_cart::shelf_face` 整屏绘制并缓存贴图。
  - `.lsa` 应用包：`app.json`（schema 1，必填 `id`/`name`/`version`/`entry.program`，可选 `author`/`description`/`permissions`/`cover`/`min_app_version`/`launch_budget_ms`）；校验 `id` 为 `[a-z0-9][a-z0-9-]{0,31}` 且与目录名一致、包内禁止 `saves/`/`logs/`/`home/`、单文件 ≤256 MiB、总解压 ≤512 MiB、条目 ≤4096、入口为 aarch64 ELF。应用装在 `linkSlot/apps/<id>`，用户数据独立在 `linkSlot/apps-data/<id>/`（`saves/`、`logs/`、`home/`）。
  - 启动交接链路：应用架按 A 写 `/run/linkslot-app.request` 并以退出码 74 退出 → `launch.sh`（导出 `SLOT_APP_HANDOFF=1`）拉起 `linkslot --supervise-app --root <卡根>` → 监督进程复核清单与入口、绑定 `/run/linkslot-app/ctl.sock`、以 `setsid` 启动应用并注入 `SLOT_APP_*` 环境变量 → JSON Lines 控制协议 v1（`hello`/`grant`/`progress`/`ready`/`first_frame`），启动预算默认 10 s（可配 2–30 s）超时回收、协议版本不符拒绝、运行期等待应用退出或 `SIGUSR1` 强弹（下发 `exit` 后宽限 2 s，再 `SIGTERM`→`SIGKILL` 回收整个进程组）→ 写 `/run/linkslot-app.result.json` 并清理会话状态。`slot` 重启后消费结果文件，自动落回「应用」架并显示回架提示（正常退出/强弹/崩溃/启动超时/启动失败）。
  - Web 端新增独立「应用」页（`/apps`）：拖拽或选择上传 `.lsa` 安装（带进度，运行中拒绝并返回 409）、应用列表（封面、版本、作者、数据占用、兼容性、损坏条目）、卸载（默认保留用户数据，可勾选同时删除数据）、日志查看（尾部最多 64 KiB）。新增 API：`GET /api/apps`、`POST /api/apps/install`、`POST /api/apps/uninstall`、`GET /api/apps/log`、`GET /api/apps/cover`。
  - 卡目录骨架新增 `linkSlot/apps`、`linkSlot/apps/.incoming`、`linkSlot/apps-data`；`.lsa` 不进 `.lsp` 扩展包白名单，应用不进 `Platform`/`MACHINES`，主机模式 v1 不显示应用页签。
  - 已知边界：应用运行期间 Web 服务离线；应用必须按协议接入 `ctl.sock` 才能正常拿到 `grant`；应用内短按 M 菜单尚未接入，强弹目前由监督进程 `SIGUSR1` / `SIGTERM` 入口触发。
- **快捷键与按键映射修复（1.4.11）**：改绑或关闭快捷键后旧出厂绑定不再生效（覆盖全部 14 个快捷键）；自定义 SELECT 组合不再漏出多余 SELECT 点按；MD/SFC 显式绑定的自定义快捷键优先于默认画面切换；主界面按键与普通游戏按键改绑/设为「无」后旧物理键不再兜底或透传。
- **遮罩自定义画面窗口（1.4.11）**：Web 遮罩编辑器新增「调整遮罩 / 调整画面」切换，可拖动、四角等比缩放、方向键 1 px（Shift 10 px）微调与自动居中/恢复默认；画面窗口以同名 JSON sidecar 保存并与实机渲染共用（FC/GB/GBC/SFC/GBA/MD 六机，街机/NeoGeo 不支持，缺失或非法回退自动居中）。
- **libretro `GET_GAME_INFO_EXT`（1.4.11）**：环境回调 66 返回有界的 `GameInfoExt` 视图（完整路径、归档内条目名、元数据与 ROM 字节），在 `retro_load_game()` 前发布、返回后清除。
- **即时存档时间戳不再被未来档压住（1.4.12）**：掌机新存即时存档与 Web「上传存档」统一用卡内时区墙钟并取 `max(当前时间, 已有最大时间戳 + 1 秒)`；云同步回来、时间戳靠前的即时存档不再长期占据第 1 位，Web 上传不再用 UTC。
- **云同步拉取不丢本地新档（1.4.12）**：LinkSave 引擎下载覆盖本地（含选「云端覆盖本地」）时把本机新存、云端与缓存都不认识的即时存档并入相册（合计最多 10 个），而非只留在冲突备份。
- **PaperPlane 续航、背光与 GPU 切频优化**：货架稳态 `720 MHz`、非线性 `pwm-backlight` 消除双重伽马、CPU-only boost 锁定 GPU `420 MHz`、`set_gpu()` 写序修复消除 Panfrost 首次初始化 `696→420 MHz` 尖峰切频，以及 `linkSlot OS` 开机 Logo（详见下方未发布条目与真机验收记录）。

## v1.4.13（2026-12-28 构建）
- **修复快捷键映射无法捕获 L2/R2 与 SELECT 组合**：进入「快捷键映射」的按键捕获弹窗后，会话把 14 个可映射物理按键（含 L2/R2/Select）原样交给捕获界面，不再先被自定义快捷键或手势层处理：纯 L2/R2 不再被转成倒带/快进，可直接录制；按住 SELECT 再按 L2/R2 或其他键立即组成 SELECT 组合（无需等待 600 ms）；捕获期间已生效的自定义快捷键不会误触发。MENU 结束捕获以及音量、电源、合盖键保持原行为。
- 映射确认仍保留既有按键重复保护：默认纯 L2/R2 分别被倒带/快进占用，SELECT+L2/R2 被调色板上/下一个占用；把这些键改给其他功能前需先将原占用快捷键设为「无」或改到其他键。

## 未发布（PaperPlane_dev 续航、背光与 GPU 切频优化：2026-12-27）

- **PaperPlaneOS 货架稳态 CPU 降频至 `720 MHz`**（Release #125，`05e32398`）：
  - 在 `crates/slot-power/src/cpufreq.rs` 新增独立的书架稳态档位 `set_shelf()`（`480–720 MHz ondemand`，对齐 BaseOS 货架功耗），同时完整保留 `Eco`（`480–1008 MHz`）给 `GB/GBC` 与 `GBA (gpsp/arqgba)` 游戏核心；RG34XX 实机验收通过（货架 `720 MHz`、进 `arqgba` 自动回升 `1008 MHz`、进 `mgba` 切至 `1008–1104 MHz`、退回货架回落 `720 MHz`，全程 `0 samples dropped`，冷启 `uptime 1.77 s` 零回归）。
- **PaperPlaneOS 非线性 `pwm-backlight` 消除双重伽马**（Release #125，`05e32398`）：
  - `crates/slot-power/src/device.rs`（覆盖运行时 `set_backlight` 与开机早期 `apply_backlight_step`）检测到 PaperPlane 或内核 `scale == non-linear` 时取消用户态 `t^1.75` 重复加权，改为线性步进并保留 `15%` 夜间低亮下限（`max_brightness=2499` 下 `1 档 = 375 / 1.90% PWM`，`11 档 = 1555 / 30.65% PWM`，`19 档 = 2499 / 100% PWM`），BaseOS 线性 `dispdbg` 曲线保持不变。
- **开机 / 软渲染 / 插卡动画纯 CPU 加速，消除运行期 GPU 切频告警**（Release #126，`ee823c4f` / `785afea9`）：
  - 新增 `CpuFreq::set_boost()` / `Platform::set_cpu_boost()`：在开机加速、软渲染与插卡动画期间仅将 CPU 拉满至 `1512 MHz performance`，GPU 保持 `420 MHz performance` 不切频；快进（`now_ff`）与用户手动 `Max` 仍保留 GPU `696 MHz`。
  - RG34XX 实机验收通过：两次插卡动画 GPU 全程锁定 `420 MHz`，进退 `arqgba` 与 `mgba` 游戏期间 `dmesg` `ccu_helper_wait_for_lock` 新增次数归 `0`，快进正常升 `696 MHz` 并回落 `420 MHz`，全程 `0 samples dropped`，冷启 `first ui frame 646.2 ms` / `uptime 1.75 s`。
- **修复 Panfrost 首次初始化 `696→420 MHz` 尖峰切频**（Release #127，`22a4bc22`）：
  - 调整 `crates/slot-power/src/cpufreq.rs` 中 `set_gpu()` 写入顺序，先写 `min_freq` / `max_freq`（封顶 `420 MHz`）再切 `governor=performance`，消除 Panfrost 初始 `max_freq=0` 时先飙升至 `696 MHz` 再被拉回的多余切频。
  - RG34XX 实机验收通过：开机 `dmesg` 中的 `governor_store` 与 `max_freq_store` 告警完全消失，仅剩 Panfrost 初始 `432 MHz` 对齐最低 OPP `420 MHz` 所需的唯一一次物理切换（冷启 `first ui frame 664.6 ms` / `uptime 1.77 s`）。
- **开机 Logo 更新为 `linkSlot OS`**：保留原图形与 `linkSlot` 字标不变，在下方空白区居中放置红胶囊波浪液面徽章（上半深底、下半红色波浪液面，白色 `OS` 压印，两侧渐隐红线圆点；原图像素零改动），仍为 640×480 24 位 BMP（`card/System/linkSlot/assets/bootlogo.bmp`），同步用于 PaperPlane `slot-quickboot` 首屏烘焙、BaseOS `boot-resource` 固件 logo 与应用内启动图。

## PaperPlane_dev 阶段汇总（2026-12-27，合入提交 `c0c291c1` / PR #5）

> 覆盖自 `cbd11b19` 以来至 PR #5（Release #124，`c1d9447a`）合入 `PaperPlane_dev` 的全部改动（共 53 个文件），已在 **RG34XX（PaperPlaneOS `build pp-8e969a38`）** 完成真机验证，全程保持 BaseOS 零回归与 `0 samples dropped` 音频底线。

### 1. 启动速度优化（冷启动进货架 & Fast-Resume）
- **早期软件合成器与 DRM Dumb-Buffer 无缝交接（`early_dumb` + `SoftCompositor`）**：
  - 新增纯 CPU 软件合成后端 `crates/slot-gfx/src/soft.rs`（不透明 memcpy、跳清屏、定点缩放、4 核并行 1:1 alpha 混合与双线性缩放）以及 `KmsDumbDisplay` 零 Mesa 首帧直出，在 Mesa/EGL 初始化完成前即可渲染并交互货架 UI。
  - 后台线程异步完成 KMS/Panfrost/EGL 初始化后，通过 `Compositor::promote_to_gl` 与 `NativeSurface::claim_master` 无闪烁无缝移交至完整 OpenGL 渲染。
  - `GlBackend` 对 sprite / bezel / glow shader 改为首次绘制懒编译；`kms.rs` 实现 `drmModePageFlip` 1 帧流水线以重叠 CPU 与 Panfrost GPU 工作。
- **动态启动字体子集与贴图预烘焙**：
  - 引入纯 Rust `allsorts 0.17` 实现 Strategy A 动态启动字体子集缓存（`font_load.rs` + `slot-ui` `BOOT_FONT` 槽，优先级 `FULL > PACK > BOOT`），并行解析符号/标签字体，并将 Rust 内置 UI 字面量纳入子集（`SIG_VERSION v2`）。
  - `prebake_boot_faces` 4 核并行化并引入 LZ4 磁盘缓存；`CartFaces::prefetch` 提前与启动预烘焙重叠；非首帧元素（`ui_faces`、非在卡平台阴影、快捷菜单数值贴图、同步贴图）推迟到首帧后异步构建。
- **冷启动 I/O 裁剪与按需哈希**：
  - `cart_meta::ensure_all` 增加只读 SQLite 快速路径并在热卡上推迟到首帧后；`root::warm`、`purge_legacy_carts`、`iw phy`、`slot-engine-probe` 与标签缓存校验均移至首帧后后台执行；复用已加载的 `ControllerRegistry`。
  - 移除开机全卡 ROM 后台 SHA-256 扫描，拆出 `app::rom_hash` 改为按需计算并按 `(size, mtime)` 持久化缓存。
  - `launch.sh` 去掉阻塞式 5 MB `dd` 预读、精简 fork、关闭 Mesa FAT32 shader 缓存；`profile.device` 剥离调试符号减小二进制体积；移除启动期冗余的早期 `CpuFreq::probe`（节省约 78 ms）。
- **Fast-Resume 软件直出与路径加速**：
  - `SoftCompositor` 扩展支持 `Draw::Game`（含 GBA 240×160 → 720×480 3× 整数行拷贝快路径与通用近邻缩放）与 `Draw::Shot`，并在 `promote_to_gl` 时完整回放 `SoftGameState` 与最新帧，使 Fast-Resume 同样先以 `early_dumb` 出画面再无跳变切入 GL。
  - `on_core_ready` 在 `resumed=true` 时立刻切入 `Phase::Playing`（消除首帧空转）；启动期先于 `DeviceInput::open` 启动核心、跳过无遮挡游玩时的货架贴图与对时；对 `.zip` 主机 ROM 自动检测 `retro_get_system_info` 的 `need_fullpath` 并解压到 `/tmp`（避免重复读 SD 卡并修正扩展名）；加入崩溃循环保护（`crash-loop guard`）。
  - 已通过实测证伪并回退的两项实验：`start.sh`/`launch.sh` 后台 `libgallium` readahead（32 MiB ROM 慢约 370 ms）与未压缩 ROM 只读 `mmap`（增加缺页开销，mgba/arqgba 慢约 100 ms）。
- **RG34XX 真机最佳实测成绩（全链路 `0 samples dropped`）**：
  - 冷启动进货架：`first ui frame` **640.5 ms**（整机内核 `uptime` **1.75 s**，`first_present` **0.83 s**）
  - Fast-Resume（`.zip` 16 MiB 绿宝石 + `gpsp`）：`emu: ready` **1051.1 ms**，`first game frame` **1067.9 ms**（`uptime` **2.18 s**）
  - Fast-Resume（32 MiB `.gba` 水银）：`gpsp` **2028.2 ms**（`uptime` **3.16 s**）/ `mgba` **2452.0 ms**（`uptime` **3.59 s**）/ `arqgba` **2914.7 ms**（`uptime` **4.06 s**）

### 2. GBA BIOS 开机动画与音频链路修复
- **前端接管 GBA BIOS 开机动画**：在 `boot_intro.rs` 与 `device_app.rs` 实现基于 `KmsDumbDisplay` 的前端 GBA BIOS 播放器，支持保持宽高比背景填充、真 LCD3x 渲染、mGBA Auto 色彩校正（`SBAN_FLAG_COLOR_BAKED`）、启动前提前应用已保存背光亮度、与主程序启动并行播放并安全移交 GL；`slot-bootanim` 在 PaperPlane 下将 BIOS 播放交由前端接管。
- **音频稳定性与零爆音 / 零丢样**：
  - 新增 `AudioGate` 与 `deferred_opened_sink_preopen`：货架冷启动对 ALSA 设门控，Fast-Resume 在 Mesa `dlopen` 前预开 ALSA PCM，消除锁竞争与首帧音频欠载。
  - 修复 HDMI 声卡占 card 0 导致无声的问题（优先非 HDMI 声卡并自动轮换停滞 PCM），补全 PaperPlane H700 ALSA mixer 初始化与重试退避上限。
  - 关闭 ALSA PCM 前先静音 `Speaker Switch`，消除退出与关机时的扬声器爆音。

### 3. H700 性能调频、GPU 调度与核心适配
- 校准 PaperPlane H700 四档 `CpuPerformanceMode`（Eco / Balanced / Performance / Max），货架与轻负载游戏将 Eco 底线抬升至 Balanced 保证 60 Hz 流畅动画；关闭 KMS/Panfrost 下的迟到 `Pacer` 睡眠，消除 60 Hz 掉帧。
- Panfrost `1800000.gpu` devfreq 支持按档位调节，并在游戏内锁定稳定频率；对 `mgba` 等重负载核心强制执行核心内置性能底线。
- `arqGBA` 检测到 `gba_bios.bin` 时自动传递 Nintendo BIOS 与跳过开场动画选项；修复非街机平台 `arcade::launch_plan` 误传 `system_dir` 的问题。

### 4. PaperPlaneOS 官方镜像构建、硬件电源与工具链
- **GitHub Actions 官方镜像自动构建（`.github/workflows/release.yml`）**：支持基于官方 PaperPlaneOS release 自动注入构建可刷写 `.img.xz` 镜像，支持 `SLOT_DISABLE_BOOTLOGO=1`（`logo.nologo` 关闭内核企鹅图标）、`BOOT:/linkslot.tar` 流式解包加速首启及构建期随机化 MBR 签名。
- **开机绿灯 U-Boot（`paperplane/scripts/build-green-uboot.sh`）**：自动编译并注入支持 PI12（`CONFIG_LED_STATUS_BIT=268`）开机即亮绿灯的 H700 U-Boot。
- **AXP717/AXP2202 128 ms 短按开机**：从 BaseOS v1.7.2 移植 `crates/slot-power/src/axp.rs`，在 PaperPlane 首帧后与关机前写入 128 ms 短按开机寄存器配置。
- **Windows 读卡助手（`paperplane/scripts/Open-GAMES.bat`）**：注入 `BOOT` 分区，支持新卡一键创建/格式化 8 GB–2 TB FAT32 `GAMES` 分区并自动解包 `linkslot.tar`（保持镜像内 `p1=0x0b` 以兼容首启 `ppgrow` 校验）。
- **日志与运行时上报**：`launch.sh` 保留 5 份轮转日志（`slot.log` + `.1..4`）；`slot-device` 上报 `menu_first_draw` uptime 至 PaperPlane 运行时目录。

### 5. 网络服务器自启开关（Auto-Start Web Server）
- 快捷菜单 `网络` 页、`启动网络服务器` 下方新增持久化开关 **`网络服务器自启`**（英文 **`Auto-Start Web Server`**），持久化至 `config.toml` 的 `[wifi] auto_web_on_wifi`（默认 `false`）。
- Wi-Fi 连接成功后后台异步静默启动 `WebServer`（已有 IP 时直接复用 `WebServer::start_with_ip`），不阻塞冷启动与 Fast-Resume；Wi-Fi 断开或关闭开关后立即停止监听；手动点击 `启动网络服务器` 时若已在后台运行则直接弹出当前 URL 提示框，不重复绑端口；Web 停止改为非阻塞轮询监听。
- 新增 `WebServer::recently_active()` 请求活跃追踪：后台自启无访问超过 120 s 时不阻断 Wi-Fi 空闲自动关射频，超过 30 s 时不误触发 LED `web_active` 规则；RG34XX 实测无访问空闲时 **VmRSS 0 增长、CPU 0 增长**。

### 6. PaperPlaneOS 双色 LED 控制修复（RG34XX 真机通过）
- **sysfs 节点发现与 RG34XX 精准映射**（`crates/slot/src/led.rs`、`crates/slot-power/src/device.rs`）：过滤 `mmc / kbd / rfkill / phy / wlan / bt` 等非指示灯节点（如 `rtw88-mmc2:0001:1`），准确映射 `green:power` → 绿灯（`work`）、`green:status` → 红灯（`lowpwr`），同时兼容 `amber / yellow` 充电灯与单灯 `status` 设备（RG34XX 充电橙灯由 AXP717 硬件直驱，无独立 sysfs 节点）。
- **100 Hz 软件 PWM 调光**：针对主线 `leds-gpio` `max_brightness = 1` 的二值开关特性，为 sysfs 路径实现基于缓存 fd 的 100 Hz（10 ms 帧）gamma 曲线软件 PWM，使绿/红灯的 `breathe` 呼吸灯与 `BGM 律动`（`green` / `red` / `alternate`）均呈现平滑明暗渐变；原 `/dev/mem` `BgmPwmEngine` 仅在 BaseOS 下启用，常亮/空闲时工作线程阻塞于 `rx.recv()`（空闲 CPU 0%，律动时仅约 1.7%–2.3% 单核）。
- **内核 `trigger` 保存/恢复与零干扰保护**：接管前读取并保存原 `[active]` trigger，预览结束、关闭总开关及关机退出（`WorkerMsg::RestoreAuto` 同步等待）均完整恢复原 trigger；新增 `ever_controlled` 标记，LED 控制未启用时零写入；修复 `Power::set_led` 与 `LedController` 冲突。

## 未发布（RG34XX v1.5.0 第五次构建：2026-12-24 11:19，恢复25b运行时对照版 `c348831`）
- **范围**：按用户要求构建 `c348831`，版本仍1.5.0；运行时/ccaf相关测试与最后的v1.4.6 `25b11e0`精确一致。恢复空库打开SQLite的旧行为、旧Web退出逻辑，不带Mesa实验、KMS新打点、FastResume新逻辑或ccaf新日志；这是定位黑屏的受控旧运行时对照，**不是已验证修复或性能优化版**。
- **arm64重编译**：`rust:1.96-bullseye --platform linux/arm64`，`SLOT_GIT_HASH=c348831 DIRTY=0 BUILD_DATE=2026-12-24`，release 11m25s成功，仅既有`host_dock.rs` unused assignment warning。`linkslot` **45,847,160 B** SHA-256 `08710b56e307f4a9a586ee01ecfa69feafa657efeab2d757004c7b1f1364112b`；容器实际`--init-root`输出`slot: version: linkslot 1.5.0 (c348831)`；二进制确认不含 `kms: modules`、`kms: gbm surface`、`fast-resume prestart requested`、`fast-resume hold startup frame`、`slot: web: started url=`、`slot: web: stop finished in`。`slot-bootanim`541,360B SHA`1fb120cde847397f06b49a8b4c86c59ff4bf9aed22453bba5114bd57f33b99ae`、`slot-quickboot`336,480B SHA`43f07e739fd709b87f1dbe967e19f7d277d85e1c14d500b67630d00c6e1c19c8`；三产物已复制payload。
- **新交付镜像**：`artifacts/paperplane-linkslot-rg34xx-1.5.0.img.xz`，**217,263,216 B**，mtime2026-12-24 11:19:57；SHA-256 `639f6fed86473a15d34c40530b582affa760ddb4b1af030acd0cb0723a477dfc`；`.sha256`同目录相对路径。此前四个黑屏镜像均留在隔离目录，不得使用。
- **严格离线验证**：inject自动清单`version=1.5.0 commit=c348831 build=2026-12-24 files=95 quickboot=True`；`sha256sum -c`/`xz -t` OK、822,083,584B、`extlinux=frontend=linkslot pp_screen=720x480`。rootfs start.sh恢复首版0755/**7,593B** SHA`f314e29ffd0f12dd5f83e48b6ba08d268429613913db83d4d1d9358a1811b600`与git首版一致；rootfs quickboot同产物。BOOT linkslot SHA`08710b56…112b`、bootanim/quickboot/launch一致，提取后断言六个新增标记均不存在，输出`ROLLBACK_BASELINE_NO_EXPERIMENT_MARKERS_OK`、`MANIFEST_V150_OK`、`VERIFY_RG34XX_OK`且无stderr。host workspace check、`slot-store --test cart_meta`9 passed、sh语法与`paperplane-launch: all passed`通过。
- **边界**：仅编译/注入/离线严格验证，**未真机刷写**。不能保证恢复显示；若旧运行时对照仍黑屏，应停止继续构建linkSlot运行时变体，转而对最后保留的M1之前/更早镜像做受控硬件显示对照并查M1显示交接或硬件状态。性能回到旧基线，空库预计重新承担约1.3s等待（若显示正常）。

## 未发布（黑屏排查重新基线：完整回滚版仍黑屏；恢复到最后使用的 v1.4.6 `25b11e0` 运行时代码）
- **第四次真机仍失败**：`日志 (2).zip` SHA `07f7fdb832818f08386f861378cd0bab5064e574157b770eb2265ca568056913`，实际运行 `linkslot1.5.0(2939036)`。`slot.log`/`.1`均五个glcache全部hit；首UI进程内3421.4/3440.0ms、uptime4.70/4.72s；`frontend exits rc=0`分别在uptime15.85、5.21、5.20s，FAT干净，无panic/OOM/GPU fault。视频 `d3165d63…93af.mp4` SHA `edc23be24a8c9d77b712f1afb0c377301b026757bd1021cbb718cf3611fa1a73`，5.499s/165帧/30fps/1280x720，拍到品牌快启显示到片尾附近，用户反馈交接后黑屏。两次短启动在首UI后仅约0.5秒即退出，首次约12秒也反馈无可操作界面；现有两份保留日志只到deferred faces，不能判断后台是否尚在准备，也无法从视频直接量化黑帧持续时长。
- **前次交付判断错误**：`9cdd70d`并不是已确认可用的显示基线；它与后续真正唯一可对照的较早运行时是最后使用过的v1.4.6 `25b11e0`（旧真机日志确曾完成到ui faces/font switched）。`git diff 25b11e0..2939036`的运行时业务差异只剩`ccaf03a`：空库`cart_meta::ensure_all(&[])`直接`Ok(0)`跳过原约1.3s的vfat SQLite打开，以及Web弹窗退出异步化/日志。ccaf以后所有Mesa/KMS/FastResume实验现均已撤回；仍黑屏说明必须检查ccaf或更早的M1显示交接，而不是继续实验。
- **当前回退**：把 `crates/slot-store/src/cart_meta.rs`、`crates/slot-store/tests/cart_meta.rs`、`crates/slot/src/app.rs`、`crates/slot/src/web/api.rs`、`crates/slot/src/web/tests.rs`、`crates/slot/tests/quick_menu.rs` 恢复为 `25b11e0` 内容，`git diff 25b11e0 --`以上文件为空。这样恢复空库SQLite等待、原Web行为和ccaf前全部代码；Cargo版本仍1.5.0，文件清单只有更老运行时。此回退是审慎控制变量，**尚不能声称修复得到真机证实，也不能断言1.3s等待与黑屏存在因果**。若此旧运行时仍黑，下一轮应停止只刷linkSlot镜像，检查M1交接/显示同步或使用最后保留的v1.4.6之前镜像做受控硬件对照。
- **验证与产物**：host `cargo check --workspace --all-targets`通过；按25b恢复后的 `slot-store --test cart_meta` 9 passed（ccaf新增的空库不打开DB断言随实验一并撤回）。第四个黑屏产物2939036 SHA`0f5b5bbe…a79b`已移到忽略隔离目录`target/pp-image-out/rg34xx-v150-BAD-2939036.img.xz`，当前`artifacts/`无v1.5.0交付镜像。未重新构建、未真机验证、未推送。

## 未发布（RG34XX v1.5.0 第四次构建：2026-12-24 10:36，仅包含完整运行时回滚 `2939036`）
- **范围**：按用户要求只构建完整回滚版，版本仍1.5.0。`crates/slot-gfx/src/kms.rs`、`crates/slot/src/device_app.rs`、`paperplane/frontend/overlay/frontend/linkslot/start.sh` 与首个v1.5.0 `9cdd70d` 的源码逐字一致；不含Mesa禁用/注释/unset实验、KMS新增打点或Fast-Resume新保持逻辑。无新开机优化、无新下载/安装/货架行为改动；这是恢复可见基线的一版，不保证黑屏根因已经在硬件上被证实，必须真机确认。
- **arm64 重编译**：`rust:1.96-bullseye --platform linux/arm64`，`SLOT_GIT_HASH=2939036 DIRTY=0 BUILD_DATE=2026-12-24`；仅既有 `host_dock.rs` unused assignment warning。`linkslot` **45,860,496 B** SHA-256 `b47b00f2b522751b7dacad879fc3ba333fd9a667d5cd248d47dfd1d8527dcb21`；容器实际 `--init-root` 输出 `slot: version: linkslot 1.5.0 (2939036)`；二进制确认不含 `kms: modules`、`kms: gbm surface`、`kms: egl initialize call`、`fast-resume prestart requested`、`fast-resume hold startup frame`。`slot-bootanim`541,360B SHA `1fb120cde847397f06b49a8b4c86c59ff4bf9aed22453bba5114bd57f33b99ae`、`slot-quickboot`336,480B SHA `43f07e739fd709b87f1dbe967e19f7d277d85e1c14d500b67630d00c6e1c19c8`同此前构建；三产物复制到payload。
- **新交付镜像**：`artifacts/paperplane-linkslot-rg34xx-1.5.0.img.xz`，**217,263,568 B**，mtime 2026-12-24 10:36:43；SHA-256 `0f5b5bbea9320b5b6caaf3fc12363f13f80ff2d7104793faaaa99548293ae79b`；`.sha256`相对路径。旧黑屏产物 `05d31e18…a4c0`（db68519）、`b386dc4b…713b`（1fca9b9）均不得使用，已隔离在 `target/pp-image-out/rg34xx-v150-BAD-*.img.xz`；首个曾用于测试的9cdd备份仍在忽略目录。
- **严格验证**：inject自动清单 `version=1.5.0 commit=2939036 build=2026-12-24 files=95 quickboot=True`；`sha256sum -c`/`xz -t`通过、822,083,584B、`extlinux=frontend=linkslot pp_screen=720x480`。rootfs start.sh恢复首版0755/**7,593 B** SHA `f314e29ffd0f12dd5f83e48b6ba08d268429613913db83d4d1d9358a1811b600`，与git首版逐字一致且解包确认不含任何Mesa实验文本；rootfs quickboot 0755/336,480B同产物。BOOT linkslot SHA `b47b00f2…cb21`、bootanim/quickboot/launch与产物/源码一致，在mcopy提取后严格断言二进制无五个新增实验标记，输出`ROLLBACK_BASELINE_NO_EXPERIMENT_MARKERS_OK`；清单四关键哈希匹配，`MANIFEST_V150_OK`、`VERIFY_RG34XX_OK`。sh语法与`paperplane-launch: all passed`通过。
- **边界**：只做编译/注入/解包/容器版本验证，**未真机刷写**。第一版9cdd曾被使用但本次没有保留其确认可见的录像，因此不能宣称新镜像已实测恢复；请真机验证实际书架可见可操作并回传日志/视频。如果基线仍黑屏，则问题不在这三项运行时改动内，应停止继续盲刷并从硬件/显示栈做最小A/B。性能恢复首版水平，不包含第二版短暂测到的3.05s加速。

## 未发布（事故纠正：第三次仍黑屏，完整回退全部运行时实验到首版 `9cdd70d`；前两次根因结论作废）
- **新真机证据（`日志 (1).zip` SHA `6e8e7834…4382` + `video_20261224_101017.mp4` 6.434s）**：运行确为回退版 `linkslot 1.5.0 (1fca9b9)`；视频约2.0s显示品牌快启、持续到约6.0s后约6.4s变黑，未出现书架。三次正常关机，`frontend exits rc=0`（15.93/5.29/6.21s），无panic/OOM/GPU fault/FAT损坏。**关键反证：本次日志五个程序 `gl cache: hit` 全部命中**，`glcache` 已恢复；因此“Mesa禁用导致唯一黑屏原因”以及“首次miss/no binary就是根因”的判断均不成立，向用户致歉。
- **第二次成果与边界**：Mesa实验版确实把EGL调用降到8.3ms、首UI到uptime3.05s，但黑屏；第三版回退Mesa后，GBM surface创建重新出现约2.1s随机池等待（`kms: output→kms: gbm surface`），EGL调用本身仍约8.3ms，完整首帧更慢（约uptime4.74–5.74s）且仍黑。故不能把随机池等待与黑屏混为同一原因；第三版仅回退了其中一个变量，并未完成全回滚。
- **完整运行时回退**：把 `crates/slot-gfx/src/kms.rs`（e273a53新增的KMS modules/card/output/gbm/egl call打点）、`crates/slot/src/device_app.rs`（db68519的quickboot_present/Fast-Resume首帧保持与新打点）、`paperplane/frontend/overlay/frontend/linkslot/start.sh`（e273a53的Mesa unset/注释）恢复为构建首个v1.5.0时的 `9cdd70d` 版本；`git diff 9cdd70d --` 三个运行时文件为空。当前不再声称具体是打点扰动还是Fast-Resume改动触发，只保留事实：这些是相对曾可正常使用的首版仅剩的运行时差异，必须全部撤出。`card/test-paperplane-launch.sh`保留静态断言禁止向完整GL前端设置Mesa禁用环境，但不再要求unset。
- **产物处置**：第三版 `1fca9b9` SHA `b386dc4b…713b` 也确认黑屏，已从 `artifacts/` 移至忽略隔离目录 `target/pp-image-out/rg34xx-v150-BAD-1fca9b9.img.xz`，不得交付。首版 `9cdd70d` 备份SHA `912584925026b95b7c5dedca829562cb9131a7920b868966bc160eb25816369b`保留，可作临时回退；是否能在本轮真机恢复显示仍需再次真机验证。
- **下一步**：需按与 `9cdd70d` 完全相同的运行时重新构建并核对关键二进制/脚本哈希；新镜像验证能显示完整书架后，才可逐项单独复测优化，不得把打点、Fast-Resume保持、Mesa实验捆绑成一次发布。当前只完成代码回退/脚本检查，尚未重建新包或真机确认。

## 未发布（RG34XX v1.5.0 第三次构建：2026-12-24 10:03，黑屏回归修复版，基于 `1fca9b9`）
- **版本仍为 1.5.0，必须替换坏的第二版**：本镜像撤销 `MESA_SHADER_CACHE_DISABLE=true MESA_DISK_CACHE_MULTI_FILE=false` 对完整 GLES 前端的导出，改用主动 `unset`恢复Mesa默认缓存并清除父环境继承值；保留 Fast-Resume 首帧保持、KMS分段打点、Mesa驱动自有 `glcache`、此前全部启动/Web修复。第二版 `db68519` 的SHA `05d31e18…a4c0` 已确认黑屏，不应使用；构建准备时 `artifacts/` 已无该文件（外部已移走），未覆盖坏文件；已知可显示的首版备份 `target/pp-image-out/rg34xx-v150-9cdd70d.img.xz` 仍在。
- **arm64 重编译（rust:1.96-bullseye，SLOT_GIT_HASH=1fca9b9 DIRTY=0 BUILD_DATE=2026-12-24）**：
  - `linkslot`：**45,873,256 B**，SHA-256 `ff96209c62d28dc1125e5b669f642e4222d9daa06ea48a85475d2a04dac9a0d9`；容器实际 `--init-root` 输出 `slot: version: linkslot 1.5.0 (1fca9b9)`；含 `fast-resume hold startup frame`、`kms: egl initialize call`、`slot: web: stop finished in`，不再包含Mesa禁用环境逻辑（该环境只在rootfs脚本）。
  - `slot-bootanim`：541,360 B SHA `1fb120cde847397f06b49a8b4c86c59ff4bf9aed22453bba5114bd57f33b99ae`；`slot-quickboot`：336,480 B SHA `43f07e739fd709b87f1dbe967e19f7d277d85e1c14d500b67630d00c6e1c19c8`，两者同已知正常构建。既有一条 `host_dock.rs` unused assignment warning，不影响。
- **最新交付镜像**：`artifacts/paperplane-linkslot-rg34xx-1.5.0.img.xz`，**217,266,112 B**，mtime 2026-12-24 10:03:56；SHA-256 `b386dc4be08eae3d635642ecb685a4f3a7efc927fb708b2e6cefee94b216713b`；`.sha256`同目录相对路径。请以 **b386dc4b…713b** 区分并替换 `05d31e18…a4c0`。
- **全量离线校验**：inject自动在临时payload生成 `version=1.5.0 commit=1fca9b9 build=2026-12-24 files=95 quickboot=True`；`sha256sum -c` OK、`xz -t` OK、镜像822,083,584 B、`extlinux`=`frontend=linkslot pp_screen=720x480`。rootfs `/frontend/linkslot/start.sh` 0755/**8,326 B** SHA `d8e5e261652a124c8cb659997385ee1111491be73954b044acbb7327a9aaed6f` 与源码一致；解包脚本检查：无 `export ...MESA_SHADER_CACHE_DISABLE`，存在 `unset MESA_SHADER_CACHE_DISABLE MESA_DISK_CACHE_MULTI_FILE`，输出 `MESA_CACHE_RESTORED_AND_ACTIVE_UNSET_OK`。rootfs quickboot 0755/336,480B同产物；BOOT linkslot SHA `ff96209c…a0d9`、bootanim/quickboot/launch与构建产物/源码一致，清单四关键哈希匹配，`MANIFEST_V150_OK`、`VERIFY_RG34XX_OK`。脚本语法与 `paperplane-launch: all passed`通过。
- **验证边界/预期**：只完成编译、注入、静态/解包/容器验证，**未真机刷写**。本修复恢复首版已知可用的Mesa默认缓存渲染路径，目标是恢复可显示可操作书架；随机池等待可能回归，完整UI约4.65秒不能宣称仍保留第二版的3.05秒成绩。下一份日志确认无连续 `gl cache miss/no binary`（首次冷卡仍可能正常编译并保存缓存，不应仅凭首次miss判断失败），重点看实际屏幕能进入书架、`kms: egl initialize call→egl initialize`间隔及最终可操作时间；Fast-Resume仍待真实游戏状态验证。

## 未发布（紧急回退：第二版 Mesa 随机池实验导致快启后黑屏，无法显示书架）
- **真机证据（用户日志 `日志.zip` + 录屏）**：运行 `linkslot 1.5.0 (db68519)`，四次均正常关机、FAT干净、无OOM/panic/GPU fault，`frontend exits rc=0`。录屏显示约3.45s出现品牌快启图，约5.47s直接变全黑后不再出现书架；用户关机前界面黑屏，不是卡在品牌画面。日志 `first ui frame at 1783.4 ms (uptime 3.05s)`、`first render 1771.6ms`，随后 `deferred faces` 后用户退出；首次启动最长约12s仍未得到可见书架。
- **根因**：第二版相对首版唯一启动行为差异是 `e273a53` 在 rootfs `start.sh` 导出 `MESA_SHADER_CACHE_DISABLE=true MESA_DISK_CACHE_MULTI_FILE=false`。实测它确实消除等待：`kms: egl initialize call1269.8ms→egl initialize1278.1ms`（仅8.3ms，首帧上屏uptime3.05s，较首版4.65s快1.60s，crng到uptime3.272s才完成）；但同时真机出现持续黑帧与仅有的连续 `gl cache: miss → no binary`（5个程序全部无法取回driver binary）。上游这两个词用于**静态软件菜单忽略Mesa**，并为随机池就绪前启动的游戏暂避缓存；上游并不把它们用于运行完整 Mesa 前端的进程。直接套到 linkSlot GPU 前端不安全。`db68519` Fast-Resume保持仅在 `fast_resume=true` 生效，本次0游戏普通启动未触发；KMS新增marks仅缓冲打点，不是根因。
- **修复**：`paperplane/frontend/overlay/frontend/linkslot/start.sh` 删除两项 export，改用 `unset MESA_SHADER_CACHE_DISABLE MESA_DISK_CACHE_MULTI_FILE`，恢复 Mesa 默认缓存并清除可能从父环境继承的实验值；保留自有 glcache、KMS分段打点、Fast-Resume真帧保持。`card/test-paperplane-launch.sh` 新增禁止再次导出、必须主动unset的静态回归断言。
- **取舍与状态**：优先保证能显示/操作书架和游戏；预计恢复到首版已知可用的显示路径，随机池等待可能重新出现（不能宣称3秒目标已达成）。第二版 `db68519` 镜像应立即弃用，待包含本修复的新镜像构建并真机确认可见书架；当前未重新打包/未真机复测，不推送。

## 未发布（RG34XX v1.5.0 第二次构建：2026-12-24 09:21，基于 `db68519`）
- **版本仍为 1.5.0（用户未要求再升版本）**：加入 `e273a53`（参考上游禁用 Mesa 启动期磁盘缓存两项环境变量 + KMS/EGL 分段打点）与 `db68519`（PaperPlane Fast-Resume 无BIOS动画时，品牌快启画面保持到第一帧真实游戏帧 + Resume打点）。前一版 `9cdd70d` 镜像备份到忽略目录 `target/pp-image-out/rg34xx-v150-9cdd70d.img.xz`（SHA `91258492…369b`），不交付。
- **arm64 产物（rust:1.96-bullseye，SLOT_GIT_HASH=db68519 DIRTY=0 BUILD_DATE=2026-12-24）**：
  - `linkslot`：**45,873,368 B**，SHA-256 `a341dac58e80d660ded58ede125286ceaa7a4d5769118829dbbd296f22cece43`；容器实际 `--init-root` 输出 `slot: version: linkslot 1.5.0 (db68519)`；二进制含 `kms: egl initialize call`、`fast-resume hold startup frame`、`fast-resume prestart requested`、`slot: web: stop finished in`。
  - `slot-bootanim`：541,360 B SHA `1fb120cde847397f06b49a8b4c86c59ff4bf9aed22453bba5114bd57f33b99ae`（与首版相同）；`slot-quickboot`：336,480 B SHA `43f07e739fd709b87f1dbe967e19f7d277d85e1c14d500b67630d00c6e1c19c8`（与首版相同，实测 `1.5.0 protocol=1 frame=320x240 rle_bytes=11848`）。
- **最新交付镜像**：`artifacts/paperplane-linkslot-rg34xx-1.5.0.img.xz`，**217,265,804 B**，mtime 2026-12-24 09:21:09；SHA-256 `05d31e187d10dc31e88293fdef6ef5949cf8d65e58ec85ff4cd744a6b955a4c0`；`.sha256`同目录相对路径。同名文件已更新为第二版，请以新SHA区分。
- **校验**：`sha256sum -c`、`xz -t`通过；自动生成清单 `version=1.5.0 commit=db68519 build=2026-12-24 files=95 quickboot=True`；解包 `extlinux` 为 `frontend=linkslot pp_screen=720x480`。rootfs `/frontend/linkslot/start.sh` 0755/**8,119 B** SHA `87ae4f21706099bb28a3bcb3f2bf9622a944060c0180c643367c56d04f48d115`，含 `MESA_SHADER_CACHE_DISABLE=true MESA_DISK_CACHE_MULTI_FILE=false`、quickboot与回退开关，无 `uptime_now()` 重定义；`/frontend/linkslot/bin/slot-quickboot`同构建产物。BOOT内 linkslot SHA `a341dac5…ce43`、bootanim/quickboot/launch与上表或构建产物一致；清单四关键文件哈希匹配，`MANIFEST_V150_OK`、`VERIFY_RG34XX_OK`。**未真机刷写；随机池门槛是否消除、完整UI最终耗时、Fast-Resume到游戏首帧均待新真机日志确认。**

## 未发布（PaperPlane Fast-Resume 首帧保持：品牌快启画面直切游戏帧）
- **问题**：PaperPlane 无实播 BIOS 动画时 `boot_intro_active=false`，原 Fast-Resume 的 `hold_black_swap` 不生效；主循环可能在核心/ROM/状态仍在加载时先提交空帧或加载 UI，提前终止 `slot-quickboot` 并让品牌画面闪成非游戏画面，随后才出现游戏首帧。视觉上像“快启画面结束了但游戏还没开始”，并增加不必要的首次 GL 提交。
- **修复**：`crates/slot/src/device_app.rs` 将首次 swap 保持条件从仅 `boot_intro_active` 扩为 `boot_intro_active || quickboot_present`。`quickboot_present` 必须读到 helper 的有效 v1 `ready` 报告；仅存在控制目录、helper失败/不支持的 fb0 时不会空等。游戏首帧 `step_emulator` 返回真实新帧并渲染后再提交；保持上限仍为循环开始后3秒，核心失败/回退书架/插入态不再应保持时立即释放，不改变存档恢复、核心加载或错误路径。
- **新增内存打点**：`fast-resume prestart requested`、`fast-resume hold startup frame`、超时/回退时的 `fast-resume hold released before game frame`。现有 `load resume.state` / `load core` / `load rom` 是从核心 worker 发出的毫秒/u uptime序列，`first game frame` 是真帧，`first ui frame`+`slot: quickboot` 是提交上屏，可用于下一次真机拆解“上电→Resume加载→首帧可玩”。打点延续首帧前缓冲、不增加vfat写。
- **取舍/边界**：Fast-Resume 无实播 BIOS 动画时，PaperPlane 用户将看到品牌快启图一直保持到第一帧游戏画面（或3秒兜底），不再看到中途加载UI；前3秒内打开菜单/存档失败回退会按状态条件释放。若 MESA随机池修复未消除 GPU 等待，首帧上限仍受显示初始化约束；需新镜像加真实保存的 resume 状态真机测量，当前没有 PaperPlane Fast-Resume 实测秒数，不能承诺达到上游 Resume 预估的3–5秒。普通启动路径 `boot_intro_active=false && quickboot_present=true` 但 `fast_resume=false` 不受本保持条件影响，仍按正常换场在首UI提交后退出helper。

## 未发布（真机 v1.5.0 启动复核：参考上游禁用 Mesa 磁盘缓存的 urandom 门槛）
- **新日志证据（`Desktop.zip`，linkslot1.5.0/9cdd70d，0游戏，4次正常关机）**：快启首帧 uptime **0.920/0.960s**；完整 UI 进程内 **3388.5/3440.2ms**、uptime **4.65/4.70s**。空库修复生效：`scan:list 427.2ms → scan 427.4ms`（原约1296ms），但 `boot faces prebake done 913ms → egl initialize 2976.5ms` 暴露约 **2063ms** 新等待；内核 `Initialized panfrost uptime≈2.204s` 已完成，而 `random: crng init done` 在 uptime **4.075–4.115s**，EGL完成约4.24–4.31s，高度吻合 getrandom 等 crng。M2未触发（0游戏）。
- **参考上游修复方向**：上游 `paperplane-menu/frontend/.../paperplane/start.sh` 明确导出 `MESA_SHADER_CACHE_DISABLE=true MESA_DISK_CACHE_MULTI_FILE=false`，注释说明 Mesa 即使禁用/创建缓存对象也会读 `/dev/urandom`，Linux7.2随机池未就绪时拖慢前端/游戏启动。本仓库 `paperplane/frontend/overlay/frontend/linkslot/start.sh` 在 PaperPlane 环境补上同样两项；不禁用 linkSlot 自有 `GAMES glcache`，不改内核熵、不复制上游 `MALLOC_ARENA_MAX=1`（避免影响 linkSlot 多线程分配）。**取舍/风险**：Mesa内部磁盘缓存被禁用，回退到自有程序二进制缓存，极端情况下首次 GL 程序加载可能略慢或缓存行为不同；需新镜像确认 `kms: egl initialize call → egl initialize` 是否不再等到 crng，未真机前不保证提速数值。
- **KMS 分段打点**：`crates/slot-gfx/src/kms.rs::open` 新增内存缓冲 marks `kms: modules`、`kms: card`、`kms: output`、`kms: gbm surface`、`kms: egl initialize call`，用于下份日志直接区分模块/GBM/Mesa EGL 等待；不打卡、不改变渲染/时序逻辑。当前已交付 v1.5.0 镜像尚未包含本提交，需重新构建验证。

## v1.5.0（2026-12-24）
**开机快启与真实货架优化、Web 地址弹窗退出修复、发布元数据修正。**

- **新增 `slot-quickboot` 启动层**：极小独立二进制在只读 rootfs 中直接写 `/dev/fb0`，内嵌品牌启动图（320×240 RGB565 RLE，11,848 B）软件等比绘制；与 linkSlot 的 warm-up 并行，正常启动 **uptime 0.960 s** 已上屏。首次成功 KMS `surface.swap()` 后由完整 UI 直接替换，临时控制协议 `ready/committed/failed/exit`、12 秒租约、父进程退出与失败回退；GBA BIOS 实际动画不叠加，支持 `fastboot.off`/`SLOT_QUICKBOOT=0`。
- **多游戏库缓存优先（M1/M2）**：冷扫描跳过同步 SQLite 覆盖；非空 `library.cache` 首帧前不遍历 Games/Labels、不等元数据刷新，首帧后低优先级核对签名，离线增删/移动 ROM 自动补齐颜色与元数据并安全应用新书架；空/损坏/旧版缓存回退同步扫描。真机实测新版本正常空库样本完整 UI 由旧 `5.15s` 降到 `4.17s`（约快0.98s），但当前测试卡为 **0 游戏**，M2 多库加速和最新空库 SQLite 跳过仍需下一轮有游戏真机验证。
- **彻底跳过空库 SQLite**：`cart_meta::ensure_all(root, &[])` 直接 `Ok(0)`，不再打开/创建 vfat 数据库，去掉真机日志中 `scan:list → scan` 之间约 **1.30 秒**等待；新增回归测试。
- **Web 地址弹窗退出**：`stop_web` 先清除状态，再把 `server.stop()` 移到 `slot-web-stop` 线程，不再阻塞 UI 重绘；接受 B按下/释放、A、QuickMenu；记录 `started/dismiss/stop finished` 诊断日志。主机真实 Web 启停回归约0.8ms；设备上是否确为 join 停滞仍待新镜像日志确认，但即使停止慢界面也能立即关闭。
- **未配置云同步不再写 error**：active WebDAV URL 为空时，Web `/api/sync` 直接返回本地缓存文件视图，不调用 `linksave cache query`；已配置路径不变。
- **PaperPlane 退出交接熄屏**：电源请求交接前 `set_backlight(0)`，避免约1.6秒卸载期间面板滞留最后一帧；Power/重启行为契约不变。
- **发布防回归**：镜像注入脚本现在将 payload 复制到临时目录，并自动重新生成与实际字节/二进制构建身份一致的 `linkSlot/version.json`，校验版本、commit、linkslot与quickboot哈希；不再继承旧 1.4.0/dev-016 清单。Cargo `quickboot` profile（`opt-level=z`、LTO、strip、panic=abort）与构建脚本/清单同步。
- **已知限制**：上游 `regulatory.db` 未打包只产生无线监管域告警，不阻断 WiFi/DHCP/当前联网；上游诊断脚本缺少可选 `/run/paperplane/sdtune` 为正常提示，未擅自改上游；异常断电可能仍损正在写的文件/日志，FAT 修复只回收未干净关机产生的日志碎片；完整货架仍未达到上游1.7s黑屏首帧口径，M3软件轻量交互首屏未立项。最终镜像/哈希与验证见下方构建记录。
- **首版 RG34XX 构建（2026-12-24 08:21，基于 `9cdd70d`；已被第二次构建替代，仅历史记录）**：首版镜像217,263,640 B，SHA-256 `912584925026b95b7c5dedca829562cb9131a7920b868966bc160eb25816369b`，备份在忽略目录；arm64 linkslot 45,860,784 B SHA `ddf0dd9a…5665`。首版未包含后续 Mesa 环境规避与 Fast-Resume 首帧保持，不应与最新同名文件混淆。

## 未发布（12/24 审计后续：注入时重生成版本清单、未配置云同步不调用 linksave cache）
- **修复 `version.json` 过期根因（交付流程缺陷）**：此前手工复用旧 `target/pp-payload` 做 RG34XX 镜像，二进制更新了但卡侧清单仍是 1.4.0/c5daf39/dev-016，且未列 quickboot。升级 `paperplane/scripts/inject-official-image.sh`：
  - 复制 `PAYLOAD_DIR` 到注入临时目录，绝不改源 payload、绝不信任其中的旧清单；在注入前用 `build/version_json.py` 从实际将写入 BOOT 的全部文件重新计算 manifest。
  - 版本从 `Cargo.toml` workspace version 读取；构建身份用 `SLOT_GIT_HASH`（缺省读取 clean git HEAD，脏树追加 `-dirty`）、`SLOT_BUILD_DATE`、可选 `SLOT_BUILD_DEV`、`SLOT_UPSTREAM`，需与编译链接码时身份一致。
  - 第五参数 quickboot 必须与 payload 内 `System/linkSlot/bin/slot-quickboot` 逐字节一致；manifest 后置校验版本/commit/linkslot与quickboot哈希，错误立即退出2，不再产出自相矛盾的镜像。
  - 已把本地 `target/pp-payload/linkslot/linkSlot/version.json` 重建为实际旧镜像二进制身份：version1.4.6 / commit25b11e0 / build2026-12-23 / 95 files，含 linkslot/bootanim/quickboot/launch哈希；该目录被忽略，**不代表已重新打包**。
  - 最小夹具验证：注入脚本在复制 base 前已生成 `version=1.4.6 commit=test123 files=2 quickboot=True` manifest；quickboot不一致夹具退出2并明确报错；`sh -n`通过。
- **修复未配置 WebDAV 的 linksave 报错噪声**：日志 `[error] cache result=error config webdav.url 不能为空` 来自 Web 页面打开后 `/api/sync` 的 `read_caches → engine_caches → linksave cache query`，并非启动扫描或后台同步本身。`crates/slot/src/web/api.rs::read_caches` 在 active `config.webdav.url.trim().is_empty()` 时直接返回本地缓存文件视图，不再调用引擎解析空配置；已配置 URL 的行为不变。新增 `unconfigured_sync_uses_local_cache_view_without_probing_linksave` 测试。
- **不改/不可恢复项**：① 已截断的旧 `system-00005.*` 是未干净关机后的 FAT 修复结果，日志内容无法恢复；本次已有软件修复减少网页退出卡住→强制断电的诱因，但不能保证任何异常断电不损文件。② `regulatory.db` 是官方 PaperPlane rootfs/内核监管数据库固件缺失，不影响本次 WiFi/DHCP/时间同步；直接塞入不同监管域数据库可能改变 AP/信道行为，未擅自修改上游 rootfs。③ `/run/paperplane/sdtune` 缺失是上游诊断脚本对可选 SD调参缓存的正常提示，不需要修复。④ Web 弹窗/B退出修复与空库 SQLite 跳过见上一条 `ccaf03a`，均待下一次重新构建生效。

## 未发布（12/24 真机日志修复：空库仍同步开 SQLite、Web 地址弹窗关闭健壮性）
- **新镜像实际开机数据（`rg34xx_20261224074901_log.zip`，运行 `25b11e0`，0 个游戏）**：
  - 正常启动样本（`slot.log.1`）：快启层 `first_present_uptime=0.960s`、自身绘制 `8.8 ms`；完整 UI `first ui frame` 进程内 **2902.8 ms / uptime 4.17s**。旧空库基线 3877.4 ms / uptime 5.15s，完整货架约快 **0.98s**。
  - 最新样本（`slot.log`）：上次强制断电后 PaperPlane 修 FAT 脏标记 **780 ms**（`fat_repair_GAMES.log`；system-00005 日志被截断），`t3_handoff` 从正常 0.55–0.56s 变 1.44s，快启首屏 1.760s、完整 UI 3004.8ms / uptime **5.07s**。该次比正常启动多约0.9s，不能作为代码回归结论。
  - 新镜像首次启动有一次 `games setup 2980 ms`（格式化/初始化 GAMES）；后续正常启动 t3=0.55s。
  - **M2 未被真机覆盖**：库为 0 个游戏，`load_boot_snapshot` 按设计拒绝空缓存，日志仍是普通 `cache hit (0 games, 220.9ms)`，没有 `cache snapshot (signature deferred)`，需有游戏且产生非空缓存后再验。
- **根因 1：空库仍在 `App::boot` 同步打开 SQLite**。`da124ad` 只让 `refresh_metadata` 空库返回；`slot-store::cart_meta::ensure_all(root, &[])` 仍无条件 `open(root)`，vfat 上在 `scan:list` 后卡到 `scan` mark **约 1.30 秒**（boot log.1: 425→1721ms）。修复：`ensure_all` 对空 `carts` 直接 `Ok(0)` 不打开/创建数据库；新增集成测试 `ensure_all_with_no_carts_does_not_open_or_create_the_database`。按旧日志分段预计可去掉约1.3s，**未构建/未真机确认，不先宣称最终时间**。
- **根因 2（问题1）：Web 地址弹窗关闭**。代码正常路径支持 B/A/QuickMenu 关闭；主机新增真实 `WebServer` 启停回归 `b_closes_a_started_web_address_popup_and_returns_promptly` 通过，`stop_web` 约0.8ms。但原实现主线程同步 `server.stop()` 会 `join` accept线程，若设备上唤醒连接/join停滞，弹窗清空后无法重绘，屏幕会停在地址页；并且整个 Web 操作没有日志无法判定 B 是否送达。修复：
  - `App::stop_web` 先清弹窗/停止状态，再把 `WebServer` 移到 `slot-web-stop` 线程执行 `stop`，主循环立即返回可重绘；原 `WebServer::stop` 对直接调用者语义不变。
  - 弹窗处理同时接受 `GbaDown(B)`、`GbaUp(B)`、`GbaDown(A)`、`QuickMenu`。
  - 增加低频日志：`slot: web: started url=…`、`slot: web: dismiss input=… state=…`、`slot: web: stop finished in … ms`、启动失败/取消原因。下次真机若仍卡，可由日志区分“B 未送达主循环”还是“已请求停止但后台未完成”。
  - **未在真机复现阻塞点**：现有日志没有 key-probe/web 行；修复可保证即使停止 join 卡住也不再阻塞界面，但不能在无真机数据时断言一定是 join 导致。
- **验证**：新 `ensure_all` 空库回归与 cart_meta 套件10项通过；Web 弹窗真实启停回归通过并记录 started/dismiss/stop 0.8ms；待最终全工作区检查。需重新构建新镜像才能获得此修复；DEV不升版本，未推送。

## 未发布（RG34XX 第七次重打：2026-12-23 22:39，基于 `25b11e0`）
- **构建内容（DEV 不升版本，仍 1.4.6）**：在 `70d1d84` 可用基线之上整合退出熄屏 `9c190e6`、多游戏库冷扫描/元数据优化 `da124ad`、M1 `slot-quickboot` `758b468`、M2 cache-first `0a7cabb`，以及正式 arm64 编译发现的两个 Unix 接线修复 `3d73650`（Frontend 对账入口）与 `25b11e0`（bootanim 标记调用）。
- **正式 arm64 编译（rust:1.96-bullseye，固定1.96.1工具链，SLOT_GIT_HASH=25b11e0 SLOT_GIT_DIRTY=0）**：`linkslot` **45,851,456 B** SHA-256 `07043877dfde64424bd506f5bea1aa3221e674757cf1c27183e5835922f18211`（arm64 容器 `--init-root` 实际输出 `linkslot 1.4.6 (25b11e0)`，含 quickboot/cache snapshot 标记）；`slot-bootanim` **541,368 B** SHA `33712406ce54a30ccbd77bb59fc88313e0a9269374388cb841a8f317a3094381`；`slot-quickboot`（arm64 GNU quickboot profile）**336,480 B** SHA `c6fa4ba1fd7caa2b896695d779bd723141c69e698fc6de2d9c83856520a3431c`，均在 arm64 容器实际运行 `--info` 正常。
- **RG34XX 新镜像**：`artifacts/paperplane-linkslot-rg34xx-0.1.0.img.xz`，**217,391,260 B**，SHA-256 `80085cf970f288499501319fca27cae1facbd36c4a06d85fbb19a851522fe3c3`；`.sha256` 使用相对路径。19:18 旧镜像备份到忽略目录 `target/pp-image-out/rg34xx-1918-before-m1.img.xz`，不交付。
- **校验**：`sha256sum -c`、`xz -t` 通过；解包镜像822,083,584 B，与官方基础镜像相同；`extlinux` 为 `frontend=linkslot pp_screen=720x480`。rootfs `/frontend/linkslot/start.sh` 0755/7,593 B SHA `f314e29f…1b600` 与源码逐字节一致；`/frontend/linkslot/bin/slot-quickboot` 0755/336,480 B 与 arm64产物一致；BOOT `/linkslot` 内 linkslot、slot-bootanim、slot-quickboot、launch.sh 均与构建产物/源码逐字节一致（验证脚本输出 `VERIFY_RG34XX_OK`）。
- **交付边界**：仅完成 arm64 构建、镜像注入与离线分区校验；**未真机刷写/未测开机耗时与视觉/资源回归**。需使用新 SHA 镜像，记录见被忽略的 `doc/paperplane-acceptance/image-build.md` §11。未推送。

## 未发布（M2 多游戏库 cache-first：快照先出首屏，首帧后核对卡片变化）
- **目标与依据**：承接 [借鉴上游快启详细设计 §6](doc/paperplane-fast-boot-design.md)。M1 改善可见首屏；M2 才缩短真实完整书架 T_ui。此前正常启动即使缓存有效也要在 `App::boot` 前遍历 Games/Labels 验证签名；627 游戏日志中完整扫描线程要约 2.0 秒。
- **快照优先**：`slot-store::scan::load_boot_snapshot(root)` 只读结构/版本合法的非空 `library.cache`，不遍历 Games/Labels、不触碰 SQLite；空库、缺失、损坏或旧版本缓存返回 `None`，继续原有同步 cache-aware 扫描，不拿空列表冒充可用书架。
- **启动通道**：`App::prefetch_scan_async` 新通道先交付快照，`take_prefetched_scan` 不再等待签名校验；命中快照时写内存缓冲 mark `scan: cache snapshot (signature deferred)` 与 `scan: list from snapshot`，首帧前不落额外卡日志。Fast-Resume 与旧 `prefetch_boot_async` 路径不变。
- **首帧后对账**：新增 `crates/slot/src/library_followup.rs`。首帧完成后主循环调用 `App::poll_background_library_update()` 才启动一次低优先级 `slot-lib-verify` worker（先让出 800 ms供首帧后即时 UI/卡带外观）；worker 调用既有 `scan_cached` 核对签名，如离线增删/移动 ROM 导致变化则重新扫描，复用 `assign_missing` 补新卡初始颜色、`ensure_all` 补元数据行，把新列表交回主线程。
- **安全应用**：`App::reload_shelves` 抽取 `apply_scanned_library`，后台变化只在正常书架 `Phase::Shelf`、非文件夹视图、无电源/开机动画、非关机时应用；游戏/自动菜单/其它阶段不被打断，结果保留到回到普通书架再重建。复用既有 `resync_after_library_change` 保留各架当前 `(platform, stem)` 光标、失效并重建卡带 face、刷新目录/机台信息；不修改存档或游戏文件。签名相同或仅元数据缓存变化时不重建 UI。
- **用户体验取舍（优先真实首帧速度）**：离线增删/移动 ROM 后首次开机，可能先短暂看到上次的货架，约 0.8 s 后后台开始核对，确有变化才自动刷新；已删除游戏若在刷新前被尝试启动，仍依赖既有启动前文件存在性检查/错误回退，不能运行不存在的 ROM。无缓存首次安装、空库与缓存损坏场景不采用陈旧首屏。
- **验证（未整包构建/未真机）**：`slot-store` 缓存单测7项通过（含 `boot_snapshot_returns_stale_nonempty_cache_without_validation`、空/损坏/版本拒绝）；`library_followup` 2项通过（离线新增 ROM 后旧快照→后台转新列表、未变时 Unchanged、不同 root 不误消费）；`slot` 全量 lib 测试 **1122 passed / 0 failed / 2 ignored**；宿主 `cargo check -p slot` 与全工作区检查待最终复跑。真机 T_ui/T_interactive、后台 vfat 对首帧后交互影响、离线增删/快速启动竞态仍待日志与实测，不宣称达到 2.5 秒目标。

## 未发布（M1 快启：独立 `slot-quickboot` + fb0→KMS 首次提交交接）
- **依据**：[借鉴上游快启详细设计](doc/paperplane-fast-boot-design.md)。上游首帧前零读卡、极小静态程序直接写屏；当前 linkSlot 在 627 游戏日志中到首 UI 帧为 3350.4 ms / uptime 4.62s。M1 先改善可见首屏，完整货架 T_ui 仍由后续 M2 与真机日志验证。
- **新 helper**：`crates/slot-quickboot`，仅依赖 libc，无 SQLite/EGL/TTF/PNG/ALSA/输入，不写卡、不改背光/网络/电源。构建期把现有 `bootlogo.bmp` 烘焙成 320×240 RGB565 RLE（11,848 B）编进二进制；运行时软件解码，整数等比放大于 fb0（RG34XX 720×480 时居中 640×480），支持真实 stride 和 16/24/32 bpp；不支持的分辨率/格式直接成功退出，不拖累启动。宿主 Windows quickboot profile 153,088 B；交叉链接的 arm64 musl 静态二进制 **405,840 B**，满足 ≤512 KiB 体积预算（真机 RSS/CPU 仍未测）。
- **交接**：start.sh 在 PaperPlane 路径准备 tmpfs `/run/linkslot/quickboot`，与 warm_binary/linkslot 并行后台启动 helper；helper 画完写 `ready`（含 uptime/自身毫秒）后每 20 ms 低频检查 `committed/failed`，默认 12 s 租约，父 launcher 退出由 `PR_SET_PDEATHSIG(SIGTERM)` 兜底。linkSlot 在**第一次成功的 `surface.swap()` 之后**写 `committed`，不等待 helper，首帧后只输出 `slot: quickboot: ...` 诊断行；`fatal()` 写 `failed` 让失败屏尽快显示。现有 KMS 初始化不 SETCRTC，第一次 present 才接管，设计上可用完整 GL 帧直接替换 fb0 启动帧。
- **回退与兼容**：缺失/不可执行/不支持的 helper 全部安全退化旧启动；卡上 `linkSlot/Config/fastboot.off` 或环境 `SLOT_QUICKBOOT=0` 禁用。GBA BIOS 动画实际写出首帧后由 `slot-bootanim` 写 `bootanim.played`，start.sh 本次不叠加 quickboot；Fast-Resume 无实际动画时可在游戏首帧提交前显示启动层，尚未真机回归。
- **构建**：新增 Cargo `quickboot` profile（opt-level=z、LTO、strip、panic=abort）；`build/aarch64-linux.sh` 与 `build/dist.sh` 编译并收录卡侧 `System/linkSlot/bin/slot-quickboot`；`paperplane/scripts/inject-official-image.sh` 可选第五参数写入 rootfs `/frontend/linkslot/bin/slot-quickboot`（历史四参数仍可启动但提示缺少 rootfs 快启层），`manifest/package.toml` 同步。
- **验证（未整包构建/未真机）**：`slot-quickboot` 8 项 lib +3项CLI测试通过（内嵌帧/比例/stride/16/24/32bpp/协议/租约/不可用fb0退化）；`slot` 5项协议单测、`slot-bootanim` 现有测试、`card/test-paperplane-launch.sh`、shell语法通过；`cargo check --workspace --all-targets`通过；`cargo check -p slot-quickboot --target aarch64-unknown-linux-gnu`通过；musl arm64 静态链接成功。**整包、实际开机首帧、黑屏闪烁、RSS/CPU、Fast-Resume/GBA动画均待真机日志和高速摄像确认，不宣称已达到 1 秒。**

## 未发布（开机优化二：多游戏库首帧不再等待 SQLite 元数据）
- **最新真机依据（627 游戏，新 19:18 镜像）**：`slot.log` 为 `linkslot 1.4.6 (70d1d84)`，两次均 `cache miss; full scan`；最新首帧 3350.4 ms（内核 uptime 4.62s），旧基线 3877.4 ms（5.15s），只快约 0.53s。`collect 1731.4 ms` + 缓存写回使扫描线程约 2.0s；用户体感“差不多”属实。新版第 4 次启动因上次强制断电触发 FAT 修复 1510 ms，uptime 首帧更达 6.70s；第 5 次无修复。
- **优化**：`crates/slot-store/src/scan.rs` 把启动扫描的元数据叠加改为可延迟：
  - **缓存未命中**：`scan_boot()` 走纯目录扫描，不再在 `collect` 中同步打开 `library.db`；返回按目录/Labels/颜色配置得到的可用游戏列表与封面，随后后台线程等 5 秒再读 SQLite，解析封面覆盖、外壳/机种、自定义前面板并写回缓存（同时重算目录签名，避免首次分配卡带颜色后下一次启动又判缓存失效）。
  - **缓存命中且非空**：已解析的 `library.cache` 直接返回；以 `library.db`、`library.db-wal`、`fronts.cache.json` 的文件戳判断是否需要刷新。旧缓存缺戳或元数据变化时仅在后台刷新并保存到下一次启动，不再在主线程/首帧前同步打开 SQLite。空库仍直接跳过全部元数据。
  - **取舍（用户明确开机速度优先）**：离线改动的数据库封面/外壳/机种/自定义前面板等覆盖元数据，最多延后一两次启动才在界面体现；目录文件名、内置 Labels 封面、用户直接编辑的配置与游戏列表/存档不受影响。后台刷新安排在启动 5 秒后，若期间直接断电未完成，下次启动仍即时用旧快照并重新安排刷新；已存缓存先写临时文件再改名，不会留下半份新缓存。
- **测试**：`slot-store` 全量通过（89 个 lib 单测 + 各集成套件；含新增 `changed_metadata_refreshes_in_background_and_is_ready_next_boot`：首次冷扫不触碰 SQLite，缓存命中不等待新元数据，后台结果供下一次启动使用）；`cargo check --workspace --all-targets` 通过。**未构建、未真机复测**。

## 未发布（修复 PaperPlane 退出后仍显示最后一帧、看似卡在菜单页）
- **真机反馈**：启动过网络服务器后再退出，画面停在菜单页，但实际前端已经退出。核对 `PaperPlane/logs/system-00002.txt`：`frontend exits 14.32 0`，`pp_shutdown: poweroff start uptime=14.34`，`game partition unmount: clean` at 15.96，`action=poweroff`；`ags-shutdown-trace.log` 也有 `poweroff: handing poweroff to PaperPlane`。Web 服务没有阻塞退出，进程已正常退出并交给 PaperPlane 关机。
- **根因**：PaperPlane 分支的 `DevicePlatform::paperplane_request()` 写完电源请求后直接 `std::process::exit(0)`，跳过 `KmsSurface::drop()`（解除 EGL/DRM、清 framebuffer）和 `console_graphics(false)`。PaperPlane 还需要约 1.6 秒停 Wi-Fi、卸载 GAMES 才真正断电，期间面板继续扫描最后画面，所以视觉上像卡住。
- **修复**：`crates/slot-power/src/device.rs` 的 `paperplane_request()` 在同步/写请求/退出前调用 `set_backlight(0)`，先熄灭背光再做 PaperPlane 关机或重启交接（退出页的 250 ms 状态提示仍先正常渲染）。BaseOS 分支不变。**体验影响**：PaperPlane 上关机/重启会在系统真正断电/复位前先黑屏，避免保留最后一帧；可能让用户更早以为已关机，但实际关机仍以电源灯灭/系统断电为准。未真机验证，需重新构建镜像后确认。

## 未发布（RG34XX 第六次重打：2026-12-23 19:18，基于 `70d1d84`）
- **修复内容**：以已推送提交 `70d1d84` 重新编译，包含 `start.sh` 不再覆盖 PaperPlane `uptime_now` 的 `rc=2` 修复；同时完整保留此前 `faaff7d`（默认系统开机记录、`startup.log` uptime、H700 内置手柄专用映射）与 `7dc12d9`（空游戏库命中缓存跳过元数据数据库）。
- **新产物**：`linkslot` 45,797,512 B（`sha256 a317f8a5ee5e71f7ed63decbe43e9ad13681470c64bc34910958a868804e002b`，在 arm64 trixie/glibc 2.41 运行 `--init-root` 输出 `linkslot 1.4.6 (70d1d84)`）；`slot-bootanim` 544,416 B（`sha256 08b7cccf…06ce`）；`launch.sh` `aad38dc7…e8b6`。
- **RG34XX 可刷写镜像**：`artifacts/paperplane-linkslot-rg34xx-0.1.0.img.xz`，217,098,052 字节，SHA-256 `6191697c448cc5b5d1ac1aaeb4f703cdd8b79d044d93f9855775b735fce87b94`。该包替换了 18:07 含 `rc=2` 回归的镜像；其余 4 机型未动。
- **校验**：`sha256sum -c`、`xz -t` 通过；解包核对 extlinux `frontend=linkslot`/`pp_screen=720x480`、rootfs `/frontend/linkslot/start.sh` 为 0755 且 SHA-256 与工作树一致（含 `UPTIME_NOW`、无同名 `uptime_now()` 定义、含 `diag`/`boot_log.off`）；BOOT 内 `linkslot`/`slot-bootanim`/`launch.sh`/配置 README 逐字节与工作树一致。已在 Alpine BusyBox ash 对同一 `start.sh` 实跑：旧写法可复现 `rc=2`，修复版正常/关闭开机记录路径均 `rc=0`。未真机复测。

## 未发布（紧急修复：18:07 RG34XX 镜像启动 `rc=2` 回归）
- **真机反馈**：刷入 `faaff7d` + `7dc12d9` 的 18:07 RG34XX 镜像后，失败屏显示 `Frontend 'linkslot' failed 3 times, last rc=2.`。
- **根因（上一轮改动引入）**：`paperplane/frontend/overlay/frontend/linkslot/start.sh` 在 source `/lib/paperplane/common.sh` 后重定义了同名 `uptime_now()`，只设置局部变量 `up`，覆盖了原函数对全局 `UPTIME_NOW` 的填充。随后 `mount_games()` 调 `mark t_games_start`，在 `set -u` 下展开未定义的 `UPTIME_NOW`，BusyBox ash 立即以状态 **2** 退出；PaperPlane 因此重试 3 次并停在失败屏。已在 Alpine BusyBox ash 复现：旧覆盖写法 `sh: UPTIME_NOW: parameter not set`、退出码 2；并非二进制崩溃或新包刷写损坏。
- **修复**：删除 start.sh 中的 `uptime_now()` 定义，`log()` 直接调用 `common.sh` 原生 `uptime_now` 并读取 `UPTIME_NOW`。`card/test-paperplane-launch.sh` 新增“禁止重定义 uptime_now、必须使用 UPTIME_NOW”的回归检查。Alpine BusyBox ash 实跑修复后的 start.sh：正常路径和 `boot_log.off` 退出路径均 `rc=0`，能执行到参数完整的 launch.sh，`t_games_start` 正常写入，`diag` 默认创建且关闭时不创建。
- **处置**：**18:07 的 RG34XX 镜像包含该回归，不要交付/继续测试**；修复仅在工作区，**未构建**，需要重新打包 RG34XX 镜像后复测启动、日志记录与按键。

## 未发布（RG34XX 重新构建：2026-12-23 18:07，基于 `7dc12d9`）
- 按用户要求只重新构建 RG34XX 镜像，包含 `faaff7d`（默认开启 PaperPlane 完整开机记录 + `startup.log` uptime + H700 内置手柄 `PadMap::PaperPlane` 修复）、`7dc12d9`（空游戏库缓存命中跳过元数据数据库，去掉真机首帧前 2435.9 ms 瓶颈）以及此前的 EGL 配置精确匹配、失败原因落盘/`sync`、KMS 分步打点。
- 产物：`linkslot` 45,797,720 B（`sha256 9f9cf983…40d3`，`linkslot 1.4.6 (7dc12d9)`）；`slot-bootanim` 544,416 B（`sha256 08b7cccf…06ce`）；`artifacts/paperplane-linkslot-rg34xx-0.1.0.img.xz` 217,097,680 字节，SHA-256 `ce57e4752f13d6a50cfc0e5f02445d5b447c8200a2bc8a6c04ef9f76171b5981`；解包校验 `frontend=linkslot`、`/frontend/linkslot/start.sh`（含 `diag`/`boot_log.off`/`uptime=`/`sync`）、BOOT 内 `linkslot`/`slot-bootanim`/`launch.sh` 哈希与 payload 一致；glibc 2.41 容器 `--init-root` 与 `slot-bootanim --info` 通过。其余 4 机型镜像未重打（仍为 13:58 构建）。

## 未发布（开机优化：空游戏库命中缓存时跳过元数据数据库）
- **实测瓶颈**：真机成功启动日志（RG34XX，0 游戏，`slot.log`）显示 linkSlot 进程启动到首帧 3.877s，其中 `scan: cache hit (0 games, 2697.6 ms)`，`refresh_metadata()` 的 SQLite/封面索引阶段独占 **2435.9 ms**（首帧前耗时的 62.8%）；真正的方向键/画面初始化此前均正常。
- **优化**：`crates/slot-store/src/scan.rs` 的 `refresh_metadata()` 在 `carts.is_empty()` 时立即返回，不再为空库打开/创建 vfat 上的 `library.db`、读取全部元数据或加载 `FrontIndex`；扫描缓存签名校验、`slot-library.log` 报告和空库返回值保持不变。有游戏时仍完整刷新封面、外壳、机种与自定义前面板元数据，不改变显示结果。
- **预期与验证**：该场景消掉 2435.9 ms 关键路径后，理论首帧约从 3.88s 降到 1.4s 量级（内核 uptime 约 5.15s → 2.7s 量级；未真机复测，实际以新镜像日志为准）。新增 `an_empty_cache_hit_does_not_open_or_create_the_metadata_database` 单测；`slot-store` 扫描单测与集成测试通过。**未构建**（等用户明确说构建）。

## 未发布（开机记录默认开启 + PaperPlane H700 内置手柄按键修复）
- **真机反馈**：成功启动后 Web/卡内日志没有系统侧开机记录，且按键错乱、方向键等失效。核对确认：普通健康启动默认不写 `PaperPlane/logs`；linkSlot 把 PaperPlane 主线 `gpio-keys-gamepad` 当 BaseOS 旧厂商手柄，用错了 `Vendor` 解码表。
- **开机记录**：`paperplane/frontend/overlay/frontend/linkslot/start.sh` 在挂载 GAMES 后默认写入 `$PAPERPLANE_RUN/diag`，打开 PaperPlane 自带 Diagnostic logs。系统 logger 在首帧后（约 10 秒 settled 时及关机时）写出 `GAMES/PaperPlane/logs/system-<n>.txt/.csv`，包含 pp_boot/loader stages/t1–t3 等完整启动时间线；Web 导出原有 `PaperPlane/logs/**` 与 `PaperPlane/run/**` 采集即可带到。卡上存在 `linkSlot/Config/boot_log.off` 时不启用，供无插桩性能对比；`startup.log` 每行增加 `uptime=<秒>`，便于与 `slot-startup-r2.log`、`slot.log` 对齐。**体验影响**：每次启动在首帧之后多一次系统日志采集与 vfat 写入（上游默认保留最近 20 份），不阻塞首帧但可能带来少量后续 I/O/CPU 开销，尚未真机量化；正式计时可关闭后复测。
- **按键修复**：`crates/slot/src/input/evdev.rs` 新增 `PadMap::PaperPlane` / `code_to_btn_paperplane()`，按 PaperPlane 官方 H700 `PP_KEY_MAP` 的印刷标签解码：544–547→方向键、305→A、304→B、308→X、307→Y、310/311→L1/R1、312/313→L2/R2、314/315→Select/Start、316→Menu，音量/Power 保持 115/114/116。`node_map_for(..., paperplane)` 仅对 PaperPlane 的内置节点使用新表；外置 HID 仍 `Standard`，BaseOS 内置仍 `Vendor`（旧表会把 A/B 对调、X→L1、Y→X、L1→Select、R1→Start、L2→Menu、Select→L2、Start→R2，并丢弃方向键/R2/Menu）。新增逐键按下/松开/重复单测与平台选表测试；`card/test-paperplane-launch.sh` 检查日志开关与 uptime 记录。**未构建**（等用户明确说构建）。

## 未发布（PaperPlane 启动失败修复 · 发布收敛到集成镜像）
- **修复刷机后 PaperPlane 显示 `frontend 'linkslot' failed 3 times, last rc=0`**：根因有两层——① `device_app::run()` 在显示后端打开失败时直接 `return`，进程以 **0** 退出，PaperPlane 把「退出 0 但没写 poweroff/reboot 请求」记为失败，重试 3 次后停在失败屏，于是屏上只有 `last rc=0` 没有原因；② PaperPlane mainline 内核把 `panfrost` 编成模块且镜像内 `/etc/paperplane-modules` 为空（0 字节），开机无人加载，`/dev/dri` 只有 `sun4i-drm` 显示卡、没有 `renderD128` 渲染节点，Mesa kmsro 无法完成 GBM/EGL 初始化（PaperPlane 自带菜单是在首帧前自己跑 `/bin/busybox modprobe panfrost`）。
- **显示栈修复（`slot-gfx/src/kms.rs`）**：打开 KMS 前若 `/dev/dri/renderD*` 不存在，依次尝试 `/bin/busybox modprobe panfrost`、`/sbin/modprobe`、`/bin/modprobe`，仍失败则按 `/lib/modules/<release>/modules.dep` 依赖顺序 `insmod`，最多等 2 s；按 `/sys/class/drm/cardN/device/uevent` 的 `DRIVER=sun4i-drm` 选显示卡（不再假设 `card0`）、支持 `card0..7`；显示失败信息附带 `/dev/dri` 卡/驱动/已加载模块快照；EGL 初始化后的失败先 `eglTerminate` 再释放 GBM；`KD_GRAPHICS` 改到 EGL/GBM 全部成功后才设置（失败时控制台仍可用，PaperPlane 失败屏能显示原因）。
- **启动失败契约（不再无声 rc=0）**：`device_app.rs` 在显示/合成器/转屏/交换失败时于 PaperPlane 写 `$PAPERPLANE_RUN/frontend_reason` 并退出 **78**（失败屏直接显示原因、不重试）；打开显示前有 3 次短重试（400/800 ms）；`launch.sh` PaperPlane 分支对「退出 0 但请求文件不是 poweroff/reboot/menu」兜底写原因并转 78；`start.sh` 在 GAMES 挂载失败或 BOOT 负载缺失时同样写原因并 exit 78。`card/test-paperplane-launch.sh` 同步覆盖（无请求退出 0 → 78、poweroff 握手 → 0）。
- **日志统一到一个目录 `<GAMES>/linkSlot/Logs/`**：所有 linkSlot 产生的日志都落在 `<卡根>/linkSlot/Logs`（PaperPlane 为 `/mnt/games/linkSlot/Logs`），不再散落到 `/data`、`/run`、卡根或 Update 目录：新增 `startup.log`（+`startup.log.1`，`start.sh` 记录 GAMES 挂载、首启 BOOT 负载拷贝、bootanim、交接给 launch.sh）；`frontend_reason`（PaperPlane 失败屏读取的临时 IPC 文件，仍在 `$PAPERPLANE_RUN/`）的原因同时写入 `slot.log`（Rust `cannot_start` 的 stderr）与 `start.sh`/`launch.sh` 的兜底原因行；`slot-card.log` 由 `/data/slot-card.log` 改为 `<card>/linkSlot/Logs/slot-card.log`（`slot-power` 的 `card_log()`，PaperPlane 无 `/data` 分区）；`host-trace.log`/`input-probe.log` 由卡根移到 `linkSlot/Logs/`（`host_app.rs` 统一用 `open_card_log`）；自更新日志由 `linkSlot/Config/upgrade/apply.log` 改为 `linkSlot/Logs/upgrade-apply.log`（`upgrade.rs` 帮助脚本，`$ROOT` 为卡根）；`bluealsa.log` 由 `/run/slot-bt-bluealsa.log` 改为 `<card>/linkSlot/Logs/bluealsa.log`（`slot-bt.sh`，与 `bluetooth.log` 同目录）；`collect_device_evidence.sh` 增加收集 `startup.log(.1)`。系统自有的 `GAMES/PaperPlane/logs`（PaperPlane 开机记录，由只读系统分区脚本写入）与 `/run/paperplane/frontend.log`（PaperPlane 捕获的进程 stdout/stderr，tmpfs）不属于 linkSlot 日志，保持原位，但其中与 linkSlot 相关的原因都会同时出现在 `linkSlot/Logs/`。
- **可刷写镜像重打（5 机型）**：`artifacts/paperplane-linkslot-{rg34xx,rg34xx-sp,rg-sp,rg40xxh,rg28xx}-0.1.0.img.xz` + `.sha256`（新 `linkslot` 45,737,904 B `sha256 516c65fb…d8a1`、更新后的 `launch.sh`/`slot-bt.sh`/`start.sh`；已校验镜像内 `frontend=linkslot`、`/frontend/linkslot/start.sh` 0755、BOOT `/linkslot` 内文件 SHA-256 与工作树一致；新二进制在 glibc 2.41 容器 `--init-root` 运行通过）。新 SHA-256：rg34xx `54685797…1a27`（已由第三次重打取代为 `20880400…2469`）、rg34xx-sp `31ec0e4b…3a42`、rg-sp `bd1b7952…c80e`、rg40xxh `09c374cc…6053`、rg28xx `8cc47668…ae55`（见 `doc/paperplane-acceptance/image-build.md` §5–§6）。
- **发布口径**：后续版本只发布 PaperPlane 集成可刷写镜像（用户刷机即可），不再维护 BaseOS 兼容分支；本次修复只针对 PaperPlane。

## 未发布（真机版本：修复 KMS 连接器 FFI 布局导致的“无可用 DRM 输出”）
- **真机反馈**：RG34XX 刷入镜像后失败屏显示 `Frontend 'linkslot' could not start: display: gl context: gl context: no connected DRM output with a usable CRTC and mode; /dev/dri [card0:sun4i-drm card1:panfrost renderD128] loaded=[drm_shmem_helper,panfrost]`。Panfrost 模块加载、渲染节点与显示卡选择均已生效（说明上一轮 `ensure_panfrost_module`/`open_display_card` 修复有效），失败发生在 `pick_output`。
- **根因**：`crates/slot-gfx/src/kms.rs` 的 `DrmModeConnector` FFI 结构体字段顺序写错（`modes` 指针写在了 `count_modes` 之前，且多写了一个不存在的 `count_prop_values` 字段），与 libdrm `xf86drmMode.h` 的 C 布局不一致：`count_modes` 实际读到的是 `modes` 指针的低 32 位，命中负数时 `count_modes > 0` 恒为假，所有连接器都被跳过 → “no connected DRM output with a usable CRTC and mode”。
- **修复**：`DrmModeConnector` 按 libdrm 头文件改为 `… subpixel, count_modes: int, modes: *mut DrmModeModeInfo, count_props: int, props, prop_values: *mut u64, count_encoders: int, encoders: *mut u32`（64 位下大小 88 字节）；新增 `drm_slice` 安全切片（空表/负长度/NULL 返回空切片，避免 `from_raw_parts(null, 0)` 的未定义行为）；`pick_output` 失败信息附带全部连接器摘要（类型-序号、`type`、`status`、`modes` 数、`encoder`、`encoders`），下次真机排障可直接看到面板连接器状态；`encoders` 读取前判空。新增 2 项单测（`drm_ffi_structs_match_the_libdrm_c_layout` 逐字段断言偏移/大小、`drm_slice_*`），arm64 容器 `cargo test -p slot-gfx --lib kms::` 2 passed。随后按用户要求**只重打了 RG34XX**（2026-12-23 15:32）：`linkslot` 45,744,272 B（`sha256 cfd49b92…6476`，同时包含 Web 日志导出包含全部日志的改动），`artifacts/paperplane-linkslot-rg34xx-0.1.0.img.xz` 大小 217,088,296，SHA-256 `2088040010813cfdbbef34ed00efb4859297580d272979db593ae3099e642469`；其余 4 机型暂保留上一轮构建（不含这两项改动，待后续重打）。

## 未发布（真机第三轮：修复 EGL 配置与 XRGB8888 GBM 表面不匹配 → EGL_BAD_MATCH）
- **真机失败屏（RG34XX 新镜像）**：`Frontend 'linkslot' could not start: display: gl context: gl context: eglCreateWindowSurface: egl error 0x3009; /dev/dri [card0:sun4i-drm card1:panfrost renderD128] loaded=[drm_shmem_helper,panfrost]`。`0x3009` = `EGL_BAD_MATCH`；说明 KMS 选卡/连接器、`gbm_create_device`、`gbm_surface_create`、`eglGetPlatformDisplay`、`eglInitialize`、`eglChooseConfig` 都已通过，卡在 `eglCreateWindowSurface`。
- **根因**：Mesa DRM 平台（`platform_drm.c: dri2_drm_create_window_surface`）要求 EGLConfig 的通道布局与 GBM surface 的格式一致，否则报 `EGL_BAD_MATCH`（"EGL config not compatible with GBM format"）。我们的 GBM surface 是 `DRM_FORMAT_XRGB8888`（8/8/8），但 `eglChooseConfig` 把尺寸当作下限，且 Mesa 默认排序优先**通道位数总和更大**的配置（`_eglCompareConfigs`：按 Red+Green+Blue 之和降序），只取第一个匹配时拿到的是 10-bit（`RGB10_A2`）或 `RGBA16F` 之类的宽缓冲配置，于是通道位数/float 与 XRGB8888 不匹配。
- **修复**：`slot-gfx/src/egl.rs` 新增 `eglGetConfigAttrib` 绑定；`choose_window_config` 一次取回全部匹配（最多 64 个），逐个读取 `RED/GREEN/BLUE/ALPHA_SIZE` 与 `COLOR_BUFFER_TYPE`，选第一个 `config_fits_xrgb8888`（RGB 各 8 位、alpha 0 或 8、RGB buffer）的配置并记录 `slot: kms egl config r=8 g=8 b=8 a=…`；没有精确匹配时才回退第一个（保持错误可读）。新增单测 `the_xrgb8888_surface_only_accepts_8_bit_rgb_configs`；arm64 容器 `cargo test -p slot-gfx --lib` 42 passed。**已按用户指令构建并只重打 RG34XX（2026-12-23 16:48）**：新 `linkslot` 45,754,424 B（`sha256 ddee10fc6056f6b9130e2ee8ce26fbcf573c8925d55a305170582809ed54c759`），同时包含本轮 EGL 配置修复、上一轮失败原因落盘/`sync`/KMS 打点；`launch.sh` `sha256 aad38dc7…e8b6`；`artifacts/paperplane-linkslot-rg34xx-0.1.0.img.xz` 大小 217,088,728，SHA-256 `5c5046e031f17d91e909da98ab903839cf8853429cd1244024d44138bb2fb4ae`；解包校验通过，glibc 2.41 容器 `--init-root` 通过；其余 4 机型镜像未动（仍为 `516c65fb…` 那版）。

## 未发布（真机第二轮：失败原因落盘 + KMS 步骤打点）
- **真机反馈（RG34XX 新镜像）**：日志显示新 `linkslot`（45,744,272 B）已运行、`startup.log` 首启拷贝成功，但 `slot.log` 仍停在 `scan: collect …`，之后的内容（`slot: kms hint …`、`slot: kms card …`、失败原因、`slot: cannot start: …`）全部缺失；用户未提供本次失败屏文字，暂无法判断是仍停在 `pick_output` 还是已进入 GBM/EGL/CRTC 阶段。
- **日志被截断的原因**：GAMES 是 vfat 且未以 `sync` 挂载；扫描结束时的库缓存 `fsync` 把 `slot.log` 持久化到该时刻，失败前最后约 1 秒写入的行（含 KMS 诊断与原因）仍在 page cache 中，测试者看到失败屏后立即断电就丢失了；PaperPlane 自己的 `system-00001.txt/csv` 也是 0 字节，印证了立即断电。失败原因本身只写到了 tmpfs 的 `$PAPERPLANE_RUN/frontend_reason`（失败屏显示用），断电即失。
- **修复**：`slot-device::paperplane` 新增 `record_failure(root, reason)`，`cannot_start` 在写 `frontend_reason` 的同时把原因追加到 `<GAMES>/linkSlot/Logs/cannot-start.log` 并对 `cannot-start.log` 与 `slot.log` 执行 `sync_all`（把 fd 2 已写入的尾部一并落盘）；`launch.sh` PaperPlane 分支在非零退出前把 `linkslot exit=<code>` 追加到 `slot.log` 并 `sync`；`start.sh` 的 `cannot_start` 写 `slot.log` 后 `sync`；`kms.rs` 增加分步打点（`slot: kms gbm device ok`、`kms gbm surface WxH ok`、`kms egl initialized`、`kms egl context ready`）。测试：`slot-device` paperplane 6 passed（含新增 `record_failure` 用例）、`card/test-paperplane-launch.sh` 通过、arm64 容器 `slot-gfx` kms 2 passed。**未构建**（等用户说构建）。

## 未发布（Web 日志导出包含全部日志）
- **Web `GET /api/logs/export` 导出设备全部日志**：在原有 `linkSlot/Logs/**` + `linkSlot/version.json` 基础上，新增打包 PaperPlane 系统侧日志：`PaperPlane/logs/**`（GAMES 上 PaperPlane 自己的开机记录，系统脚本写）与 `PaperPlane/run/**`（`$PAPERPLANE_RUN` 即 `/run/paperplane` 下的 `frontend.log`、`frontend_reason`、`*.err` 等每次启动的临时文件，tmpfs）；仍沿用单文件 8 MB / 整包 32 MB 上限，跳过符号链接与非普通文件。`POST /api/logs/clear` 不变（只清 `linkSlot/Logs/`）。`crates/slot/src/web/logs.rs` 拆出 `export_with(shared, paperplane_run)` 便于测试；新增 2 项单测（PaperPlane 记录+运行目录内容、仅 PaperPlane 日志时仍可导出），`cargo test -p slot --lib web::logs::` 6 passed。**本次未重新构建二进制/镜像**，待下次构建生效。

## 未发布（PaperPlane 底座迁移 · 第一轮）
- **PaperPlane 前端接入**：新增 `paperplane/`（`frontend.json`、`overlay/frontend/linkslot/start.sh`、`scripts/frontend.sh`、`tests/check_frontend.py`、`README.md`）；应用与数据继续留在 GAMES 卡上（`SLOT_ROOT=/mnt/games`），rootfs 只放一个 `start.sh`；`load_frontend` / `check_game_dirs` 已用 PaperPlane 源码实测通过。
- **启动脚本 PaperPlane 模式**：`launch.sh` 检测 `PAPERPLANE_RUN`/`PAPERPLANE_REQUEST`/`SLOT_PLATFORM` 后直接 `exec linkslot`（退出码原样上抛）、不轮询 `SLOT_BOOT_MARKER`、不启动 BaseOS 的 LED/lid 守护；整文件 `dd` 预读（45 MB / ~1.9 s）改为“头 1 MiB + 尾 4 MiB”；`file_size` 不再依赖 `wc`。新增 `card/test-paperplane-launch.sh`。
- **平台识别与系统接口**：`slot-device` 新增 `paperplane` 模块（`is_paperplane`、`PAPERPLANE_REQUEST` 写请求、`PP_DEVICE_NAME` → target 映射、`/etc/paperplane-device` 解析、`paperplane_build`）；`slot-power` 在 PaperPlane 下关机/重启改为写 `$PAPERPLANE_REQUEST` 并退出；ALSA 从 `/proc/asound/cards` 发现 mainline HDMI 声卡；Web `/api/status` 增加 `platform` / `paperplane_build`。
- **显示栈**：`slot-gfx` 抽出共享 `egl.rs`，新增 DRM/KMS + GBM + Mesa EGL 后端 `KmsSurface`（`eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR)`、`drmModePageFlip` 等待 vblank、`pp_screen` 面板探测）与 `NativeSurface` 选择层；PaperPlane 会话自动走 KMS，BaseOS 保持 fbdev+Mali；PaperPlane 上 TV 主机模式入口暂以 `unavailable` 拒绝，BaseOS boot-anim 等待跳过。
- **工具**：`tools/probe-paperplane.sh` 采集真机 `/sys` 清单。
- **Wi-Fi / 蓝牙接入 PaperPlane 服务**：新增 `slot-paperplane.sh` 桥接；`slot-wifi.sh` / `linkslot-net.sh` 在 PaperPlane 下通过 `ppwifi`（`on/off/connect_hex/scan/scan_results`）联网与扫描；`slot-bt.sh` 通过 `ppbt` 开关并复用其 D-Bus/bluealsad，A2DP 路由指向 ppbt relay 回环卡；新增 `card/test-paperplane-wireless.sh`（mock 测试）。
- **LED sysfs 后端**：`led.rs` 在无 `baseos-led` 时按名字发现 `/sys/class/leds`（work/lowpwr/chg）并通过 brightness 驱动；Web LED 可用性改用 `led_available()`。
- **系统更新（ppupdate）**：新增 `system_update.rs` 与 Web 端点 `GET /api/system-update`、`POST /api/system-update/{check,download,install}`（安装仅接受 `GAMES/Update/*.update`）。
- **TV 主机模式 DRM 路径**：`slot-gfx` KMS 支持 HDMI 目标与模式选择；`slot-host` 新增 `hw/drm.rs`（DRM sysfs HDMI 检测/mode 选择）与 `session::begin_host_drm`；`host_dock` 改用 `NativeSurface`；`launch.sh` PaperPlane 分支处理 host 模式退出码 75 并自动回到手持前端；`linkdock::probe` 增加 PaperPlane 分支。
- **内核 logo 替换工具**：`paperplane/scripts/make-kernel-logo.py`（BMP→CLUT224 PPM，可改写 PaperPlane logo 补丁）。
- **GBA BIOS 开机动画（PaperPlane）**：新增 `slot-bootanim` 播放器（SBAN RLE 帧 → `/dev/fb0` 整数缩放居中显示 + 48 kHz WAV ALSA 播放，支持 `fast_resume_only` 策略与音量设置；`start.sh` 在启动链前调用，禁用/缺文件时零阻塞退出；`build/dist.sh`/`build/aarch64-linux.sh` 打包到 `System/linkSlot/bin/slot-bootanim`）。
- **LED sysfs 呼吸/律动 PWM**：`led.rs` 的 `SysfsPwm` 以 10 ms tick 在 `/sys/class/leds` 上实现 BlinkSlow/BlinkFast/Breathe 与 BGM 律动亮度（2.2 伽马、绿/红/交替，仅变化时写 brightness）。
- **Wi-Fi 热点（PaperPlane）**：`linkslot-link.sh` PaperPlane 分支：`link host` 用 hostapd（`nl80211`，wlan0 5 GHz AP）承载热点，`link join` 经 ppwifi 关联 + 静态 10.42.0.x/24，`link down` 清理并恢复 ppwifi；缺 hostapd 给出指引（`paperplane/HOSTAPD.md`）。新增 `card/test-paperplane-link.sh`。
- **验收工具与离线证据**：新增 `paperplane/tests/device_acceptance.sh`、`doc/paperplane-acceptance-report.md` 与 `doc/paperplane-acceptance/` 夹具输出（probe 59 行；acceptance 20 passed）。
- **休眠与 PaperPlane 钩子（§4.4）**：新增 `slot::suspend`（`ppwifi suspend`→`ppbt suspend`→写 `/sys/power/state` `mem`→`ppbt resume`→`ppwifi resume`，失败回滚），主循环经 `$AGS_RUN/suspend.request` 触发并先 flush 存档，`linkslot --suspend` 与 `POST /api/suspend` 为入口；6 项单测。
- **热点 hostapd 随卡携带（§4.6）**：`paperplane/hostapd/` 打包 Debian 13 arm64 `hostapd 2.10` 与 libnl/OpenSSL 共享库（`NOTICE.md`/`licenses/`，trixie 容器验证可运行），`build/dist.sh`/`build/aarch64-linux.sh` 复制到 `System/linkSlot/hostapd`，`linkslot-link.sh` 以 `LD_LIBRARY_PATH` 调用，无需改 PaperPlane rootfs。
- **验收脚本与报告**：`device_acceptance.sh` 增加 hostapd bundle 与 suspend 检查（离线夹具 21 passed）；`doc/paperplane-acceptance-report.md` 记录构建尝试（PaperPlane `build_image.py` 已接受前端与设备数据，因缺构建主机产物 `work/loader-build/h700/m3h/u-boot-sunxi-with-spl.bin` 而停止）。
- **可刷写 PaperPlane + linkSlot 镜像（5 个 supported 机型）**：新增 `paperplane/scripts/inject-official-image.sh`，对 PaperPlane 官方 `v0.1.0` 镜像离线注入 `/frontend/linkslot/start.sh`、`frontend=linkslot` 与 BOOT 分区 `/linkslot` 卡内容（工作树 release 编译的 `linkslot`/`slot-bootanim`、更新后的脚本、随卡 hostapd）；首启由 `start.sh` 从 BOOT 拷贝到 GAMES。产物 `artifacts/paperplane-linkslot-{rg34xx,rg34xx-sp,rg-sp,rg40xxh,rg28xx}-0.1.0.img.xz` + `.sha256`，`xz -t` 通过；详见 `doc/paperplane-acceptance/image-build.md`。
- 设计文档、`doc/paperplane-acceptance-report.md` 更新 §7 矩阵（镜像已产出，真机运行验收待刷机）。
- 设计文档：`doc/paperplane-port-design.md` 追加 §11 实施进展（含第二至五轮补齐项）。

## v1.4.12（2026-12-28 构建）
- **即时存档时间戳不再被未来档压住**：掌机新存即时存档与 Web「上传存档」统一用卡内时区墙钟，并取 `max(当前时间, 相册已有最大时间戳 + 1 秒)`（撞名继续 +1 秒）；云同步回来、时间戳比本机时钟靠前的即时存档不会再长期占第 1 位，新存的档排在最前，快速读档读到的就是最新那份；新档也不再被这种未来档提前挤出相册。Web 上传此前按 UTC 生成时间戳，与中国时区掌机新存的档相差 8 小时，现已统一。
- **云同步拉取不再丢本地新档**：LinkSave 引擎在下载覆盖本地（含冲突选「云端覆盖本地」）时，会把本机新存、云端与上次同步缓存都不认识的即时存档并入相册（与云端环按时间戳从新到旧合计最多 10 个），而不是只留在冲突备份目录里；下次同步会把合并后的相册推送云端。缓存里见过、已被云端删除或淘汰的档仍按云端镜像删除。

## v1.4.11（2026-12-28 构建）
- **快捷键与按键映射修复**：改绑或关闭快捷键后，旧出厂绑定不再继续生效（覆盖全部 14 个快捷键，包括 SELECT 组合与纯 L2/R2 快进/倒带）；自定义 SELECT 组合不再向游戏漏出多余 SELECT 点按；MD/SFC 上显式绑定到 SELECT+L2/R2 的自定义快捷键优先于默认画面切换（未改绑时仍保留默认画面组合）；未改动的出厂快捷键继续保留亮度长按连发、快进双击锁存等原生行为。主界面按键（上一架/下一架/收藏/收藏夹）改键后旧 L1/R1/R2 不再通过硬编码兜底继续生效；普通游戏按键改绑或设为「无」后，旧物理键不再以原始身份透传给核心。
- **遮罩自定义画面窗口**：Web 遮罩编辑器新增「调整遮罩 / 调整画面」目标切换；「调整画面」可拖动虚线框移动画面、拖四角等比缩放、方向键微调 1 像素（按住 Shift 一次 10 像素），并支持「自动居中 / 恢复默认」。画面窗口随遮罩以同名 JSON sidecar（`{ version: 1, canvas, picture }`）保存，实机渲染按同一规则使用；仅支持 FC / GB / GBC / SFC / GBA / MD 六台卡带机，街机 / NeoGeo 由机台大屏固定不支持。缺失、非法或画布尺寸不匹配时实机回退自动居中，保持旧行为。
- **libretro `GET_GAME_INFO_EXT`（环境回调 66）**：新增 `GameInfoExt` FFI 结构与扩展视图生命周期管理，在 `retro_load_game()` 前发布、返回后立即清除；为 `need_fullpath = true` 的核心（如 FCEUmm）提供完整路径、目录、名称/扩展名、元数据、ROM 字节及归档信息，并携带 ZIP 内 ROM 条目名（供核心识别内容名与区域提示）；补充普通文件、ZIP 条目、环境查询时序及 64 位结构体布局测试。

## v1.4.10（2026-12-27 构建）
- **游戏内长按电源关机默认开启**：系统设置 / 快捷菜单 → 电源管理 → 游戏内长按电源关机，新卡及没有 `power_hold_off` 行的旧卡默认开启；游戏内长按电源键直接帧边界保存并关机。仍可在菜单中关闭，用户显式保存的关闭设置会保留。
- **电池电量刷新与充电状态稳定性**：电量百分比稳态轮询保持 10 秒，降低常驻轮询开销；充电状态确定为 Charging / Discharging / Full 并发生变化时，同一 tick 补读完整电量并同步更新百分比、充电闪电与低电保护；低电时从充电变为放电会立即存盘关机，不再等慢轮询。单次 Unknown 或不可读的 `capacity` 不再覆盖已确定的充电状态或清空上次有效电量，避免闪电 / 电量簇短暂闪烁；新增电量轮询、状态保留、不可读容错与临界拔电测试。

## v1.4.9（2026-12-26 构建）
- **Web 前盖预览即时刷新**：保存已有前盖后，为重建的缩略图与默认外壳图生成新的缓存清除 URL，编辑结果立即显示，无需刷新页面。
- **批量添加游戏可真正取消**：取消 / 关闭 / Esc 现在会中止当前上传并跳过剩余队列，保留已完成文件、刷新游戏库并清理进度行，同时补充中英文提示。
- **日文假名显示**：仅扩充首帧后加载的完整字体，从现有 Noto Sans CJK SC 字体补入 157 个缺失假名字形（共覆盖 171 个假名码位）；完整字体 7,486,652 → 7,518,368 字节，内嵌 UI 子集、加载时机和启动代码均未改动。
- **编译警告清理**：清除 `slot-card-ops`、`linkslot-web`、`slot-web-client` 共 14 个警告，仅收窄测试辅助代码编译范围并删除无效赋值，不改变运行时行为。

## v1.4.8（2026-12-26 构建）
- **Fast-Resume 稀疏 ROM 缓存（默认开启）**：新增单槽 `Metadata/fastrom.cache`，由后台低优先级构建并原子替换；校验源路径 / 大小 / mtime 与 payload CRC32，损坏或过期时透明回退到原 ROM 读取，不修改 ROM 或存档。缓存 v2 省略全零页、对非零页的零字节使用零游程编码（32 MiB ROM 的 v2 缓存约 12.6 MiB）；页级解码直接写入最终 ROM 缓冲并原地校验，读取时提前把编码缓存预读到内存。首次无缓存仍走原始读取，游戏运行约 8 秒后后台生成，后续启动受益；`SLOT_FASTROM_CACHE=0` / `SLOT_FASTROM_PRELOAD=0` 可作调试回退。
- **Web 缓存开关**：`GET/POST /api/settings` 新增 `fastrom_cache`，持久化到 `web.toml`，旧卡缺省默认开启；「设置 → 通用」新增中英文开关与说明。关闭会停止读取与后台构建，并删除已有缓存及临时文件；掌机运行时也会低优先级观察配置。
- **普通启动优化**：网络 / 同步芯片贴图与 link art / 同步卡片移出首张 UI 绘制；boot-face 预烘焙与 EGL / compositor 初始化并行，并提前启动菜单贴图 worker；完整字体预热安排在正常的 boot Max 时间窗内；launch artwork 改在主线程之外准备；若干负收益调参已回退。真机（RG34XX）实测普通启动到书架首张可操作 UI 约 2.6 s uptime；模型《光明之魂2》缓存命中首游戏帧约 1973 ms 应用内 / 3.510 s uptime。
- **货架标题与字体**：动态游戏标题在全字形加载后显示，带暖金色标题骨架动画与落点闪光；内嵌 UI 字体缩减到翻译与可见源文本所需（约 0.37 MB），完整字体仍在首帧后按需加载，并报告完整字形加载结果用于启动回退。
- **Web / 媒体 / 二进制拆分**：新增按需启动的无头 Web 服务 `linkslot-web`（及 `slot-web-proto` / `slot-web-client` / `slot-card-ops` 共享层）；OpenH264 / MP4 视频与 Symphonia BGM 解码移到可选 `linkslot-media` helper；宽屏 TV 专属字体外置；helper 通过显式 `ld-linux` 启动解析路径；出包脚本改为同时构建、剥离并校验 `linkslot-web` / `linkslot-media` 与外置资源，附 Web 路由清单与拆分设计文档。

## v1.4.7（2026-12-25 构建）
- **启动观测与首帧性能**：补齐 BaseOS / launcher / 应用内启动标记、Fast-Resume 首轮渲染与资源同步细分探针、启动报告工具；纯游戏启动的首帧延后书架 / 联机专属素材，保留开机图直到真实游戏帧，并在等待期预上传 boot / deferred UI 贴图。
- **游戏内 MENU**：补齐从 evdev 到呈现 / 关闭原因的全链路诊断；隐藏时使菜单展示缓存失效，MENU 优先不被后台整批 UI 贴图挡帧；菜单纹理常驻、重开强制更新、首次创建后预热，并记录 GL 名称、错误与 RGBA 指纹。
- **资源与安装体积**：设备 ELF 剥离内部符号，外置非开机必需资源，54 张后台用可选 UI 图顺序打包为 `optional-ui.pak`；新增二进制拆分方案文档与相关工具。
- **修复与 Web**：重复导入卡带前盖合并；原版 BaseOS 缺少 `baseos-boot-anim` / `baseos-led` 时改用默认功能设置而不改写已保留的设置（动画 / BIOS / 遮罩与 LED 的保存 / 模式 / 预览 API 在原版 BaseOS 上返回 409，切回修改版 BaseOS 后恢复原有设置）；关于页显示经过校验的 DEV 构建号，同步 LinkSave 名称与源码地址。

## v1.4.6（2026-12-22 构建）
- **解锁主机模式机型限制**：不再因「尚未完成真机校准」拒绝已知 H700 机型进入 TV 主机模式；`rgsp`、`rg34xx`、`rg34xxsp`、`rg35xxplus`、`rg35xxh`、`rg35xxpro`、`rg35xxsp`、`rg40xxh`、`rg40xxv`、`rgcubexx`、`rg28xx` 共 11 个已知目标全部可用。校准标记仅作为 `profile_status` 诊断信息保留。
- 未识别的目标（不在机型表中）仍会被拒绝，因为缺少该机型的面板参数、无法保证退出主机模式时正确恢复画面；HDMI、外接电源、fb0/disp/debugfs/背光等硬件前置条件不变。

## v1.4.5（2026-12-22 构建）
- **着色器 / 帧混合面板布局对齐参考图**：面板宽度改为画面宽度约 88% 并水平居中（替代原先偏右的固定宽度），同步调整底部间距、标签与数值字号，排版符合参考图。
- **布局回归测试**：扩充 `shader_panel` 测试，覆盖面板居中、宽度比例、边界和文字布局等约束。

## v1.4.4（2026-12-21 构建）
- **实时显示浮层**：游戏内新增着色器 / 帧混合面板，通过 SELECT + A / B 打开画面右下角半透明黑框，游戏继续运行并可实时预览。
- **着色器与帧混合**：浮层可切换当前机种预设，并选择帧混合 关闭 / 混合 / 液晶拖影；帧混合默认关闭，液晶拖影按 DMG / GBC / GBA 响应曲线实现；设置按 GBA 与 GB/GBC（及其余机种）分组记忆并持久化。

## v1.4.3（2026-12-21 构建）
- **ONS 平台**：新增 ONS 视觉小说扩展包平台（OnscripterYuri 核心 `onsyuri`），含扩展包安装器、UI 与 `Games/ONS` 扫描；插入卡带时显示加载进度条；修复 ONS 输入、画面比例、成就与状态处理。
- **GBA / GBC 核心：armGBA 替换为 arqGBA v2.5**：核心接口、选择器、卡带与切换动画美术、许可证与说明同步更新（扩展包目录 `packs/armgba` → `packs/arqgba`，`build/pack_lsp.py` 的库名映射改为 `arq_gba_libretro.so`）。
- **合集导入 / 导出**：卡带平台支持子文件夹导入；导入重复 ROM 时补齐缺失资产；合集导出会携带成就包。
- **TV 主机模式**：新增可选 FPS 叠加层（Web 设置控制）；街机启动时立即显示启动进度。
- **文档清理**：移除 PC / Windows 联机测试报告。

## v1.4.2（2026-12-20 构建）
- **TV 主机模式支持全部八种平台**：补齐平台识别、货架与详情视图适配、过渡画面与主机切换逻辑（GBA / GB / GBC / FC / SFC / MD / Arcade / NeoGeo）。
- **TV 主机详情预览视频 GPU 优化**：详情页视频预览改为 GPU 图层合成，以稳定 30 fps 播放，优化进入/退出过渡与背景合成，不再挤占主渲染节奏。

## v1.4.1（2026-12-20 构建）
- **ONS 扩展包**：新增 `ons` 平台（`Games/ONS/`，支持已解压目录与 GBK 文件名 zip）和 `onsyuri` 核心（OnscripterYuri libretro，路径直通加载，不把大游戏读入内存）；新增 ONS 游戏扫描、安装配置 `linkSlot/Config/ons-games.json`、zip 首次启动安装进度页（检查/解压/校验/提交、可长按 B 取消、A 重试）、失败回滚与中断清理、详情页按 Y 切换脚本编码 GBK/UTF-8/SHIFTJIS、书架按 X 删除已解压文件并保留 zip 以便重装；ONS 不写 `Saves/`/`States/`，不支持即时存档、联机、金手指和成就；掌机新增书形卡带美术与 ONS 书架，主机模式新增 ONS 页签、专属详情页（开始游戏/安装并开始）及安装进度展示；`packs/ons/` 提供扩展包清单模板与打包说明（核心 `.so` 与 `.lsp` 由发布流程生成）。LinkPlay 协议表追加 ONS 平台与 onsyuri 核心编号（仅占位，ONS 不参与联机）。
- **arqGBA 升级**：GBA 第三核心由 armGBA 升级为 arqGBA v2.5（核心 id `arqgba`，库文件 `arq_gba_libretro.so`，核心选项前缀 `arq_gba_*`，netpacket 协议 `arqGBA link 3`）；扩展包 `linkslot-pack-arqgba-v2.5.0.lsp` 使用上游官方 aarch64 预编译核心；核心选择器丝印与切换素材更新为 `arqGBA`；旧 `selected_core.txt` 中的 `armgba` 自动迁移为 `arqgba`，旧 armGBA 扩展包需卸载后安装新包，`.sav` 存档兼容、旧即时存档不保证兼容。
- **TV 主机模式（linkDock 并入 linkslot）**：linkDock 的 TV 主机模式合并进单一 `linkslot` 二进制（`linkslot --host`），可在主机桌面直接启动游戏并保持桌面；手柄 Start 切换到核心选择、X 打开游戏搜索；货架封面优先使用 `BoxFronts` 盒绘；新增 M 菜单与 GPU 焦点滑动货架切换、原生 720p 游戏内快捷菜单、TV 风格进出游戏过渡与网格换页进度过渡；支持 FC / Arcade / NeoGeo 并跟随配置的 CPU 档位（桌面 Performance、游戏内 Max）；HDMI 交换锁定 vblank 减少撕裂，新增可选原生 1080p 输出（带 fb0 内存限制保护），顶栏显示实际 720p 渲染分辨率；新增 TV 游戏详情页；主机音频路由到 HDMI；退出主机模式可直接回到掌机 linkSlot。
- **主机桌面细节**：首个进入主页后自动开启一次蓝牙；保留真实手柄名称；手柄映射设置保持打开不被关闭；桌面可直接选择启动模式；游戏内菜单改用手持端同款菜单的原生风格渲染。
- **联机（LinkPlay）**：新增 `linkplay` / `linkplay-bridge` crate（V1 协议、锁步引擎、CoreHost、JSON-lines 桥），把房间/4P/2P 联机会话状态机与传输迁移到独立库；修复核心不匹配分类与满房拒绝、等待握手期间保持主机监听、握手提示、PC 联机测试中的 MD 失步误报 / gpSP 切换 / netpacket 可观测性等问题；新增 Windows 4P 自动化测试脚本与 PC 联机综合测试报告。
- **Web / 设置**：升级包大小上限提升到 512 MiB 并改为流式校验；关于页显示运行中的 BaseOS 版本；新增「声音」设置页（BGM 上传与实时控制）；新增自动网络时间同步开关；掌机快捷菜单设置页按每页六行重新分组。
- **主机模式 FPS 叠加**：Web「设置 → 主机模式」新增「显示主机模式 FPS」开关（默认关闭，保存至 `linkSlot/Config/host.toml`，下次进入主机模式生效）；开启后在主机模式游戏画面右上角以半透明胶囊显示模拟器实际出帧率（每 0.5 秒刷新一次，暂停/快捷菜单/退出时隐藏），关闭时不采样、不创建纹理，不影响掌机模式与 Windows 预览。
- **蓝牙 / 输入 / 设备**：蓝牙静默连接失败重试与配对节流、SMP 电源循环校验并优先显示配对模式提示；断开已连接设备、忘记设备前先确认，忘记手柄时清除其控制器配置；先校验 evdev 节点再对外列出控制器；设备新增开发者模式（调试日志与 Web 文件）；长按 MENU 显示轻量退出状态；移除关于页长按 A 写调试日志的快捷键。
- **合集子文件夹导入**：`GBA / GB / GBC / FC / SFC / MD` 导入合集时支持保留平台目录下的多层子文件夹（`/api/collection/upload/finish` 支持显式 `base` 与 Web 文件夹批量导入的 `relative_path` 推导，`/api/status` 新增 `collection_folders: true` 能力字段；`Arcade / NeoGeo / ONS` 仍拍平到平台根目录）；ROM 与 `metadata.rom` 路径同步落盘到子目录。
- **整合包重复 ROM 补全**：导入游戏包/合集时，如果卡上已有相同 SHA-256 的 ROM（同文件名同目录或不同子目录），跳过重复 ROM 与已有材料，只补全缺失的封面/盒子封面/介绍/视频/攻略/金手指/前盖/成就等（不会覆盖已有文件），并合并元数据的空字段。
- **修复**：伴随程序在后台同步时不再阻塞 UI；掌机/桌面多处布局与静态诊断清理。

## v1.3.15（2026-12-16 构建）
- **核心选择器双芯片切换动画**：GBA / GB / GBC / SFC 的核心选择器在双芯片间距切换核心时播放 900 ms 过渡动画（新增 `core_swap.rs` / `swap_art.rs` 与配套测试）。
- 同步引擎升级到 **LinkSave v0.0.9**：出包脚本与清单要求引擎含 `s3-backend` 特性（缺失仅警告，现有 WebDAV / HTTP 同步不受影响）；新引擎的 `verify` / `history` / `restore` / `conflicts export` 命令与 S3 对象存储仅在引擎侧可用，linkSlot 的 Web 设置与掌机同步选择器暂未接入 S3；普通同步覆盖已有云端版本时新增云端历史快照（首次同步耗时与云端占用会上升，详见 v1.3.14 条目）。

## v1.3.14（2026-12-16 构建）
- **修复「反射」滤镜从菜单消失**：恢复 GBA / GB 的「反射 / Reflective」着色器选项和旧配置兼容；选中后使用 LUCKLUCK 屏幕漏光实现（无遮罩时整圈窗口外发光，有遮罩时按 alpha < 0.5 的透明孔透光），旧版慢响应残影不再存在。带 `x` 的反射遮罩仍可在任意滤镜下自动启用漏光。
- **同步引擎升级到 LinkSave 0.0.9**：CI 与发布流程固定检出 `v0.0.9`，出包脚本增加 `s3-backend` 特性提示，构建/用户文档与清单同步到 LinkSave 0.0.9、linksave-server 0.3.9。新引擎新增 `verify` / `history` / `restore`（含 `--local`）/ `conflicts export` 命令与 S3 兼容对象存储（`s3-backend`）；本版 linkSlot 的 Web 设置页、掌机同步选择器和插件云端目录**尚未接入 S3**，S3 仅引擎侧可用。`protocol: 1`、云端 `layout: 2`、`meta.json` schema 2、HTTP API v1 与现有 WebDAV / LinkSave 服务器配置均不变。
- **普通同步新增云端历史快照（LinkSave 0.0.9 行为，会影响体验）**：内容变化且要覆盖已有云端版本时，引擎先把旧 `meta.json` 和全部旧文件写入 `<unit>/.linksave-history.<时间戳>-<id>/`，逐文件上传、回读校验并写清单，通过后才提交新版本；强制覆盖仍写独立 `.conflict.*` 备份。首次覆盖会增加上传/回读请求并多占一份完整旧版本（直连 WebDAV/S3 不会自动清理，`keep_remote` 也不阻止写入），**H700 首次同步耗时和云端占用会上升，尚未做真机实测**；server 0.3.9 可在 Web“历史与恢复”中固定或清理服务端历史。另：server 0.3.9 默认只监听 `127.0.0.1:8788`，非回环监听未配置认证且未显式允许匿名时会拒绝启动，升级自建服务端请按 README 10.1.1 调整参数。
- 维护：`linksave-server` 文档从 0.3.2 更新到 0.3.9——默认监听改回仅本机、非回环必须认证或显式允许匿名；新增 S3 存储库、跨库同步、历史/恢复、回收站恢复、完整性校验/审计、整库导出/导入；CLI v0.0.9 与最终版 server 0.3.9 的兼容性已用现有契约与 Web 端点测试验证。

## v1.3.13（2026-12-16 构建）
- **反射效果替换为 LUCKLUCK 屏幕漏光**：移除旧版“反射”着色器的慢响应残影、柔化栅格与上下玻璃反光带；GBA / GB 着色器列表不再提供旧“反射”档位，保存过的 `reflective` 配置自动回退到各机种默认着色器。移植自 LUCKLUCK-SLOT（MIT）的屏幕漏光：当前游戏帧经 3×3 模糊后，从画面窗口边缘向外扩散并平方衰减，只画在窗口外且遮罩透明孔内，叠在遮罩美术之上。选中文件名主干末尾带 `x` 的反射遮罩（随卡提供的 `Overlay/*x.png`）自动启用；只读当前帧，无历史拖影，不增加残影状态。保留上游 MIT 署名，见 `licenses/luckluck-slot-glow-NOTICE.txt`。

## v1.3.12（2026-12-16 构建）
- **PCB 丝印改为 LinkSave 标识**：核心选择器里打开的 PCB 底部原先按游戏名蚀刻的标题改为 LinkSave 字标（新 `pcb_mark.rs`）。
- **云存档芯片切换弹窗恢复**：切换云存档芯片时重新弹出前置的选项弹窗（先前被实拍 PCB 改版挤掉）。
- **Web 管理页缓存与升级提示**：管理页静态资源改为带版本的 JS 路径，打破浏览器旧缓存；设备升级后已打开的管理页会提示刷新。
- 维护：关于页金标随 1.3.11 版本号更新。

## v1.3.11（2026-12-16 构建）
- **核心选择器实拍化改版（GBA / GB / GBC / FC / SFC / MD）**：
  - **GBA**：亮翡翠绿实拍 PCB 主卡；打开卡带的外壳按该卡带的塑料色着色，运行时 LED 显示浅绿；扩展板按已安装的副核心（armGBA / gpSP）显示对应布局，只点亮占用的槽位；主核心选中改用 GB/GBC 同款白色括号选框与白色三角指，armGBA 等过长标签自动收窄以免压到白框，核心芯片随移动的 PCB 保持贴合；云存档 QFP 改成放大的同步模块样式，长按云同步围绕实拍 PCB 重做（推镜聚焦芯片、LED 动画：未点亮为磨砂透明、活动时冰蓝、同步完成后转绿），模块皮肤从所选同步插件读取而不再写死在核心里；拍摄同步动画期间隐藏货架标题。
  - **GB**：实拍 PCB 重做并恢复扩展板；云同步也改为实拍 PCB 动画。
  - **GBC**：透明壳实拍风主卡 + 橄榄绿独立扩展板，外壳颜色跟随卡带着色；云同步对齐 GBA 实拍流程；同名 GBA / GBC 卡带各自取自己的卡面，不再串用 PCB。
  - **FC / SFC / MD**：刷新实拍美术与云同步；FC / SFC 打开卡带的内部同样按卡带塑料色着色；SFC / MD 的云同步改用实拍推镜选板（呼吸准星 + 右侧模块标签）与 Y 长按开盖；三者改用 GBC 风格白色括号选框；云存档 QFP 皮肤跨平台同步，选不到对应插件皮肤时回退显示插件名。
- **街机**：NeoGeo 机柜栏改名为「NEOGEO游戏」；换基板时也播放卡带切换音效。
- **输入**：支持 H700 旋转的模拟摇杆轴。
- **文案**：界面上的「mod」统一改为「插件」（`mods/` 目录、`mod.json`、`/api/mods`、i18n key、CLI 子命令保持兼容不变）。
- 另：游戏内菜单精简（移除「十字键防串键」单游戏覆盖行，全局设置与底层功能保留）与同名 GBA/GBC 卡带 PCB 串用修复现已实际编入本版（此前 v1.3.10 条目已补写）。

## v1.3.10（2026-12-15 构建）
- **修复同名 GBA / GBC 卡带串用 PCB**：当 GBA 架与 GBC 架存在同名 ROM（例如《暴力摩托》）时，核心选择器此前按显示名跨机种取卡面，个别 GBC 卡带会拿到 GBA 的横版亮绿 PCB，再叠加 GBC 标签而出现错位重影。现在只取当前架子光标所指的卡带；卡面缓存键、上传就绪判定与异步构建结果都带平台校验，同名 GBA / GBC 各自显示对应实拍 PCB，切换机种时等待自己的卡面。
- **游戏内菜单精简**：移除游戏内 M 菜单里的「十字键防串键」单游戏覆盖行，菜单由九行精简为八行，Wide 面板一页即可显示全部项目；全局「十字键防串键」设置和底层防串键功能保持不变。
- **GBC 核心选择器实拍化**：打开的 GBC 卡带改为透明壳实拍风主卡 + 右侧橄榄绿独立扩展板，保留翡翠绿 PCB、mGBA 与云存档芯片；底部丝印胶囊按当前游戏名实时蚀刻暖白标题，不再显示固定字样。主核心支持 mGBA 摄影标签，切换到 gpSP / armGBA 时重烤中性标签，回到副板的 mGBA 待机芯片也会清掉旧字；未安装的槽位显示干净焊盘。白色圆角选框与三角指示随焦点在 mGBA、gpSP、armGBA 间移动，640×480、720×480、720×720 画幅均居中且叠加层与芯片严格对位。
  - 外壳颜色跟随卡带着色：自定义纯色会同时为打开卡带的前盖、侧边和下边着色，绿色 PCB、金色手指与芯片保持原图；选择 Clear 透明壳时主卡与顶盖仍保持原图的透明灰白质感，不再被默认半透明紫染色。
  - 资源维护：主卡 PNG 无损重编码由约 5.1 MB 降至约 3.45 MB，透明边缘去除白底溢色；下线旧上游 GBC 电路板/内壳位图并更新 GBC 美术许可说明。
- **GBC 云同步动画对齐 GBA**：GBC 在核心选择页按 Y 不再切回旧矢量卡带和悬浮深蓝芯片，而是直接在实拍主卡上把镜头推向右侧 `LS-SYNC 云存档` QFP，薄荷选框呼吸，所选同步模块信息牌从芯片展开到右栏；长按 Y 时实拍透明壳卡带连续开盖，云存档灯的薄荷绿变为带镜头质感的冰蓝往返光带，预览末段渐亮回浅绿，提前松手随合盖淡出。GBA 保持原摄影流程与像素图集；同步选择器/长按分发改按当前选中卡带的真实平台判断，并适配 640×480 与 720×720。
- **GB 摄影风主板与云同步动画**：GB 核心选择器改用重新布线的纵向浅绿摄影 PCB（左上 mGBA、右下云存档，仅保留这两颗核心 QFP，并恢复右侧橄榄绿独立扩展板），暖烟熏厚壳保留，原版灰盖、动态游戏名胶囊、白色选中框与 gpSP / armGBA 待机模块随焦点对位。按 Y 在 GB 主板上把镜头推向新的右下 `LS-SYNC 云存档` QFP，薄荷呼吸选框锁定芯片、所选同步模块牌从芯片展开到右栏；长按 Y 时暖烟熏摄影卡带连续开盖，照片中烘焙的云存档灯切换为冰蓝往返光带并在预览末段渐亮回薄荷绿，提前松手随合盖淡出，适配 640×480、720×480 与 720×720。
- **切换卡带音效**：新增三个内置程序化卡带切换音——轻咔（`cart_tick`）、轻扫（`cart_slide`）、复古轻点（`cart_blip`）。在卡带架上把选中移到另一张卡时响一声（左右移动、长按连移、字母跳转、传输房间的卡带架都会触发）；单卡架子不响，切机种栏不响。
  - 掌机端「设置 → 主界面 → 切换卡带音效」循环选择 轻咔 → 轻扫 → 复古轻点 → 关闭，切换即时试听并持久化到 `switch_sfx.json` 的 `cart_sfx`。
  - 卡带切换音独立于平台切换的总开关/方案，共用平台切换音效的音量。
  - Web「设置 → 通用 → 平台切换音效」新增「切换卡带音效」选择器与试听按钮。

## v1.3.9（2026-12-15 构建）
- **安装包大小上限 128 MiB**：升级包 zip 的硬上限从 32 MiB 提升到 128 MiB（`upgrade.rs` 的 `MAX_ZIP_BYTES`），v1.3.8 包已占 31.90 MiB，避免后续版本稍加资源就被拒装；解压总上限（128 MiB）、单文件 64 MiB 与条目数 512 不变。
- **核心选择器收尾**：GBC 新增共享副核心板；GBC / MD 打开卡带的前盖与内部与原外壳配色匹配，MD 的开盖动画改为分离的着色前盖；打开 PCB 的外壳按该卡带的自定义塑料色着色；GBA / GB 的 PCB 开启动画改为不透明、连续，GB 卡片与前盖收紧、扩展板布局更紧凑。

## v1.3.8（2026-12-15 构建）
- **反射着色器**：GBA 与 GB / GBC（含共用画面效果档位的机种）着色器列表新增「反射 / Reflective」。它在 GPU 上以源分辨率双缓冲累加上一帧，模拟反射式 LCD 由暗转亮较慢、由亮转暗较快的残影；随后做轻微柔化、细像素栅格，并在画面顶部和底部各叠一条柔和玻璃反光带。可在游戏内菜单或快捷菜单的着色器行切换，选择写入原有 `shader_gba` / `shader_gb` 配置，旧存档完全兼容；切换效果、换机种或熄屏时重置历史帧。
- **核心选择器扩展**：GBA 改为「单主核心 PCB + 独立扩展板」的选择器，打开 PCB 时外壳保持原来的烟石墨色；GB 换成 v5 打开卡带样式的核心选择器，沿用 GBA 的选中样式；新增 GBC / FC / MD / SFC 的核心选择器电路板。
- 维护：README 与许可证随新资源同步。

## v1.3.7（2026-12-14 构建）
- **货架背景音乐（BGM）播放器**：卡根 `BGM/` 目录支持 WAV / OGG / MP3，纯 Rust 后台解码并线性重采样为 48 kHz 立体声；进游戏插卡 150 ms 淡出、退回货架待拔卡音播完 500 ms 淡入；Fast-Resume 直进游戏不启动，空目录零耗电。**设置 → 货架 → 背景音乐** 提供开关、播放模式（文件夹循环 / 单曲循环 / 随机播放）、背景音量（跟随系统或 1–10 独立音量）以及「切换曲目」（曲名跑马灯、左右切歌、按 A 打开完整曲目列表）。
- **BGM 律动呼吸灯**：Web LED 设置 → 场景规则 → 高级新增 关闭 / 绿灯呼吸 / 红灯呼吸 / 红绿交替呼吸；按 BGM 低频鼓点包络由 `slot-led-bgm` 线程通过 H700 `/dev/mem` GPIO 以 100 Hz、2.2 伽马软件 PWM 驱动，低电量告警、进游戏、休眠自动让位（充电橙灯不受影响）。
- **十字键软件防串键**：新增全局默认（**设置 → 按键与控制器 → 十字键防串键**，默认关闭）与游戏内 M 菜单的单游戏独立覆盖（`linkSlot/Config/dpad_guard.txt`，实时生效），提供五档：关闭 / 去抖·轻 25 ms / 去抖·强 45 ms / 4向·先按 / 4向·后按。
- **盒子封面（仅 Web 游戏详情展示）**：新增 1:1 方形盒子封面 `BoxFronts/<机种>/<游戏名>.png`，与卡带封面、卡带前盖互不影响；上传自动居中裁成 512×512 PNG，导出游戏包与平台合集包会携带并在导入时恢复，重命名 ROM 时跟随移动。
- **蓝牙**：Switch Pro 手柄配对/连接后四颗玩家灯常亮，不再停留在搜索闪烁状态。
- **修复**：
  - Wi-Fi 中文名称：解码 `wpa_cli` 控制接口输出的 `\xHH` 转义，扫描列表、已连接状态与 Web 网络列表显示真实中文；从列表选择后按真实 UTF-8 名称校验长度（≤ 32 字节）并写入配置，可正常连接。
  - H700 实时律动呼吸灯代码按 Unix 平台条件编译，消除 Windows 静态检查中的未使用导入/死代码告警；同步更新快捷菜单与游戏内菜单的过期测试，并按运行时目录重新生成卡目录骨架（补 `BoxFronts/` 与 `Screenshots/`）。

## v1.3.6（2026-12-14 构建）
- **展柜壁纸编进二进制**：默认机柜壁纸改为 `include_bytes` 编进 `slot-ui`，启动时按当前画布现排——墙板格栅保比例、墙面与板面分别拉伸到板沿，720×480 与 640×480 逐像素不变，720×720 / 4:3 高画布不再靠 cover 裁切；板沿与卡带脚线共用 `shelf::cart_line(CART_H)+17`；Fast-Resume 预烘焙路径与 `upload_wallpaper` 都补了内置图回退，旧卡上残留的 `default-cabinet.png` 会被跳过，`card/Wallpapers` 目录仍留给用户放自定义图。
- **Fast-Resume 直接进游戏后 HUD 恢复**：开机直接进游戏时 UI 贴图原本推迟到「打开菜单」才补，导致 toast（存/读档、着色器）和音量/亮度条完全不显示；现在这些贴图在快速恢复路径上正常上传并绘制。
- **蓝牙扫描更稳**：扫描结果噪声较大时，晚到的控制器不再被丢弃。
- **修复**：`SELECT+X` 截图补进出厂和弦表；长按 B 的简介页沿用货架底图。

## v1.3.5（2026-12-14 构建）
- **整屏截图 + Web 截图页**：「SELECT + X」截下合成后的整屏（遮罩、边框、护眼增益都在），在 `end_frame` 之后、`swap` 之前读默认帧缓冲，编码与写卡交给独立的 `slot-shot` 线程；卡上新增公共目录 `Screenshots/<机种>/<游戏>/<时间戳>.png`，半尺寸缩略图写进 `linkSlot/Metadata/shots`；Web 新增「截图」tab（按游戏分组、大图翻页、下载、删除），接口 `/api/shots`、`/api/shots/file`、`/api/shots/thumb`、`/api/shots/delete`；快捷键表、改键页与游戏内帮助各加一行。
- **内置模拟摇杆节点**：RG34XXSP / RG CubeXX 等机型会把内置摇杆暴露成独立 evdev 节点（只有 `ABS_X/Y` 或 `ABS_RX/RY`、没有面键位），现在会自动识别并打开该节点，同时排除触摸屏与体感传感器。
- **快捷键一览实时生成**：一览页按当前实际绑定生成（主界面 4 项、电源菜单修复项、FC 独立行、截图、街机、静音等），并整体校正中英文说明。
- 修复：手柄映射页标题里的控制器名过长、与「手柄」标题重叠的问题。

## v1.3.4（2026-12-14 构建）
- **Fast-Resume 极速启动（H700）**：把不依赖 `/dev/fb0` 与 OpenGL 的平台初始化、前端/Session 初始化与输入设备打开，全部提前到等待 `fb0` 与开机动画之前并行完成；开机动画期间预渲染 CPU 启动贴图、预启动核心与 ROM 加载；Fast-Resume 的第一个换场等到游戏帧再切并提前把 CPU 拉到高性能档；Fast-Resume 跳过整库扫描（带安全回退）。实测数据与逐项细节见 `CHANGELOG-WATER-H700.md` 的 2026-12-13 条目。
- 维护：`app.rs` 恢复 CRLF 行尾，`!28` 合并 dev-water-h700 分支。

## v1.3.3（2026-12-13 构建）
- **LED 场景控制（BaseOS）**：新增 BaseOS 多 LED 场景控制器——标准 / 高级两种规则视图、自定义优先级与场景、默认关闭、时间以毫秒计；Web 设置页提供预览、模式切换、规则列表、计划表与场景编辑，LED 卡片合并了预览与计划，卡片高度按原有版面平衡；设备端没有 `baseos-led` 时控件置灰并提示先升级底包，所有 LED 写操作统一走 `apiWrite`。
- **手柄输入重构**：控制器映射按物理设备隔离，并新增 P1–P4 玩家槽；支持把真实模拟摇杆按内核中心归一化后送给四个 libretro 端口；内置手柄固定占用 P1，非 gamepad 的遥控设备（如蓝牙遥控器）不再被当成手柄；设置里的控制器管理归入「按键与控制器」。
- **默认街机壁纸**：内置默认机柜壁纸，无需自备图片。
- 维护：linksave 引擎 pin 升到 0.0.8；Web 静态资源固定 LF 行尾。

## v1.3.2（2026-12-13 构建）
- **蓝牙支持**：新增「网络 → 蓝牙」页与状态栏蓝牙图标，可搜索 / 配对蓝牙耳机与手柄；A2DP 音频改用 ALSA 控制句柄播放并在失败时自动恢复，扬声器 / 耳机 / 蓝牙分别记忆音量；标准 HID 手柄支持热插拔扫描并配独立按键映射。设备端新增 `slot-bt.sh` 与卡内测试脚本。
- **卡带外壳改回经典造型，66SLOT 改为按游戏可选**：1.3.1 把全部卡带换成了 66SLOT 造型；现在经典外壳重新作为默认，Web 游戏详情可为任意机种选 66SLOT（含新增的 SNES 造型），两套美术各自使用实测标签窗口，正反面与 PCB 仍按物理模型匹配。
- **Web 前盖列表**：卡带前盖列表显示只读的「默认外壳」项，并可一键切回默认外壳。
- **mod 同步运行修复**：mod 子命令放到最前面执行，子进程输出镜像到卡上的日志，排查 mod 失败更方便。
- **同步引擎升级到 LinkSave 0.0.8**：`remote batch` 的 `list` 现在允许空路径直接列 `remote_root`，为成就 / 游戏时长 / Mod 的云端根目录探测补齐底层能力；协议、配置与云端格式不变，CI 与发布流程固定到 `v0.0.8`。
- 其他：游戏内菜单补上书架时钟与电量，版式保持 LF 行尾。

## v1.3.1（2026-12-13 构建）
- **66SLOT 卡带外壳**：卡带换成带内凹斜边的 66SLOT 卡壳，新增 SFC / SNES 模型手动切换，并补上 720×480 的 SFC 遮罩；修掉 66SLOT 卡带的暗边光晕与机种底色描边，全幅自定义前盖叠在底壳上时也能正确裁掉底壳透明像素。
- **货架壁纸视差**：壁纸支持随焦点移动的轻微横向视差，Web 设置新增「视差」与「固定中心聚光」开关并实时生效；原来的条纹暗角改成平滑 2D 纹理，不再出现横向色带。
- **Web 文件管理批量操作**：文件页支持多选与顶部批量操作栏，mod SDK 新增 `fronts.delete` 桥接。
- **linksave-ext 调用修复**：全局参数 `ENGINE_GLOBAL_ARGS` 放到子命令之后且不再重复追加，mod 子命令不会被拼坏。
- 维护：`sync_job.rs` / `linksave-ext` 客户端回到 `origin/test` 状态，`app.rs` 恢复 CRLF 行尾。

## v1.3.0（2026-12-12 构建）
- **首次插卡深度提速（H700）**：消除第一次插卡时的 SD 卡 I/O 竞争——没有成就定义时不再对整 ROM 算 SHA-256，插卡期间延迟 UI 贴图上传、核心 `.so` 预热；`remember_shelf` / `remember_played` 改走 `persist_soon` 异步落盘，不再在主线程 `syncfs` 停顿；插卡主线（`insert → load rom`）实测由 **`1,456 ms` 降到 `44–48 ms`**（明细见 `CHANGELOG-WATER-H700.md`）。
- **货架停留防抖 ROM 页缓存预热**：新增 `rom_warm.rs`，货架焦点在同一张卡带静止 500 ms 后，用低优先级线程按 256 KB 分块顺序预读 ROM；开机与插卡瞬间临时升频，避免预览卡顿。
- **GBA BIOS 开启动画与设置**：新增 GBA BIOS 开机动画（需配套 `BaseOS-MultiFrontend` 底包），设备端可切换；淡出结束帧改为自动检测（不再固定 166 帧截断），视频与音频分界交接，开启时把 U-Boot 静态开机图切成纯黑以贴合真机由黑到亮的观感。
- **街机界面流畅度**：街机封面网格、CRT 预览大图、页面文字与 X 筛选弹窗底图加入 LRU 纹理缓存，街机界面改用 Balanced CPU 档，翻页与筛选不再反复重传纹理。
- **按键页可按机种设置 X/Y 连发**：「按键」页新增按机种的 X/Y 连发开关，SFC / MD 这类 X/Y 是正式按键的机器不再被全局连发设置一并吃掉。
- **其他修复**：`dist-windows.ps1` 补 UTF-8 BOM 以在 PowerShell 5.1 下解析；Fast-Resume 关机时开机图按 `fast_resume_only=1` 切黑；修正 `mgba_color_correction` 取值。
- **长按 Y 的同步与 mod 日志落盘**：云同步和手动 mod 的子进程输出（mod 的 `[mods:<id>/<action>]` 轨迹、结束时的 `result=… error=… detail=…` 摘要）现在写回 `Logs/linkSlot.log`。mods 运行时迁到 `linksave-ext` 后只往 stderr 写，此前导出的日志包只能看出「按过长按 Y」，看不出失败原因；现在失败的那一行就在日志里。
- **修复：云同步后的游戏时长 / 成就合并没有跑（回归）**：12-09 的 `1ea58bc` 给 `linksave-ext` 调引擎的参数换成「全局参数在前」，而 LinkSave 把 `argv[1]` 当子命令，于是每次 `resolve` / `remote batch` / `config show` 都以 `未知命令 "--profile"` 失败——`post-sync` 的游玩时长合并与成就同步、Web 的 mod「连接测试」、以及用 `webdav.*` 的 mod（SaveDeck 电池桥）全部静默失效，设备上完全看不出来。现在全局参数跟在子命令后面（和前端 `SyncRequest::argv` 一致），并把 `post-sync` 的 stderr 与退出码写进 `Logs/linkSlot.log`。
- **修复：长按 Y 的手动 mod 从来没跑起来（回归）**：前端拼同步命令时不分模式地追加 `--profile linkslot --data-dir linkSlot`，而 `mods run` / `mods boot` 由 `linksave-ext` 执行，它没有 `--data-dir`，于是每次都在解析参数时以 `未知参数 "--data-dir"`（config，退出码 3）结束，脚本一行都没跑——GBAStation / SaveDeck 的长按 Y 同步失败都是这个。现在只有云同步走带引擎全局参数的 `engine_command`，mods 仍走同一个 `linkslot.sh` 包装但不带这些参数。
- **GBAStation 电池同步的失败横幅不再带 traceback**：mod 的 HTTP 调用失败时只保留 `[net] 无法连接 192.168.1.23:8080（…）` 这类原因，不再把 `runtime error: … stack traceback: …` 整段塞进卡带界面的结果横幅。

## v1.2.17（2026-12-12 构建）
- **同步前的 Wi-Fi 预热更可靠**：预热原来只读 `[wifi]` 段，而有些卡是从「已保存网络」连上的、这一段是空的，`linkslot-net.sh` 收到空 SSID 后静默失败，长按 Y 的同步随即离线启动并以 DNS 失败告终。现在没有 `[wifi]` 时会回退到当前生效的已保存网络，并把脚本路径 / SSID / 退出状态写进 `slot.log`，预热是否真的跑过可以直接从设备日志确认。

## v1.2.16（2026-12-12 构建）
- **本版内容**：在 v1.2.15 的基础上，补入 12 月 11 日之后合并进 `test` 的改动——Web 遮罩预览按全屏画面计算（含 GB/GBC 在 720×480 上）、Web 设置新增「开机自动连接 WiFi」开关、长按 Y 同步前重新拉起卡上保存的 WiFi、Fast-Resume 补齐延迟贴图（PC 宿主同样补齐）、街机服务模式「未保存改动」弹窗支持上下键、FC 精灵上限开关挪到「游戏平台设置 → FC」，以及 H700 冷启动优化（明细见下方 v1.2.15 条目与 `CHANGELOG-WATER-H700.md`）。
- 版本号递增到 v1.2.16，已装 v1.2.15 的设备可正常升级。

## v1.2.15（2026-12-11 构建）

- **街机货架与 X 筛选弹窗流畅度优化**：为街机封面网格（LRU 48 张）、CRT 封面大图（LRU 24 张）、街机页文字贴图（LRU 96 张）和筛选弹窗底图增加缓存，避免每次移动光标或翻页反复销毁重烘整页贴图与重复解码 PNG；同时街机界面期间 CPU 调频上限自动提升至 `Balanced`（`600~1008 MHz`），其余主界面维持 `Eco` 省电。
- **GBA BIOS 开机动画与 Web 设置管理（需配合新版 BaseOS）**：Web 设置页「通用」新增「开机画面」卡片，支持直接在页面上传正版 16 KB `BIOS/gba_bios.bin` 并自由切换「静态 Logo（默认）」或「GBA BIOS 开机动画」；支持勾选「仅在 Fast-Resume 续玩时播放（正常开机仍显示静态 bootlogo）」、选择「带 Nintendo 字样（插卡效果）」/「不带 Nintendo 字样（空槽效果）」、开机音效音量（跟随上次关机前系统音量，或 0–100% 手动固定音量、默认 50%），内置画面滤镜（LCD3x 网格 / 像素网格 / 扫描线）与 GBA 色彩校正开关，以及开机动画实时遮罩（可关闭、跟随当前 GBA 遮罩、复用 `Overlay/GBA/` 现有遮罩或单独上传 PNG 遮罩，按屏幕原生分辨率实时叠加）。启用时通过本机 mGBA 核心离线生成 255 帧（~4.25 s，完整保留叮咚音效自然渐弱尾音）`linkSlot/Metadata/gba_boot.anim` 与 48 kHz `gba_boot.wav`（仓库零版权资源），并将 U-Boot `bootlogo.bmp` 切换为纯黑以贴近 GBA 真机表现，切回静态 Logo 自动恢复；动画结束后直接切换主界面或 Fast-Resume 游戏，不再闪过旧静态 bootlogo；同时修复网络服务器 IP 弹窗遮挡长按电源键菜单的层级问题。
- **长按 Y 同步的 WiFi 预热加固**：`WifiWarmup` 原来只读 `[wifi]` 段，卡上只用「已保存 WiFi」列表（`[wifi]` 为空）时脚本收不到 SSID、静默失败，同步会在断网状态下直接报 DNS 解析失败。现在 `[wifi]` 为空时回退到 active 的已保存网络，并在 `slot.log` 打印预热脚本路径 / SSID / 退出码（`slot: wifi warmup: ...`），下次日志能直接确认预热有没有跑、脚本是否成功。
- **Web 遮罩预览：GB / GBC 在 720×480 上也按画面尺寸算**：上次把预览改成按全屏画面时，GB / GBC 的判定还留着 `!legacy`——Wide 上仍按整帧 240×160 铺满，预览画出来是 720×480 全屏，和实机全屏（上下顶边、左右黑边）对不上。现在 GB / GBC 在所有画幅都按裁剪后的 160×144 铺满高度：720×480 上是 533×480，上下顶边、左右各约 93 黑边。
- **Web 设置：开机自动连接 WiFi 开关**：网络页新增「开机自动连接」——默认关闭；开启后掌机开机进入主界面（书架）时，后台连接卡上保存的 WiFi；如果开机直接恢复上次游戏（Fast-Resume）则不连。设置写在卡上 `config.toml` 的 `[wifi] auto_connect_on_boot`，保存后下次开机生效。
- **长按 Y 同步不再自动连 Wi-Fi（修）**：同步前的 Wi-Fi 预热（`linkslot-net.sh up`，连卡上保存的网络）在 `sync_warmup` 的创建代码丢失后一直没跑过——长按 Y 直接启动同步 CLI，Wi-Fi 没连的卡会直接同步失败。现在长按 Y 会先让卡把 Wi-Fi 拉起来，预热结束后才启动同步（两个脚本不会抢 wpa_supplicant）；没有 Wi-Fi 脚本的卡和 PC 宿主仍按原行为直接同步。
- **Fast-Resume 启动后长按 Y 的同步动画空白（修）**：开机检测到有正在运行的卡带、走 Fast-Resume 时，菜单 / 联机 / 收藏页的贴图原来只补了 `upload_boot_faces`，漏了 `upload_deferred_faces`——同步动画（`sync_art`）、传输图例、收藏覆盖和卡带铭牌整场都缺失，长按 Y 的同步过程只剩一块空底色。现在 Fast-Resume 在第 8 帧后把这两批一起补齐；普通启动的路径不变。顺带让 Windows 宿主也在启动时补这批贴图（之前宿主上同步动画这些一直是空的），可以直接用宿主截图核对。
- **街机服务模式的「未保存改动」弹窗：上下键能选了**：弹窗图例写的是「↑↓ 选择」，但代码只认左右键——修改服务门里的开关后按 B 退出，十字键上下没反应。现在上下键（左右键保留）都能移动「保存并关闭 / 放弃 / 取消」。Windows 宿主在 720×480 上截图核对（↓ 到「放弃」、↑ 回到「保存并关闭」）。
- **Web 遮罩预览改成按全屏画面画**：34XX（720×480）上 FC / GB / GBC / SFC / MD 的遮罩编辑器虚线框原来按「默认整数倍」画（例如 FC 是 512×448、四周都留边），而玩家实际按 L1 切全屏后画面是铺满保比（FC 548×480、GB 533×480，上下顶边、左右留黑边），遮罩就对不上。现在预览按全屏（铺满保比）计算；4:3 / 1:1 画幅本来就默认铺满，结果不变。
- **Web 设置：FC 模拟器设置挪到「游戏平台设置 → FC」**：原来在「通用 → 模拟器」卡片里的「去掉每扫描线 8 个精灵的限制（FC / fceumm）」现在挂在平台子 tab 下，只有选中 FC 时才出现（切到别的机种整卡收起）；「通用」里的模拟器卡片只剩 4:3 屏才显示的主机画面比例，比例不适用时整卡隐藏。保存接口和文案不变。
- **开机提速（H700 实机收尾优化）**：修复 `program_cache.rs` 中 `GL_PROGRAM_BINARY_LENGTH_OES` 枚举笔误（`0x87E1 → 0x8741`），让 Mali 着色器二进制缓存真正生效（3/3 命中，`surface → compositor` `146.7 → 13.9 ms`）；将游戏库扫描线程提前至 `EglLibs::load`（`dlopen`）之前并取消 `nice 10`，避开 glibc `_dl_load_lock` ~400 ms 锁等待（`scan` 等待 `398.6 → ~113 ms`）；壁纸选图改用无 `syncfs` 原子写（`wallpaper picked` `1.4–2.1 s → 2–3 ms`）；成就统计未变更时不写盘、首帧跳过 `achievement_init`，并将 `Eco` 降频、`slot-bootlogo`、`slot-logsync` 延后至 `first ui frame` 上屏之后；`launch.sh` 改为顺序 `dd` 预读二进制；`trace_boot()` 去掉启动期 `f.sync_all()` 消除 `platform` 阶段偶发 491 ms 抖动；`library_signature()` 去掉 `Games/` 逐文件冷 `lstat()`（`CACHE_VERSION = 2`）大幅缩短缓存命中校验耗时。RG34XX（642 款游戏）实测应用内 `first ui frame` 由 `2,214 ms` 降至 **`1,138 ms`**，整机干净冷启动由 `5.93 s` 降至 **`4.28 s`**（详见 `CHANGELOG-WATER-H700.md` 累积日志）。
- **关于页贡献者名单新增 @QQ 林中一滴水**：感谢页的贡献者名单在 @Bilibili 仲冬临沧的十一月、@bilibili CrazySix 之后加入 @QQ 林中一滴水，贡献者一栏的标题也从「感谢」改为「代码贡献」（英文 Code contributions），下方测试人员与页脚顺延，布局不变形。
- **修复：开机后打开卡带 PCB 偶发全黑**：全字体在首帧后后台装好时会重建带文字的贴图。PCB 的板/壳贴图带有游戏名刻字，字体切换时它们的旧纹理被删除，但前端的面缓存键（`core_asked` / `core_built`）没有重置，`sync_core_picker` 以为已经上传过而跳过重建，PCB 就一直用一个已删除的纹理（黑）。现在保留旧纹理、只清缓存键，字体重建完成后原地更新这两张贴图，不会再黑。
- **长按电源键菜单默认选中「关机」**：长按电源键打开菜单时，光标原来停在第一行「重启」；现在默认停在「关机」，「重启」在它上面一格（按上键即到）。「关机 / 重启 / 修复」的排列和行为不变，测试同步更新。
- **34XX 上 GB「全屏」改成上下到底、保持比例**：720×480 上 GB / GBC 的全屏模式（L1）原来把 160×144 的画面拉成 3:2 全屏（横向明显变形）；现在按 10:9 铺满高度（宽约 533、左右留黑边），默认的整数倍模式、GBA 与 4:3 / 1:1 画幅行为不变。Windows 宿主在 720×480 上截图核对（初始 480×432 居中 → L1 后 533×480 上下到底）。
- **方屏游戏菜单 / 工具面板铺满高度**：游戏菜单、即时存档相册、金手指、快捷键一览、成就等页面沿用 Wide 的固定行高（40 / 34）和 6 行分页，720×720 上 7 行菜单只排到 y≈370，下面一直空到图例。现在方屏的每一行按「标题与页码之间」的可用高度拉伸（行高 34–84，页脚上方给页码留一行），app 一页多给 4 行（游戏菜单 11、成就 9、其它 10）；Wide 和 640×480 的行高、分页保持原值。Windows 宿主逐页截图核对过（游戏菜单 / 存档相册 / 金手指 / 攻略 / 快捷键 × 640×480 / 720×480 / 720×720）。
- **方屏联机界面垂直居中**：720×720 上「无线联机」页（状态条、标题、无线适配器插画、底部图例）原来按 480 高的构图贴在顶部，下方空出约 230px；现在整块按 `tall_offset` 垂直居中，Wide / 640×480 上偏移为 0、逐像素不变。Windows 宿主用 GBA ROM + gpSP 核心在 720×720 截图核对过；代码随 d91b806 一起提交，这里补上更新说明。
- **街机 X 筛选弹窗跟着画布走**：640×480 上弹窗内部仍按 680 宽布局（筛选条宽 632、封面网格第 4 列到 x=664），右侧被裁；720×720 上弹窗钉在 y=12、下方空四分之一屏。现在筛选条/分隔线按卡片宽度收，640 上封面卡从 140 缩到 118（四列仍在卡内），方屏整张弹窗（含封面网格、滚动条）垂直居中；Wide 的数值保持原样。Windows 宿主在 640×480 / 720×720 上截图核对过。
- **方屏 / 640 其他列表页铺满高度（同类排查）**：上一版只修了快捷菜单主页；同类的"固定 Wide 行数"还有几处——WiFi 扫描列表（3 行）、MOD 管理（5 行）、搜索结果（6 行）、成就/面板列表（5 行）在 720×720 上只占上半屏，WiFi / MOD 页的页脚提示和 MOD 错误行还钉在 y=452 / y=402。现在这些列表按画布可用高度取行数（方屏分别 7 / 9 / 10 / 9 行），页脚与错误行贴底；Wide 和 640×480 的排法保持旧值，掌机端的滚动窗口（WiFi / mods / 搜索翻页）改成向 slot-ui 要同一个行数。顺带修了 640×480 上攻略页滚动条出界（x=684 → 604）和联机频段页说明文字悬空。
- **方屏快捷菜单铺满高度**：CubeXX（720×720）上快捷菜单每页最多 6 行，却沿用 Wide 的卡高 52 / 行距 58，六行只占上半屏，图例上方空出一大块。现在方屏的卡高升到 72、行距按「首行贴标题、末行贴图例」算（约 104），六行正好铺到图例上方；720×480 和 640×480 的排法保持原样。
- **旧卡保存同步设置会清空云同步密码（修）**：v1.2.11 起命名同步方式存在 `storages.toml` 侧车，但旧卡上还没有这个文件时，Web「云同步」页面里不改密码、只保存一次，会把密码读成空串再镜像回 `[webdav]`——之后同步和「测试连接」全部报认证失败（HTTP 401），而屏幕上完全看不出密码已经没了。现在第一次保存默认同步方式会继承 `[webdav]` 里已存的密码；「测试连接」在卡上确实没有密码时也会直接提示「请在密码框重新输入应用密码」，不再只丢一句引擎的 401 文案。已受影响的卡需要重新输入一次应用密码保存。
- **640×480 主界面游戏名偏右（修）**：卡带上方的标题带一直沿用 720 布局的宽度 664、固定画在 x=28，640×480 上比屏幕还宽，面内居中的文字落到屏幕中心右侧约 40 px，标题和卡带、下面的「游戏时长」不在一条轴上。现在带宽跟着画布取（720×480 / 720×720 仍是 664，640×480 为 584），绘制时按画布居中；两个 720 画幅的输出逐像素不变。
- **Web 街机 / NeoGeo 遮罩上传**：设置页从 v1.2.6 起就为装了街机平台包的卡列出 ARCADE / NEOGEO 子 tab 和上传入口，但 `/api/masks` 的写接口只认六台内置主机——选图、保存会报「不支持的机种」，入口在、功能不通。现在这两台和六台主机一样能传、能列、能删，写进设备端扫描的 `Overlay/ARCADE`、`Overlay/NEOGEO`；列表里的「已选中」也改读 `slot.state` 的 `arcade_mask` / `neogeo_mask`。没装平台包时返回「未安装街机平台包」，和机种列表同一道门。
- **开机提速（阶段 1）**：GB/GBC 卡带外壳改成首次画到才读 ROM——此前开机给全卡 273 张 GB/GBC 逐张打开读 CGB 字节，实测约 295 ms；菜单/联机/收藏页才用得到的贴图（collection plates、同步/传输图、收藏遮罩）挪到首帧上屏后补齐，约 -250 ms；启动日志恢复 git stamp（改用 `SLOT_GIT_HASH`）；首帧链上新增 `first advance` / `first render` / `deferred faces` 探针。
- **开机提速（阶段 1 补充）**：字形光栅化加缓存（同一字符/字号只算一次，菜单贴图烘焙与首屏 legend 共用）；菜单贴图后台线程在 Linux 上降 nice，把 CPU 让给启动关键路径；合成器新增 `compositor shaders / fbo / game pass / sprites` 分段 mark，首屏贴图新增 `boot faces: hud / legends / backdrop`，用来拆剩下的 359 ms 和 156 ms。
- **开机提速（字体子集，O8 第一步）**：UI 标签字体从完整 Noto Sans SC（7.4 MB / 21,600 字形）换成构建期子集（2.1 MB / 6,929 字形：ASCII + GB2312 + 源码与翻译里出现的字符），H700 上解析约从 1.76 s 降到 0.5 s 量级，二进制也小了 5.4 MB；渲染输出不变（golden 面哈希一致）。完整字体仍留在仓库作为子集源，可用 `python tools/subset_font_ui.py` 重新生成；主题包字体照旧覆盖。超出 GB2312 且不在源码里的生僻字（少数繁体/日文汉字、攻略 TXT 里的罕见字）不再有字形，遇到时重跑子集或装主题字体。
- **开机提速（EGL 装载并行，O5）**：`libEGL`/`libGLESv2`（Mali 用户态库）的 dlopen 在 H700 上要约 0.8 s，现在放后台线程，和主线程的卡目录/配置/主题预热（`root::warm`、`App::prefetch_boot_io`）并行；`App::boot` 里 root/theme 的 SD 读取变成内存命中。装载失败会自动回退到主线程重新加载，不影响启动。
- **开机提速（音频设备后台打开）**：音频 sink 改成 ring 先就绪、ALSA 设备在后台线程打开（H700 上约 1.4 s）。启动链不再 join 音频线程，ALSA 慢也不会拖后首帧；打开完成前（UI 还没上屏）ring 里的写入按原有 0 容量逻辑丢弃。
- **开机提速（O7 着色器缓存）**：Mali 支持 `GL_OES_get_program_binary` 时，首次开机照常编译并把这 7–8 个 program binary 写进 `linkSlot/Metadata/glcache`，之后的开机直接加载，省掉合成器里的大部分着色器编译；缓存 key 含驱动字符串与源码哈希，换固件/改源码自动失效，加载或链接失败自动回退编译。桌面版不启用这项缓存。
- **开机提速（游戏管线延迟编译）**：合成器启动时不再编译游戏画用的 `GAME_FRAG`，改成第一帧游戏画面出现时才编译——书架/开机图启动不再为它付时间；四通道滤镜本来就已经是首次使用才建。首次开游戏会付一次编译（之后由 O7 缓存接管），编译失败只跳过游戏帧、不再拖垮整个合成器。
- **字体分两级加载（不再丢字）**：开机仍只解析内嵌的 2.1 MB 子集（UI 文案 + GB2312）；完整 7.4 MB Noto 字体改为随卡放在 `System/linkSlot/assets/fonts/`，首帧上屏后由后台线程（nice 10）读卡解析，完成后切到完整字体并重建卡带标签、书架标题等文本缓存。启动耗时不变、覆盖回到完整字体；旧卡没有这个文件时保持子集并打一行日志。桌面版（Windows 包）同样在首帧后加载卡内字体，`sdcard\System\linkSlot\assets\fonts` 会带上完整字体。
- **开机提速（dev-012 日志收尾）**：启动器预读改成「先阻塞读加载器要的 ~9 MB（ELF 头 0–4 MB + `.got`/`.data` 尾部 20–25 MB），其余在后台暖」——dev-012 实测应用内首个 UI 帧 **1.262/1.252 s**（已超 1.6–1.75 目标），但那次启动器开工前段只有 0.04 s，预读没抢到加载器前面，exec 花了 1.24 s，内核起算仍是 4.13/4.22 s；阻塞段让加载器先拿到重定位目标，exec 应回到 ~0.25 s。
- **开机提速（dev-008 日志收尾）**：开机 mark 改成**先缓存到内存、到首个 UI 帧一次性落盘**——slot.log 在 SD 卡上，字体/EGL/扫描并发时每条 eprintln 会阻塞 30–150 ms，测量本身在拖慢启动；同时去掉扫描线程的阻塞握手（最多等 250 ms，而扫描首行常被 SD 写卡住），扫描保持 nice 10。dev-008 实测开工前段 564–584 ms 里，握手等待 ~250 ms + mark 的 SD 写阻塞占了大头。
- **开机提速（dev-005 日志收尾）**：扫描的 metadata 刷新加 front manifest 缓存——`linkSlot/Fronts/<平台>/<stem>/index.json` 的「选中 id + manifest stamp + 选中路径」记在 `linkSlot/Metadata/fronts.cache.json`，命中时只做 1–2 次 stat，不再为每台有自定义面板的卡读一遍 JSON；扫描线程降 nice 10，把 CPU 让给首帧链。dev-005 实测握手已把 App 等扫描从 131 ms 降到 4 ms，但扫描和主线程抢 CPU 把 surface/合成器拖慢，净收益为零；这一版把扫描的 CPU 再砍一块。
- **开机提速（dev-004 日志收尾）**：扫描线程启动后主线程先和它握手（最多等 250 ms）再开始 warm/读取。dev-004 实测扫描线程晚了 ~550 ms 才拿到 CPU/SD（和 EGL/字体线程抢），扫描到 1283/1293 ms 才完成，`App::boot` 仍等 ~130 ms；`boot io: theme` 一段约 175–200 ms，是启动读取里最贵的一步。
- **开机提速（dev-003 修正）**：dev-003 把启动读取和扫描串到同一个后台线程，真机实测反而更慢（App 等扫描 131→269 ms，首个 UI 帧 1.78→1.90 s），已回退为并行；扫描线程提前到 `root::warm` 之前启动，读取预热留在主线程与它并行，并新增 `scan thread start` 与 `boot io: theme/state/menus/link` 分段 mark。着色器缓存的 `no binary` 诊断确认 Mali 不提供 program binary（缓存空转）。
- **开机提速（按 dev-001 真机日志收尾）**：首帧后的整批贴图（卡带铭牌、同步/传输图、转移图例、收藏遮罩）改到 nice 10 后台线程构建、主线程只做纹理上传，消除上屏后约 400 ms 的主线程卡顿；`root::warm` 改成每个父目录只列一次目录项、只补缺失目录（不再对 52 个已存在目录逐级 stat，真机上这部分约占 0.7 s）；扫描线程提前到配置预热之前，`App::boot` 不再等扫描；着色器缓存新增 `hit/miss/reject/save` 日志，便于确认二次启动是否真的命中。

## v1.2.14（2026-12-10 构建）

- **启动探针**：把开机过程拆成可读的 mark——EGL 五段（dlopen / eglInitialize / chooseConfig / window surface / make current）、`App::new` 三段（分架 / 建架 / 字段）、`ui faces baked`（菜单贴图烘焙完成，区分于主线程 place 完的 `ui faces`）、`first ui frame`（书架首帧真正上屏），以及扫描缓存命中时的 load / metadata / report 三段耗时。只多几行日志，不改加载与渲染顺序；用于定位开机时间该往哪块优化。

## v1.2.13（2026-12-10 构建）

- **Web 云同步表单**：自签 CA、跳过 TLS 校验、`keep_remote`、清除密码这些低频项收进「高级设置」，默认折叠；该同步方式已经设置过相关值时自动展开，避免隐藏的选项在保存时悄悄生效。
- **Web 云同步删除**：点「删除此项」先弹二次确认（带同步方式名称，并提示保存后生效、当前生效项会自动切换），避免误删。
- **LinkSave 0.0.6：即时存档云端 lane**：卡内找到核心二进制且引擎支持 `state-format` 时，前端自动给 `sync` 加 `--core-build <核心 .so 的 SHA-256 前 12 位>` 走共享 lane（同一核心构建的设备共用一条 lane，核心重建后自动换新 lane）；没有核心文件或旧引擎时回退默认私有 lane（`caller` = profile `linkslot`）。
- **旧云端一次性导入**：0.0.5 及更早的 `state/<核心>/` 是 legacy lane，升级后第一次同步会返回 `state-format` 冲突；设备冲突页新增专门文案「云端即时存档来自旧版本或其它构建，请选择导入方向」，沿用现有多页冲突 UI（默认覆盖本地=导入云端并备份本地）。同一云端的设备请一起升级到本版；旧设备仍写 legacy lane，会和新的 lane 并行、互相看不到。
- **同步引擎升级到 LinkSave 0.0.6**：`version --json` 新增 `state-format`；`schema` / `protocol: 1` / 云端 `layout: 2` / `meta.json` schema 2 不变；Web 端同步冲突提示也会区分 lane 冲突。
- **服务端 0.3.2 文档**：Web 管理页新增按单元删除存档、缩略图预览；服务端默认监听 `0.0.0.0:8788`，未配置认证会警告。
- **测试/CI**：`web_endpoints` 适配新 lane 路径并新增共享 lane 端到端用例（两张卡同核心构建互相拉取）；契约作业的 LinkSave 版本跟随到 `v0.0.6`。

## v1.2.12（2026-12-09 构建）

- **同步引擎升级到 LinkSave 0.0.5**：客户端行为与 0.0.4 一致（`protocol: 1`、`http-backend` 特性不变，配置 / 云端格式 / CLI 参数均无变化），属于版本对齐；0.0.4 的旧卡包仍可连接新服务端。
- **文档**：README 10.1.1 更新为 `linksave-server` 0.3.1——预编译包（x86_64 / aarch64）与飞牛 `.fpk`、服务端自带的 Web 管理页（`http://主机:8788/`，同一 Basic 认证，按游戏删除不可撤销）、SQLite 索引（`-index` / `LINKSAVE_SERVER_INDEX` / `-index off`，默认在程序旁，删了自动重建）；客户端 API 地址仍是 `http://主机:8788/v1`。
- **CI**：契约作业的 LinkSave 版本跟随到 `v0.0.5`。

## v1.2.11（2026-12-09 构建）

- **新增「LinkSave 服务器」同步方式**（LinkSave 0.0.4 的 HTTP 后端）：Web 设置页的同步方式表单新增「类型」选择——WebDAV（默认）或 LinkSave 服务器（自建 `linksave-server`，地址填 API 根 `/v1`，HTTP Basic 认证）。两种类型可以同时保存多个，Web 与掌机端都能切换生效项；掌机的同步方式列表会在行首标出「WebDAV / 服务器」。
- **配置**：`[webdav]` 与 `storages.toml` 的条目都写 `kind`（`webdav` / `http`）；切换生效项时把类型一起镜像回 `[webdav]`，避免旁路工具把 http 地址当 WebDAV 用。
- **测试连接**：HTTP 类型的探针会先建一个临时目录再写/删测试文件（`linksave-server` 的 `PUT` 不会自动建父目录），全新服务器上也能直接测通；Web 与掌机共用同一套探针。
- **缓存**：LinkSave 0.0.4 给缓存加了 `kind` 字段，旧版缓存会被 `cache query` 误报「远端已变化」；Web 端对引擎给出的 `remote_match=false` 用本地缓存复核（缺省 `kind` 视为 `webdav`），升级后不会整页显示「远端已变化」。
- **门槛**：`kind = "http"` 需要 LinkSave ≥ 0.0.4（`http-backend` 特性）；出包脚本会检查并在缺少时提示。
- **文档**：README 10.1 增加类型说明与自建 `linksave-server` 的部署/运行方法；修正命令列表中不存在的 `linksave probe`。

## v1.2.10（2026-12-09 构建）

- **适配 LinkSave 0.0.3**（protocol 1 / 云端 layout 2）。0.0.3 把默认值改成了中性口径（`generic` 布局、`<卡根>/linksave` 私有目录、云端 `app = "linksave"`），本项目所有云同步调用改为显式带上 `--profile linkslot --data-dir linkSlot`：
  - 云同步、扩展（成就/游戏时长/mods 云端读写）、设置页测试连接、同步前 Wi-Fi 预热、`config init` 全部走同一组参数；
  - 老卡首次开机自动给 `config.toml` 的 `[webdav]` 与 `storages.toml` 的每个条目补写 `app = "linkSlot"`，云端 `layout.json` 命名空间保持不变（不再出现「属于其它应用」或新起一套空目录）；
  - `linksave_ext` 直接执行的引擎调用同样补参数。
- **`net` 命令族替换**：LinkSave 0.0.3 删除了 `net status|test|up`。同步前 Wi-Fi 预热与设置页测前联网改由 `linkslot-net.sh up` 负责；「测试连接」改为 `remote batch` 写入探针（引擎没有 `probe` 子命令）；`sh linkslot.sh net ...` 转发给 `linkslot-net.sh`，联机流程不受影响。
- **版本门槛**：卡上仍是 0.0.2 引擎时，同步 / 测试 / 扩展会提示「同步引擎过旧（版本 …）：本版需要 LinkSave ≥ 0.0.3，请重装整包」，而不是抛未知参数。
- **PC 包**：Windows 桌面版改发 `linksave.exe`（`-LinkSaveBin` / `-LinkSaveSrc` 二选一），`run.bat` 设 `LINKSAVE_CLI`；`slot.exe` 单独放在包根，不再有 `linkSlot.exe` CLI。
- **`--rom` 直传**：设备长按 Y 同步 / 冲突重试时，把货架上选中的 ROM 绝对路径交给引擎（`--rom`），不再依赖引擎自己按游戏名在 `Games/<平台>/` 里查找——同名多文件（`.gba` + `.zip`）时不会报「找不到唯一 ROM」。
- **构建脚本编码**：`build/dist-windows.ps1` 保持 UTF-8 BOM —— Windows PowerShell 5.1 没有 BOM 会把中文注释读成乱码、脚本直接解析失败（本次编辑时被剥掉，已在 Windows 实测中发现并恢复）。
- **Web 设置页「维护」卡片**：新增「预览迁移 / 执行迁移」（`linksave migrate`，默认 `--dry-run`，执行前二次确认）与「查看 profile」（`linksave profile show` 只读 JSON）两个排障入口。
- **云存档库视图改读引擎**：`/api/sync` 的缓存列表优先用 `linksave cache query --json`（10 秒缓存），失败/超时/旧引擎自动回退本地 `linkSlot/Config/cache` 解析，不会因为引擎缺失把页面变空。
- **配置模板归前端所有**：不再调用引擎的 `config init` 生成模板（LinkSave 0.0.3 起它写 `active` + `[[storage]]`，与设置页编辑的 `[webdav]` 冲突，引擎会优先 `[[storage]]` 导致保存不生效）；新建配置一律写本页模板。若卡上主配置已含 `[[storage]]`，Web 设置页会明确警告该页无法编辑这些同步方式。
- **日志**：Web 服务日志页同时显示前端 `linkSlot/Logs/linkSlot.log` 与引擎 `linkSlot/Logs/linksave.log`。
- **文档**：README 第 10.6 节按 LinkSave 命令重写；出包脚本会校验引擎 `protocol 1 + profile + data-dir`。

## v1.2.9（2026-12-08 构建）
- **同步引擎正式改名为 `linksave`**：`System/linkSlot/bin/linksave` 是唯一入口（LinkSave 0.0.2）；`linkslot_sync` 不再随包分发。
- **从 v1.2.7 / v1.2.8 升级必须手动重装**：旧版本的 Web 更新器要求包内有 `linkslot_sync` 并检查它输出 `mods=1`，本版无法走它们的 Web 升级通道；请解压覆盖卡根（保留 Games/Saves/States/linkSlot/Config 等个人数据），或使用配套的 card-upgrade 工具。重装后 Web 升级恢复正常（本版更新器只校验 `linksave`）。
- **FAT32 无执行位兼容**：`linksave_ext` 启动 LinkSave、Web 状态页读取版本、mods 能力探测都增加了「直接执行失败 → 经 aarch64 loader 重试」的回退；此前在 noexec 挂载的卡上，post-sync（成就/时长）与需要 LinkSave 的 mods 会启动失败。
- **旧 `crates/linkslot` 已删除**：同步、配置解析、缓存、云端迁移全部由 LinkSave 提供；旧云端（layout 1，`battery.sav`）继续可读写，新云端用 `<game>.sav`，需要统一命名时运行 `linksave migrate`。
- **扩展**：成就、游戏时长与 mods 运行时由 `linksave_ext` 提供；云同步成功后自动执行 `post-sync`（成就/时长合并），失败只告警，不影响存档结果。
- **构建**：`build/dist.sh h700` 需要 `LINKSAVE_BIN` 或 `LINKSAVE_SRC`；不再有 `linkslot_sync`/`LEGACY_SYNC_BIN`；Windows 包说明补了按键映射一节（a98a3ae）。

## v1.2.7（2026-12-08 构建）
- **设置页改成「游戏平台设置」**：原来的「机种背景」是一张平铺六台机种的背景图列表，旁边还有一个自带机种 tab 的遮罩编辑器——同一个机种要在两处各选一次。现在顶部只有一条平台子 tab（GBA / GB / GBC / FC / SFC / MD），选中哪个平台，下面的「机种背景图」和「机种遮罩」就都属于它；遮罩编辑器自己的 tab 条去掉了。子 tab 的来源是 `/api/masks` 的机种列表，**没装街机平台包时 ARCADE / NEOGEO 整条 tab 都不出现**，以后任何机种相关的设置都可以挂进对应的子 tab。
- **「添加游戏」的机种下拉跟着平台包走**：没装街机扩展包时不再列出 ARCADE / NeoGeo（以前会列出来，传了也永远不会被扫描到，白传一份）。对话框每次打开都重新读一次，刚导入平台包不需要刷新页面。
- **两个导入按钮合并成一个「导入linkslot游戏包」**：「导入游戏包」本来就支持多选并自动转批量导入，和「整合包批量导入」只差一个"选文件夹"。现在点这一个按钮先选**文件夹**或**多个 ZIP**：选一个走原来的单包导入（列表下方进度条），选多个/文件夹走批量导入，逐个出结果。
- **存档页新增「上传存档」**：从游戏库里挑一个游戏（机种筛选 + 搜索），选**即时存档**或**电池存档**，再把文件传上去。电池存档写到 `Saves/<平台>/<stem>.sav`；即时存档写到 `States/<平台>/<核心>/<stem>/<时间戳>.state`，核心按这张卡当前选中的核心解析（换过核心的卡带不会写错目录），时间戳取"现在"，所以在掌机的读档列表里是最新一条。目标游戏必须真的在 `Games/<平台>/` 里，带 `../` 的名字会被拒绝。
- **「屏幕遮罩」上传入口移除**：那个整屏遮罩只在"非原生 4:3 面板"上才会加载，v1.2.0 起所有面板都是原生画布，传了也不会显示（接口保留，PC 宿主/手动调用仍可用）。装饰层请用「机种遮罩」。
- **PC 桌面版出包带构建号**：`build/dist-windows.ps1 -Zip` 现在和四开包共用 `dist/pc-build.txt` 计数器，产物名是 `linkslot-<版本>.<三位构建号>-windows.zip`。
## v1.2.6（2026-12-07 构建）
- **640×480 上界面右侧被切掉 80px（修）**：菜单/弹窗那批贴图是在后台线程里构建的，而"当前画布"是线程局部变量，新线程拿到的是默认的 720×480——快捷菜单卡宽被算成 672（正确是 592），右边 80px 直接画到屏幕外。35XXSP 用户看到的系统页数值被切、街机柜信息卡被切都是这个原因（720×720 因为 `row_w()` 刚好相同而幸免）。现在贴图构建时显式带上设备画布。
- **GB 色板对 CGB 卡不再是"按了没反应"**：色板只对纯 DMG 卡生效（CGB 卡按 CGB 模式跑，DMG 调色板无效），以前被静默吞掉。现在 SEL+L2 会提示「这张卡不能用 DMG 色板（CGB 卡或联机中）」，快捷菜单的「GB 色板」行对这类卡显示为灰色、不显示数值；书架/柜台上仍可预先设定。
- **Web 遮罩预览按实机规则画**：以前 Web 端自己写死一张比例表（FC 还写成了 256×240），和实机 4:3 的显示对不上，按虚线调好的遮罩上机就偏。现在虚线矩形由服务端按 `App::picture_*` 同一套判定算（画幅、4:3 / 8:7、720×480 整数倍基线都算进去），FC 在 720×720 上就是 720×540。
- **遮罩支持街机 / NeoGeo**：装了街机平台包时 Web 页多出 ARCADE / NEOGEO 两个标签，设备上「画面 → 遮罩」也多出两行；目录分别是 `Overlay/ARCADE`、`Overlay/NEOGEO`，`slot.state` 追加 `arcade_mask` / `neogeo_mask`（旧卡读作无）。
- **遮罩逐像素微调**：编辑器新增方向按钮与方向键，一次 1 个画布像素（Shift 一次 10 个）——画布像素就是设备像素，省得拖到最后一两点总对不准。
- **Web 移除「屏幕遮罩」上传入口**：那个整屏遮罩只在"非原生 4:3 面板"上才会加载，而 v1.2.0 起所有面板都是原生画布，传了也不会显示。接口保留（PC 宿主/手动调仍可用），装饰层请用「机种遮罩」。
- **验证补强**：街机包 263 个 ROM 逐个过了一遍（121 竖屏 / 142 横屏，方向取自平台 DAT），除 Darius（864×224 装不进柜子画布）外全部只在一根轴留黑；7 种板型 × 5 块画布做成表格护栏，快捷菜单 20 页 × 8 块画布的边界护栏也补上了。
## v1.2.5（2026-12-07 构建）
- **重出包**：把竖屏（TATE）补边裁切修复打进正式包——v1.2.4 的**第一个**包还没有这个修复（1941 这类竖板在 1:1 屏上只占 44% 宽、75% 高），第二个包才补上；本版以 1.2.5 明确区分。
- **街机包验证固化**：`66SLOT 前端街机游戏包` 的 263 个 ROM 逐个过了一遍（121 竖屏 / 142 横屏；方向取自平台 DAT），除 Darius（864×224，板子比画布还宽）外全部只在一根轴留黑。能装进画布的 7 种板型（320×224 / 320×240 / 384×224 / 384×240 / 400×254 / 416×224 / 448×224）做成了「7 板型 × 5 画布」的表格测试，三个比例（3:2 / 4:3 / 1:1）都钉在测试里。
## v1.2.4（2026-12-07 构建）
- **任意同比例分辨率原生适配（C2）**：画布不再只认 720×480 / 640×480 / 720×720 三个精确尺寸，而是按面板宽高比推导（3:2 / 4:3 / 1:1），画布直接等于面板本身——1024×768、800×600、1280×960、1024×1024 这类屏幕也拿到 1:1 像素、零缩放的原生排版。三种比例之外的面板（16:9 等）和比参考尺寸更小的面板（480×320 拆屏窗口）仍走等比缩放。`SLOT_CANVAS` 现在也接受任意 `宽x高`，可在 PC 上预览。
- **锚点表按尺寸推导**：书架地板、卡带脚线、插槽带、提示带不再查三张常数表，改成"顶部固定 + 底部固定距离"的公式，更高的画布自动把书架排开；配方在三个参考尺寸上与历史表逐值相等（有对账测试钉死）。顺带修掉方屏时长牌跑进插槽带的问题。
- **行宽用满画布**：`row_w` / `wide_card_w` 去掉了 672 / 624 的旧上限，1024 宽的面板不再两侧各空 150px。
- **转屏面板先摆正再选画布**：一块 640×480 的转屏面板会报 480×640，以前会被判成未知比例掉进缩放路径，现在按转正后的尺寸选画布。
- **竖屏街机（TATE）裁掉补边**：1941 这类竖板核心交的是 384×224，wrapper 先塞进 512×256 的柜子画布（左右各补 64、上下各补 16），前端再把整幅纹理转成竖屏。以前转过的画面一律整幅直通，补边被当成画面的一部分——1:1 屏上 1941 只占屏幕 44% 宽、75% 高。现在按转向后的坐标把补边裁掉（`source_rect` 的 x/y 与 w/h 互换），再按真实画面 224×384 铺满高度，720×720 上从 315×540 变成 420×720。
- **方案 B：新 3:2 屏也最大化**：720×480 是唯一保留 v1.1.34 整数倍观感的历史基线；同比例但更大的 3:2 面板（960×640 等）现在按新画幅处理——默认铺满保比，GB/GBC/FC/SFC/MD 从"四边留黑"变成"只在一根轴留黑"（`VideoMode::default_for` 与 `picture_fit`/`picture_aspect` 的判定从"看画幅"改成"看是不是 720×480"）。
- **24 场景 PC 复查**：新增 `game_scenarios` 测试，在 3:2 / 4:3 / 1:1 三种新尺寸上跑 8 个机种的游戏画面，用真机同一条链路出 24 张图（`SLOT_RENDER_DIR` 控制落盘）。
- **顺带**：`about` 面金标按 1.2.3 的版本号重新校准；README §2.2 更新为"按比例自动选画幅"。
## v1.2.3（2026-12-07 构建）
- **街机画布加宽到 512×256**：机柜画布原来是固定 384×224，wrapper 会把超过画布尺寸的帧直接切掉——PGM 的三国战记（448×224）右边少 64 列（标题 logo 被切、`CREDITS` 只剩 `CRED`），Irem M92 的 384×240 板子底部少 16 行。现在画布装得下最宽的 448 板子和 240 行的板子，比画布小的板子仍由 wrapper 居中、`App::arcade_source_rect` 按核心上报的真实尺寸裁回黑边；帧仍然溢出时会在 `slot.log` 记一行，下次「画面缺一条」可以直接查日志。
- **3:2 屏街机铺满高度**：720×480 机柜一直沿用历史值 600×450 的画面矩形，四边都留黑（左右各 60px、上下各 15px）。现在和另外两种画幅统一为「能塞进画布的最大 4:3 矩形」：720×480 为 640×480 @ (40,0)，只留左右 40px；开局放大动画的落点也一起改到新矩形。三种画幅的街机矩形都进了边界护栏测试。
## v1.2.2（2026-12-07 构建）
- **GBA 新增「网点」着色器**：按 RetroArch `dot.glsl`（Themaister）的原始参数实现——gamma 2.4、blend 0.65、shine 0.05，不再混回原图；白屏格平均亮度从现有点阵的约 0.53 提到约 0.89，点更粗更亮、明暗对比明显。GBA 序列变为 关闭 / LCD3x / 网格 / 点阵 / 网点 / 四级 LCD，GB 侧不变。
- **参数护栏**：网点权重、bloom 与白屏格亮度固定在 `slot-gfx` 的纯 Rust 参考实现与单测里（`halftone_*`），并断言与旧点阵的差距，避免在跑不了 macOS GL 像素测试的机器上参数漂移；关于页金标随 v1.2.2 版本号重新校准。

## v1.2.1（2026-12-07 构建）
- **街机主界面右栏跟着画布走**：方屏上邻居卡、卡槽卡、筛选滚动条没吃 `tall_offset()`，选中的街机封面被卡槽卡压住、简介错位；现在整栏随画布偏移，Wide / 640 保持原样。
- **街机游戏画面按画布取最大 4:3**：输出矩形原来写死 600×450（720×480 上的开柜落点），640×480 上右侧被裁 20px、720×720 上只占 83% 宽还贴顶。现在 640×480 整屏、720×720 为 720×540（上下各 90）；Wide 720×480 仍保留历史 600×450。
- **FC / SFC / MD 按 CRT 的 4:3 铺满**：新画幅默认"保持比例"模式下，256×224 的源帧改为按 4:3 显示——640×480 整屏、720×720 为 720×540，不再左右各留 45 px；GBA（3:2）与 GB / GBC（10:9）仍按源画面比例最大化。
- **画面黑边护栏**：新增"黑边只允许出现在一条轴上"的测试（GBA/GB/GBC/FC/SFC/MD × 640×480 / 720×720），以及街机主界面卡槽卡坐标、4:3 矩形、画面宽高比判定的单测；关于页金标随 v1.2.1 版本号重新校准。

## v1.2.0（2026-12-06 构建）
- **三种屏幕各用一张原生画布**：前端不再把 720×480 的画面整体缩放/加黑边，而是按面板尺寸选画布——RG34XX 720×480（3:2）、RG35XX+ / RG40XX H·V / RG35XXSP 640×480（4:3）、RG CubeXX 720×720（1:1）。界面元素与字号保持 1:1 像素，4:3 只剩键盘键帽收窄、提示条按宽度收敛等局部重排；方屏把书架地板/插槽带/卡带脚线重锚，键盘、攻略、前盖展示台与街机柜各自吃掉多出来的 240 px。
- **游戏画面按画幅给默认策略**：3:2 保持整数倍（老机型不变）；4:3 / 1:1 默认保持比例铺满（GBA 在 640 上是 640×427，SFC 在方屏上是 720×630），每个游戏仍可切回"原始比例"；GB / GBC 在新画幅上按裁剪后的 160×144 画面算目标矩形，不再被拉变形。
- **屏幕遮罩支持 1:1**：`linkSlot/Bezel/<宽>x<高>.png` 现在接受 4:3 或 1:1，Web 上传校验与提示文案同步放宽；3:2 机型的既有 4:3 遮罩路径保持不变。
- **零回归护栏**：新增 Wide 画幅整屏 face 的逐字节金标（`crates/slot-ui/tests/golden`）与三画幅边界护栏（`canvas_bounds`，键帽、输入行、书架、插槽、HUD、弹窗都在画布内），并给游戏画面的像素表加了按画幅的断言。
- **旧遮罩不再叠在原生画布上**：内置的 640×480 遮罩（RG35XXSP 的整机壳）是按旧版
  640×427 屏幕窗口做的，叠到铺满的 640×480 上会盖住底部 53px。原生画布现在不叠遮罩，
  它仍服务非原生的 4:3 面板；要给新画幅做装饰层，需要按整屏重新出图。
- **截图与验收工具**：桌面宿主新增脚本化输入回放（`SLOT_SCRIPT='tap:Menu@1200;down:A@3000;up:A@3120'`），可以无窗口焦点地自动截取任意界面，`tools/capture-host.ps1` 记录了完整流程；同时补了《屏幕适配 QA 清单》，逐屏列出三种面板上的进入方式与检查点。回放还顺手暴露并修掉了方屏下快捷菜单行不跟随垂直偏移、核心选择器键位图例压住板子这两处布局问题。

## v1.1.35（2026-12-06 构建）
- **修复中文 Wi-Fi 名称**：`wpa_cli status` / `scan_results` 打印 SSID 时会把非 ASCII 字节转义成 `\xHH`，此前直接把它当名字用——中文网络在扫描列表和「已连接」里显示成 `\xe4\xb8\xad…`，下次连接写出的 `wpa.conf` 也对不上刚扫到的网络。现在按 `wpa_supplicant` 的 `printf_decode()` 规则解码（`\\`、`\"`、`\n`、`\r`、`\t`、`\e` 与 1–2 位十六进制），非 UTF-8 字节保持转义原样。
- **测试**：覆盖中文 SSID 的状态 / 扫描解码与各类转义写法，并按原始 UTF-8 字节校验 SSID 32 字节上限（10 个汉字 30 字节通过、11 个 33 字节被拒）。

## v1.1.34（2026-12-06 构建）
- **街机页顶栏改回书架同一条状态栏**：街机页原来有自己的 44 px 页头（2 px 红顶线 + 15 px 标题 + y=44 发丝线），状态条在 `710de0f` 撤掉后，进机台就看不到时间与电量。现在页头让位给 `StatusBar`：横带、字号、间距、右缘 696 与书架完全一致，充电闪电、断网 28%、无电池不占位、1 分钟 / 10 秒刷新也一并继承，街机不再维护另一套。
- **「N 块基板」挪到封面上方**：原来只写在「街机 · N 块基板」的页头里；现在右对齐落在轮播标题行右侧（与底栏同一条 696 边），换筛选 / 换机种时数字跟着变，街机页不再有独立页头。

## v1.1.33（2026-12-05 构建）
- **FC 四人联机：关菜单、结束联机不再连带拔掉整房热点**：房间已经开局后关闭游戏菜单不再取消仍在运行的房间监听（之前会把热点连同所有玩家的联机一起断开，三台机同时冻住），只有还没开局的组队才会被取消；结束联机时先在每条线上同步发出 `ROOM_END`（主机）/ `ROOM_LEAVE`（副机）并等写入 socket，再让无线电下线，告别包不再随发送队列丢失、队友也不用等 TCP keepalive（约 25 秒）才发现掉线。
- **FC 房间心跳与快速判死**：主机与副机每秒互发 ping/pong；主机 5 秒没听到某个座位、副机 6 秒没听到主机就判定掉线/结束房间，不再等约 25 秒的 keepalive。主机结束房间会主动广播 `ROOM_END`，副机立即回到游戏，不再卡在「已连接」。
- **同设备掉线重连免确认**：主机按对端地址（热点下由 MAC 派生、重连不变）记住 2 分钟内刚离开的座位，同一台设备重新加入且有空位时直接进房，不再需要主机按 A 确认；陌生设备仍走确认流程。
- **GBA 双机：慢速快照交接不再被固定 3 秒超时误杀**：mGBA 双机的一对状态约 1 MB，慢速热点下要十几秒；配对等待改为「状态还在推进就继续等，连续 3 秒没有进展才回单机」，另有 30 秒硬上限兜底。状态重发也只在首轮完整发完、且 3 秒没有写出进展时才触发，不会把正在传的快照从第 0 块重启。
- **GBA 联机失败有提示**：握手超时不再静默回到单机，会弹出「联机未完成 / 存档同步超时或对方已断开 · 可继续游戏」并收起残留的联机页面；盲 attach（对端未 announce）的日志补上宽限时间、最后收帧时间、wire 存活时间与当前阶段，方便定位同版本对端为何错过 GAME_START。

## v1.1.32（2026-12-05 构建）
- **修复成就解锁通知不显示图标**：成就通知卡只认 48×48 的徽章，而内置成就资产与 RetroAchievements 徽章一直按 44×44 生成，自 11-26 把卡片徽章从 44 调到 48 后图标被静默丢弃，通知退化成纯文字。现在通知卡接受任意正方形徽章并缩放到卡片尺寸，游戏内 RA 解锁、云端合并成就、内置成就三处统一按同一个常量取图；不是正方形的坏数据仍忽略。注意：RA 徽章仍需成就包提供 `linkSlot/Achievements/badges/<平台>/<sha256>/<成就ID>.png`。

## v1.1.31（2026-12-05 构建）
- **Web 新增「FC 无精灵限制」开关**：设置 → 通用 → 模拟器可打开 fceumm 的 `fceumm_nospritelimit`，去掉每扫描线 8 个精灵的硬件限制，写卡上的 `linkSlot/Config/core-options.txt`，进入游戏时由核心选项下发；默认关闭（与真机一致）。只去掉「每行 8 个」的限制，一帧 64 个精灵的 OAM 上限仍在：依赖闪烁做分层/遮挡的游戏画面可能异常，超过 64 个精灵的场景仍会丢精灵；只对 fceumm 生效（Nestopia 与浏览器游玩页不受影响）。直接改卡上的文件（mod / 读卡器 / adb）时，正在玩的 FC 约一秒内切换。

## v1.1.30（2026-12-04 构建）
- **新增跨版本联机（gpSP 线缆，实验性）**：GBA 的 gpSP 联机不再强制两端使用同一张卡。红宝石 ↔ 蓝宝石这类不同 ROM 的组合，在玩家明确同意后可以尝试联机。默认策略「询问」：第一次遇到新组合由掌机弹窗询问（10 秒无操作 = 取消），联机结束会再问一次结果并写入本机名单；也可在 Web 设置 → 网络 →「跨版本联机」切换「关闭 / 询问 / 自动」并管理名单。该功能只影响 gpSP 线缆，mGBA 与 FC / SFC / MD 仍要求同一张卡。
- **联机状态页显示真实卡名与 netpacket 状态**：gpSP 的双人页不再写死「同一张卡 / 锁步」，显示两端真实卡名，并按数据流显示「联机 · 已连接」/「已连接 · 等待游戏数据」；跨版本会标「跨版本」。
- **Web 新增跨版本联机设置与记录**：设置 → 网络新增策略下拉，以及每次尝试的记录（有/无游戏数据、次数、时间，可允许/禁止/删除）。
- **README 补充跨版本联机说明**：中文手册 8.1 与英文 README 说明适用范围、默认询问行为与「不保证游戏内一定成功」。

## v1.1.29（2026-12-03 构建）
- **修复删除 ROM 后重新添加同内容被误判重复**：删除 ROM 时元数据会保留，但之前重复检测只查数据库、不检查对应文件是否还在，导致已删除的 ROM 仍以“相同内容的 ROM 已存在”阻止重新上传；现在先确认文件真实存在，缺失的旧元数据只记日志、不再拦截上传。
- **延长添加游戏失败提示**：单文件或批量添加失败时，错误 toast 从约 3.2 秒延长到 12 秒；批量失败还会列出具体文件名和失败原因，不再只显示“失败 1 个”。
- **修复街机 4P 房间副机卡在链接页**：副机在 4P 机种上仍按 2P 建立线缆时，会忽略主机发来的 SEAT，主机房间看不到名字/就绪而副机一直等。现在 4P-capable 的街机副机也会先等 SEAT 宽限，收到后自动切到 4P 并打开房间页。
- **修复 KOV2 等大状态街机联机失败**：主机重发 380 KB 级状态时，副机收到新 chunk 0 没清掉上一轮的 complete 标记，可能把半份状态拿去解码并报 `the state was not a single-machine pair`。现在新 transfer 会清 complete；状态重发间隔也从 1.2 秒放宽到 3 秒，避免大状态还在传输就被下一轮覆盖。
- **热点联机支持 3/4 人**：热点主机没有 DHCP，所有副机以前都写死 `10.42.0.2`，第二个副机会与第一个 IP 冲突，表现为只能进 2 个。现在副机按自己 wlan0 MAC 派生唯一的 `10.42.0.x` 地址（仍可用 `AGS_LINK_PEER_IP` 覆盖）。
- **房间重连补齐名字/就绪包**：副机换到新的房间 wire 后，`name`/`ready` 曾经因为上一轮的“已发送”标记而不再发送，主机的座位会一直显示无名、未就绪；现在收到 SEAT 时重置这两个标记，重新发送当前名字和就绪状态。
- **扩展包文件清单说明**：Web 扩展包页现在会说明“卡上已有 BIOS/依赖文件会保留、不列入包拥有的文件”，并在新安装记录里显示具体有多少个 BIOS 采用了卡上已有版本，避免把 5 个拥有文件误认为整个 `.lsp` 只有 5 个文件。
- **街机 4P 房间等待 SEAT 时间加长**：主机接受 socket 后要经过房间启动/SEAT 下发，旧逻辑 350 ms 就放弃并退回双人线缆，导致 KOV 等 4P 机种副机没进房间。4P-capable 机种现在等 3 秒，2P 主机仍会在超时后正常回退。
- **主机退出游戏时清理空房间 listener**：4P 主机退出卡带时，只有仍有 peer 才保留房间 listener；没有座位时直接结束 link，不再在退出游戏后重新 arm 一个空房间。
- **副机干净退出房间立即释放座位**：副机主动结束联机/退出房间时发送 `ROOM_LEAVE`，无论房间是否已开始，主机都立即释放该座位并广播 `SEAT_LOST`；异常断线仍保留宽限，避免网络抖动误踢。
- **状态传输增加校验和**：每个 save-state 传输的最后一块带 FNV-1a 校验和；分块缺失、混入旧传输或被截断时不会把半份状态交给核心，而是保持未 READY，让主机重发完整状态。
- **TCP keepalive**：设备端 socket 启用 TCP keepalive（10 秒空闲、5 秒间隔、3 次探测，约 25 秒发现半开连接），Wi-Fi 对端消失但 socket 未收到 FIN 时，reader 线程会被内核唤醒并走正常断线流程，不再无限挂着一个“看似还连着”的连接。
- **WiFi discovery 带联机模式**：主机的 UDP 发现响应现在带协议版本、`pair/room` 和容量；副机在 TCP 连接前就能知道主机是双人还是 4P 房间，遇到自己无法加入的 4P 房间会直接提示，不再先连上再失败。
- **4P 联机中禁止原位重新开始**：4 人房间重新开始会重建核心并关闭所有房间 wire，其他玩家只会看到突然断线；现在会提示先断开联机。2P 双人线缆原位重启保持可用，不受影响。
- **断线后关闭空联机页**：2P 副机断开且主机已无任何 peer 时，自动关闭“联机管理”/空房间页回到游戏，不再停留在“状态：未联机 / 开始联机”的画面。
- **2P 主机持久房间（第一阶段）**：2P 主机失去最后一个 peer 后不再 5 秒自动结束，而是保留 session/listener，主机可以继续单人游戏；之后再来的副机可重新接入当前游戏状态。4P 开房前 lobby 保持持久，最后一个 peer 离开后房间页不关闭；4P 已开局房间最后一席离开后停止 room runtime、保留 listener，主机继续 solo，房间仍可重新进入。
- **动态房间座位 API**：`RoomHost` 现在支持 `add_seat`/`remove_seat`，新座位会收到 hello、seat、当前帧 state；新 Cable 从主机当前帧开始，为中途加入事务提供底层能力。
- **Emu 中途加座命令**：emulator worker 新增 `RoomAddSeat`，会在房间当前帧序列化核心 state，发送 hello、`ROOM_FRAME`、seat 和 state，并把加入帧返回给 session；尚未接入 host 确认和实际 listener late join。
- **修复 4P 晚加入副机卡在房间页**：房间已经开始时，晚加入的副机先收到 `ROOM_START` 再收到 `SEAT`，座位握手会把 `room_started` 清回 false，并把房间页重新盖在正在运行的游戏上——玩家一直看到「正在等待主机开始…」，自己的按键也被房间页吃掉，看起来像“P4 没加入”。现在晚加入的座位不再重置已开始的房间，共享画面接上后把房间状态标记为已开始、房间页不再回来。
- **修复主机端的晚加入确认页在眼前消失**：PC 窗口有个「画面连续 3 秒不变就重建 compositor」的兜底，静止的游戏菜单或房间页也会被当成渲染卡死；重建出来的新 compositor 不持有前端缓存的纹理，房间页（以及其它缓存页面）从下一帧起就不再绘制——主机看到的只是游戏画面，这时按 A 还会被那个看不见的房间页当成「允许加入」。现在只有「源画面在变、窗口画面不变」才算卡死，静止画面不会再触发重建，确认页会一直留到主机按 A/Y/B 或 15 秒超时。
- **主机退出游戏时清空联机状态**：4P 主机主动退卡后以前会保留 listener（为了「换卡后副机自动回来」），再次插卡打开联机菜单时会直接回到上一局的四人房间页（1/4，按 A 也没法开始），看起来像新一局继承了旧联机。现在主机退出游戏即结束整个联机 session，副机同时收到干净断开，下一局从干净的「未联机 / 开始联机」开始；「换卡保留房间」的旧行为取消。
- **修复晚加入确认页的座位编号**：主机确认框把内部座位号当成页面座位号，晚加入者本来会接到 P4，却显示在 P3 卡片上——盖住已经在 P3 的玩家、P4 反而显示空座位，提示也写成「副机 P3 请求加入」。现在请求落在真正空出来的 P4，加入成功/失败提示同样按 P2~P4 报号；晚加入者在主机确认期间的房间页也不再把自己画成「本机 P2」（它还没有座位），副标题改为「已发送加入申请」。
- **联机名册改为单向广播同步**：4P 房间开始后，名册（谁已连接、设备名）以前只在大厅装配阶段广播，晚加入之后各机状态页就各说各话——后加入者看不到老玩家、老玩家看不到新座位、有人退出其余人也不更新。现在主机在名册变化时通过房间运行时向每个座位**单向**广播一次 `ROSTER`（不等待回复，丢了下一次变化再补），副机收到即刷新状态页；反方向同样单向：晚加入副机的 `NAME` 包由主机房间运行时读出，主机页面显示真实设备名（不再是「副机 P4」），且会随下一次名册广播同步给其他座位；主机自己的名字也会在晚加入时单独发给新座位。主机只在变化时发一个小包，不占帧循环。
- **房间页「准备」重复键帽**：`room_panel.action_ready` 在翻译表里同时写了「准备」和「A 准备」，而操作卡本身已经画了 A 键帽，副机房间页因此显示成「A A 准备」；重复条目已删除。
- **4P 中途加入（主机确认版）**：房间已经开始时，新玩家连接会先显示在主机房间页，主机按 A 允许、B/Y 拒绝（15 秒未回应自动拒绝）；允许后才暂停 room、在当前帧序列化 state，并通过 `RoomAddSeat` 把新座位加入运行中的 RoomHost。新座位从同一帧加载 state 后继续锁步。
- **空房 solo 后重新加入当前游戏**：4P 房间所有副机离开后，主机继续 solo 且 listener 保持；此时新玩家加入会走主机确认，然后直接从主机当前 solo 游戏状态创建房间运行时，不再要求主机先回房间页重新开局。
- **2P 房间页不再卡住**：2P 已连接时房间页会显示对方座位，副机自己的卡片显示“已就绪”，不再显示“未准备”。底部四个操作卡与菜单一致：`A 继续游戏`（红色主操作）、`Y 断开联机 / B 返回游戏 / M 游戏菜单`（奶白纸本按钮、深色字）。
- **单 ROM 也能退出到主界面**：移除“卡带库只有一张卡就拒绝退出”的旧守卫；单卡库退出后会正常回到只有一张卡的书架，不再左右晃动拒绝。
- **修复 4P 晚加入超时后房间变满**：晚加入玩家在主机确认期间会收到 `ROOM_PENDING`，不再 3 秒就放弃；主机拒绝/超时会释放 listener 座位，下一次加入不会误报“房间已满”。
- **PC 四开包支持额外 ROM**：`build\dist-4p-windows.ps1` 新增 `-ExtraRoms`，可把第二张 FC ROM 一起放进 `sdcard\Games\FC`。
- **空 4P 房间可主动关闭**：没有副机的 4P 房间页上按 Y 打开关闭房间确认，A 确认后结束 session；不再只能退出游戏才能释放 listener。
- **中途加入结果提示**：主机在晚加入成功后显示「玩家已加入 / P2 已同步当前游戏」，加入失败显示对应提示；未确认的加入请求 15 秒后自动拒绝。
- **关房时通知等待中的玩家**：主机在晚加入确认框中关房/退出时，等待中的 wire 会收到 `ROOM_REJECT_CLOSED`，新玩家显示「主机已经关闭房间」，而不是只看到 TCP 断开。
- **中途加入拒绝原因**：主机拒绝、15 秒未确认、房间满、正在处理其他请求或已关房时，会向新玩家发送带原因的 `ROOM_REJECT`；新玩家结束等待并显示对应提示，不再只是看到链接断开。
- **中途加入超时只回滚新座位**：晚加入座位如果在 10 秒内没有 armed，主机只移除这个座位并继续原有房间，不再让整个 4P 房间因为一个加入失败而结束。
- **联机模式握手（协议 v3）**：主机在每条新 socket 的第一帧发送 `LINK_MODE{pair|room, capacity}`，副机不再靠 SEAT 超时猜 2P/4P，也不会在 4P 主机前退回双人线缆；副机同时回送 `LINK_JOIN{protocol, four_pad}`，主机在分配座位/建立双人线缆前校验，旧副机、旧主机和 4P 能力不匹配都会明确提示，不再假装成双人联机。
- **重新扫描改为确认流程**：菜单里的「重新扫描」现在先弹确认，并提示「下次启动会使用新缓存的扫描结果」，避免误触后整个库重建、也让人知道什么时候生效。
- **Web 街机游戏显示中文标题**：游戏库里街机的名字不再只是 FBNeo 的 set 名（如 `nbbatman`），中文页面显示机柜中文名表里的短标题、其它语言回退 DAT 标题，卡带机种仍用文件名；标题可被搜索，卡片、概览、批量导入导出列表与详情弹窗都跟着用，列表缓存按语言区分。
- **街机中文名表改由平台包提供**：原来内置在程序里的中文名表改为随街机平台包下发的 `metadata/arcade-titles.zh-CN.json`，标题修正可以与 DAT、FBNeo 核心一起发布；缺失或损坏时只回退 DAT 标题。安装校验、`pack_lsp.py`、打包自检与文档同步更新，metadata 路径查找也拒绝 `installed.json` 里伪造的 pack id。

## v1.1.28（2026-12-03 构建）
- **启动扫描缓存 + 重新扫描**：卡带库的扫描结果现在会缓存，启动时直接复用，不必每次把整张卡走一遍；同时新增「重新扫描」动作，手动加删 ROM 或改封面后可以立刻刷新而不重启。
- **设备端一键导入包**：把 linkSlot 导出的包丢进卡上的 `linkSlot/import`，在掌机上就能一键导入（快速菜单新增入口），不用再开网页。
- **街机联机白名单改为随平台包发布**：白名单不再内置在程序里，改由 `arcade-neogeo` 平台包提供（`arcade-link.json`，含每套的实测信息），平台包版本回到 1.0.0；白名单未安装时街机一律按「此卡不支持联机」处理。每条白名单条目还绑定了实测过的 ROM digest，digest 对不上的板子不会误入联机。
- **白名单增删**：新增 cyborgforce、lightbrj、slapshot 三套；其中 lightbrj 因实测不稳定已被移除。
- **FBNeo PGM 锁步修正**：新增补丁让核心扫描 PGM 的 cycle carry（`build/fbneo-pgm-ncyclesdone-scan.patch`），PGM 基板在存档联机时不再因为漏计周期而失步。
- **关于页**：用 linkSlot 项目仓库链接替换掉原来上游 Slot 的署名区块，去掉 beta 标记；感谢名单里 Bilibili ID 后补了空格。
- **Web 批量导入提示**：注明「导入游戏包」只接受由 linkSlot 自己导出的包，避免把普通 ZIP 当游戏包传进来。
## v1.1.27（2026-12-03 构建）
- **更多街机套支持四人房**：`arcade_link` 里一批原本按 2 / 3 人登记的套已改为 4 人（美国队长 captaven、上尉指挥官 captcomm、阿拉伯格斗 arabfgtj、龙之忍者 bucky、落难小兄妹 esckids、ga2j、特种部队 gijoe，以及雪人兄弟 2 等），这些套的联机页现在会提供四人房选项，不再只给双机配对。
- **X 搜索弹窗可浏览卡带**：X 弹窗除了筛选条件，现在也能直接浏览并定位卡带（弹出列表里翻选即可跳到该板）。
- **插入的卡带与 JAMMA 槽齐平**：卡片落座后与槽口齐平，不再出现轻微错位。
- **机柜主屏的 B 不再误退出**：在机柜主屏按 B 保持在该画面（此前可能被当作退出或弹卡处理）。
- **Web 安装扩展包显示上传进度**：安装平台包时复用同一条进度条，显示真实上传字节并随批次切换标题/文件名；服务端的解压与校验发生在 XHR 到 100% 之后，界面文案也说明了这一点。
## v1.1.26（2026-12-03 构建）
- **服务门重做成 Warm 设置页**：原来是调试风格的文字页（近黑底、五条无标题的条、单列 `key: value`），现在渲成一整张 720×480 的「服务门」页面：页头、五个命名 tab、带真实开关的开关行、状态条、板子 / BIOS / 核心 / DIP 卡片与键帽栏，整体沿用快速菜单的炭黑 + 奶油胶囊 + 红强调。只有可操作行进入焦点链（概览 3 个开关、板子页 1 行关闭、DIP 每个 bit、BIOS / 核心 0 行）；因为门只能从 PCB 架打开，JAMMA 显示为空槽、板子页那行写「关闭服务门」而不是假装取板；确认对话框改为高亮真正的确认项。新增投币 / 退板 / 芯片 / DIP 字形与中英文案，整页按视图缓存。
- **板架改成横向轮播**：机架变成可循环的轮播，并新增 **X 筛选弹窗**（年份 / 厂商 / 类型等条件在弹窗里选），不再把筛选塞在页头 chip 里。
- **轮播选中滑动**：选中态用 160ms 滑动过渡，移动光标时卡片是滑过去而不是瞬移。
- **机柜 marquee 用中文标题**：新增 `arcade_titles` 映射与 `translations/arcade-marquee.zh-CN.json`（208 条），机柜灯箱显示中文名，机台页与信息卡仍保留 DAT 原名。
- **单 ROM 机柜也能回卡带架**：只有一张板时同样能退出机柜返回货架，不再因为「没有下一块板」而卡住。
- **无封面默认封面上不再叠标题**：默认封面自带标题排版，再叠一层机台标题会重影；现在按封面来源决定是否另画标题。
- **载入过程搬进机柜 CRT**：启动街机游戏时，载入画面直接画在机柜的 CRT 玻璃里，加载完成后从 CRT 画面放大过渡到全屏游戏（`slot-gfx` 的管线支持带缩放/裁剪的过渡），不再先黑屏再跳出。
## v1.1.25（2026-12-02 构建）
- **平台包可带街机 BIOS**：平台包现在可以安装 `BIOS/fbneo/**`（BIOS 集合、hiscore/cheat 数据、NVRAM/Flash）；卡上已有的同名文件永远保留、不覆盖，卸载只删包自己装的那些。`build/pack_lsp.py` 新增 `--bios-dir` 把 FBNeo 的 BIOS 目录收进包里，`arcade-neogeo` 模板更新到 1.1.0。
- **街机「重新开始」显示载入条**：机台里重开一局原本是原地重启（phase 停在 Playing），黑屏一段时间等 FBNeo 重新装载；现在机台的重开走与插卡相同的插入管线，显示同一条载入 UI（黑色底、顶部强调条、进度轨与「载入 <板名>」）。重开按 clean 启动、不读存档，并清掉投币数；卡带仍保持原地重启，机台重启失败会显示红字并退回 attract，而不是静默失败。
- **卡带传输只对卡带机种**：可传输机种收敛为白名单 GB / GBC / GBA / FC / SFC / MD。街机 / NeoGeo 没有卡带可传，现在直接提示「这个机种没有卡带可传（街机走联机）」而不是打开空房间；`Transfer::select` 与接收端也会拒绝名单外的机种，旧版本对端推街机板过来同样被拒。
- **街机页脚两种标签**：右端不再是空白——免费机台显示「免费游玩」，投币机台显示「投币游玩」，按 `free_play` 在两套已烘焙的贴图间切换（打开简介框时不画）。
- **服务门新增两个存档开关**：概览页现在是「免费游玩 / 自动加载存档 / 退出保存存档」三个开关，后两个默认关闭（机台冷启动、退出不留档，除非玩家自己打开），三个都存进 `Config/arcade.ini` 的 `[settings]`。同时把 FREE PLAY 的默认值改为关，新卡按次投币。
- **免费/投币不再自相矛盾**：免费机台不再闪 `INSERT COIN`，投币机台也不再显示「免费游玩」徽章——两种模式各只说一件事。
- **退出街机游戏直接回机柜**：以前退出会先播卡带架的弹出动画、停在上次浏览的卡带架近一秒再切回机台，看起来像退错地方；现在先取开店快照直接进机柜，再按 set 名复位光标，卡带机的退出动画不变。
- **Wi-Fi 已保存网络可忘记**：已保存网络行按 X 不再直接跳密码键盘，而是三选一「改密码 / 忘记网络 / 取消」（默认停在改密码，误按 A 不会删网络）；选忘记会从 `Config/link.ini` 移除、刷新列表并在状态行提示「已忘记 <ssid>」。页脚 X 提示改为「管理」。
- **Web**：上传上限提升到 4 GiB、默认 512 MiB（分块导入按 8 MiB 切片，整包可以远超单次请求）；设置页会把「设置值」与「请求体内存上限」分开显示，超限提示报真实数字。页面 Toast 现在会移到最上层对话框内显示，弹窗打开时不再被 dialog 盖住。

## v1.1.24（2026-12-02 构建）

- **GB / GBC 色板快捷键可直接开启**：色板功能默认关闭，之前 SELECT+L2/R2 在 `palette_live=false` 时被静默吞掉，玩家会以为快捷键失效。现在第一次按 SELECT+L2/R2 会打开色板并应用第一个/最后一个调色板，之后继续按即可前后切换；只对 DMG 兼容的 GB/GBC ROM 生效，真正的 GBC-only 游戏仍使用自身调色板。
- **街机服务门中文化**：`SELECTED CORE`、`FREE PLAY`、`SET`、`TITLE`、`SYSTEM`、`BIOS` 的 `Present/Missing`、`DIP n` 等原本直接显示英文的字段改成中文（英文系统仍保留英文），并在概览页补了一行免费游玩说明，玩家能直接看懂免费/扣币规则。
- **开机游戏库缓存**：启动时优先读取 `linkSlot/Metadata/library.cache`，用 Games/Labels 目录树的文件名、大小、mtime 和平台包状态做签名；签名一致就直接用缓存，缓存损坏、文件变化或平台包变化才回退全盘扫描。缓存命中仍重写 `slot-library.log`，并保留全盘扫描作为兜底。
- **系统 → 重新扫描游戏库**：新增一次性标记，不删除缓存；按下后先弹二次确认，明确提示会增加下次开机时间，确认后下次开机强制全盘扫描，成功后清标记并写回新缓存，扫描失败则保留标记和旧缓存。普通开机仍走缓存优先。
- **街机四人房**：FBNeo 对四人对战套会轮询全部四个端口（`det_probe` 报 `polled=0x0f`），所以四人房的门槛从「只限 Famicom」放宽到街机：`arcade_room()` 要求白名单内且 `players >= 4`，联机页随之出现 2 人 / 4 人切换并默认开房间；Four Score 设备仍只属于 Famicom。测试钉住 captcomm（可开房）与 ffightj / dino（不可开房）。
- **NeoGeo 白名单**：135 套 NeoGeo 跑了同一套 host-state 探针——132 套锁步一致（kof2003 与 sonicwi 无法序列化，s1945p 有分歧），其中 102 套是两人以上且横版，进入白名单；NeoGeo 暂时仍不开放联机门槛。`app_probe` 可以无头复现 App 自己开核心的路径，`serialize_size` 为 0 时会明确报出来。
- **大存档状态能完整送到**：状态交接缓冲原来上限 256 KiB，NeoGeo 的 415 KB 状态被截断，副机永远「预热」不成功。现在状态分块带索引、chunk 0 会重启整次传输（重发不会把半个状态粘到完整状态后面），主机在没收到 READY 时重发同一组包；实测 mslug 与 kof98 都能锁步 72 秒、签名一致无失步，街机 ffightj 仍然通过。
- **NeoGeo 选错 BIOS 目录**：FBNeo 会在系统目录里自建 `BIOS/fbneo/{cheats,ips,romdata,samples}`，旧启动逻辑从第二次开机起就挑中这个没有 `neogeo.zip` 的目录，于是无 BIOS 启动、`retro_serialize_size()` 一直为 0，存档与双机状态传输都不可能成功；现在按 BIOS 文件本身所在目录来选。
- **街机界面**：空 CRT 不再用设计稿遗留的霓虹天际线占位，改为机台自己的待机标题卡（深色管面、顶部 2px 强调条、三行标题、system/year 行与扫描线）；OSD 文字位置修正；机位里已插的板子在架上保留卡片（封面 20% 亮度 + 「已插卡」徽章），不再显示成一个洞。
- **服务门光标**：基板页其实打印了 6 行，但 `rows()` 只报 1，光标只能停在第 1 行，且该页任何 A 都被当成「退板」；现在 `rows()` 等于实际打印行数，A 只触发它标注的那一行（概览的 FREE PLAY、基板页的退板），只读页不显示光标。顺带在开关门时清掉 B 长按计时器，半按的 B 不会再把架子直接掀进简介框。
- **街机分类目录启动**：卡带架会递归扫描，但启动路径写死 `Games/<platform>/<stem>.zip`，分类文件夹里的卡能显示却打不开；`rom_path` 现在先走扁平快路径、失败后深度优先搜索。新增 `tools/classify-arcade-roms.ps1`，按联机白名单把街机 ROM 分成 2P / 3P / 4P 并写出清单。
- **联机修复**：四人房若干挂接问题——退回的座位交还监听、副机在主机分配座位期间保持挂接、副机可以等主机开始、第三位副机发现窗口放宽、四人街机默认仍是双机配对、四人列表纠正；NeoGeo 保持两人机。
- **Web 批量操作**：添加游戏对话框支持同一平台多选（逐个上传，进度显示「第 i/N 个」，汇总「已添加 X 个，失败 Y 个」，全部失败时保留对话框可重试）；「导入游戏包」支持多文件，原来的文件夹 / 多 ZIP 入口改名为「整合包批量导入」。

## v1.1.23（2026-12-02 构建）
- **街机双机联机（白名单）**：新增街机联机白名单（CPS1 横版合作类优先）。名单内的板子走与 FC / SFC / MD 相同的电缆路径——两人一卡、共享存档状态；名单外的板子仍提示「此卡不支持」，而且游戏菜单里那一行直接显示「联机（此卡不支持）」，不再点下去才报 toast。名单由两台真实实例通过 TCP 对测得出：18 套实测 ≥1 分钟锁步且状态/视频签名一致；另用 `det_probe` 把 241 套街机横版筛了一遍（206 通过、26 有分歧、7 无法序列化、2 达不到 4× 实时），最终 206 套进名单，其中三套又用真实双实例复测 72 秒无偏差。
- **锁步失步检测**：街机联机时两端每 2 秒互换当前帧的存档状态签名，与对方不一致就记日志并要求双方从新状态重新挂接；只在街机联机探测开启时运行，单人游玩不受影响。
- **主机重挂退避**：没有可用传输时，会话原本每帧都请求重挂——端口被别的实例占用时会以帧率刷日志并反复重试；现在 `ensure_host_waiting` 里做 0.5s 起、逐次翻倍到 8s、最多 5 次，仍失败则显示 HostBusy 页面并说明原因，而不是无限转圈。
- **白名单来源**：街机名单可从平台包与配置 mod 读取，打包时随包带一个「街机白名单」mod。
- **崩溃处理加固**：信号处理器改为 async-signal-safe（不再调用 `dladdr`、不再为格式化分配内存），并安装独立的 alt stack——只在加载核心或分配器里崩溃时，原来的处理器可能死锁或爆栈，反而丢掉了最需要的那行报告；现在只输出信号、故障地址与原始 pc/lr，供离线 addr2line 使用。
- **卡带传输安全**：接收端按资产大小限制每个分块、要求报价总和等于资产总和、提交前重新哈希收到的 ROM；重命名失败会清掉 `.part`；未知平台与无法解析的报价直接回 `REJECT`，未确认的报价一分钟过期。
- **其他健壮性**：图形层容忍 0×0 截图读取、释放半构建的合成器；音频 `close()` 最多等 2 秒（设备在半路拔掉不再拖住退出）；Web 的 gbastation 导入按真实解压字节计量；「缺少核心」提示只在真的记录过核心时才出现。
## v1.1.22（2026-12-01 构建）
- **浅色（纸本）主题下的可读性修复**：上一轮按钮改造留下一批「数值恰好等于暖色值」的字面颜色，暖色下看不出问题，切到浅色就崩——提示栏的键帽与文字是奶油色字面，浅色下整条消失（七个页面与所有对话框都用它）；冲突页整页与卡片都是近黑；传输清单自带一套深色 `PAPER*` 调色板；房间空座与联机状态卡是深色板、状态行是近白字压在象牙底上；快速菜单选中行的标题/数值/光标是深色字面，选中底色一变深就看不见。现在这些全部改走主题 token（`ink()` / `surface()` / `ink_selected()` 与新增的 `ink_selected_dim`）：暖色预设基本逐像素不变（提示栏最多差 7/255，传输清单与快速菜单行完全一致），只有冲突页底色、空座、状态文字有几个色阶变化。
- **GBA 联机也有卡片式状态页**：卡片页原来只对 FC / SFC / MD 这类单机电缆开放，GBA 成对联机退回文字管理页；现在一张卡两个座位同样显示卡片页，带断开确认与副机 B 退出。
- **浅色下的座位标签**：主机 / 本机 chip 用的是固定座位色，浅色预设下不能跟随 `ink()`（否则深字压深底），因此保持调色板的奶油字——暖色下与之前逐像素一致，浅色下也不再出现深底深字。
- **护栏测试**：新增「浅色预设 + 卡片背景下的提示栏键帽必须是主题 ink 且与卡片有真实对比」，防止这类字面颜色再次把整条提示栏吞掉。
- **构建**：PC 四开包的构建号改为在基础版本变化时重置为 001（`dist/pc-build.txt` 记录「版本 + 构建号」）。
## v1.1.21（2026-12-01 构建）
- **修复四开房间的包风暴**：设备名与 ready 标记原来每帧广播一次，座位因此每秒重入上千次；现在只在变化时广播，收到重复的名字/就绪包直接忽略，新座位加入时强制重发一次名单，后来加入的副机不会再看到空名单。
- **副机不再卡在已开始的房间页**：重复的 `SEAT` 包会把 `room_started` 重置，导致主机开始后副机一直停在房间页；现在房间开始后忽略 `SEAT`，名单里也带上每位的 ready 状态。
- **主机与副机的四人硬件一致**：副机开了额外的 Famicom 端口、主机没开，房间第一帧两边状态就分岔；主机现在序列化房间状态前先打开四人端口。
- **房间步进不再跳帧**：主机核心原来带着 frame skip 跑，视频缓冲不刷新，窗口停在第一张画面而副机早就跑远了；现在 frame skip 只在房间外生效（快进追赶用）。
- **主机窗口画面**：每帧直接把位图画到窗口 DC（不再只靠 `WM_PAINT`，避免核心在跑而窗口停在旧画面）；`host_trace` 会记录已呈现位图的哈希，能区分「窗口旧」和「合成旧」；房间内画面连续三秒不变时重建一次合成器并记日志。
- **主机开局后房间页收起**：`sync_room` 原来在开局后每帧又把主机房间页打开，导致游戏内第一次按 A 被房间页吃掉、要按两次；现在开局后不再重开，逐帧探测改为只在 `SLOT_LINK_PROBE=1` 时启用。
- **诊断（调试用）**：新增核心视频签名、状态签名、每帧采样（房间前四秒）、两端首帧按键、视频回调计数与缓冲地址、最后帧几何等探针，供定位四开画面与锁步问题；默认不产生额外开销。
## v1.1.20（2026-12-01 构建）

- **四开诊断包**：每个实例在 `host_trace.log` 每两秒写一行状态（已暂停原因、已发布/已取帧数、房间是否开始、link client id、窗口尺寸），用于定位 PC 端主机窗口停在旧画面的问题。
- 其余与 v1.1.19 相同。

## v1.1.19（2026-12-01 构建）

- **Windows 四开桌面包**：新增自带 FC 卡带、fceumm 核心和一键四开脚本的 Windows 包；脚本把卡根复制成 PC1–PC4 四份并排好 2×2 窗口，用于在同一台 PC 上验证 4 人联机。
- **Windows 画面改由窗口自身绘制**：GL 只负责合成，最终画面通过窗口子类化的 `WM_PAINT` / `WM_PRINT` 从内存位图重绘，不再依赖 GL 交换链是否被桌面合成；窗口被遮挡、失焦或最小化恢复时都会重画当前帧，且不引入任何会抢焦点的子窗口。

- **修复 FC 热点 2 人联机在 SEAT 等待期间被拆线**：1.1.18 的 4 人房间逻辑会在主机刚接到副机、还在等 `SEAT` 的 350 ms 宽限里再次调用 `ensure_host_waiting`；热点模式下这次重开会重新执行 `link host`，把正在使用的 AP/supplicant 重置，副机的 TCP 连接随之断掉，双方都收不到对方的 cable hello（日志里表现为 `host: re-arming the listener` 紧跟在 `waiting for a room SEAT` 后面，随后 `peer's hello never arrived` / `peer went quiet`）。现在 `pending_seat` 还握着一个连接时不再重新 arm，SEAT 超时后直接走 pair 路径。
- **修复 4 人房之后回 2 人联机卡在房间**：副机上一局选过 4 人时，`link_capacity` 会一直保持 Four；如果主机这局创建的是 2 人 pair、不发 `SEAT`，副机虽已 fallback 到 pair，`sync_link` 仍会走 `sync_room`，3 秒后报 `the room never armed` 并退回单机。现在 SEAT 超时 fallback 时把容量同步降回 2 人。
- **联机日志更聚焦**：Wi-Fi 每隔几秒的 `status` / `radio-status` 轮询不再写 `script start` / `script exit` / `status result` / `radio query` 和脚本的重复 status 行；连接、扫描、开关无线电等实际操作仍保留。4 人房间新增容量变化、座位分配/加入、就绪、开始、roster、座位丢失、房间每秒状态（client/capacity/attached/wires/started/remote_start/ready/peers）和 host/joiner runtime 日志；正常的 4P 开业/armed 事件从 `warn` 降为 `debug`，避免与真正异常混在一起。
- **修复 4P 房间页被联机管理页挡住**：主机从「联机管理」创建 4 人房后，旧的 `show_room_panel` 只在 `utility` 为空时打开房间页；联机管理页还开着时，主机看不到四张座位卡，也没有开始按钮。现在房间页会替换联机管理页，并清掉自动弹出的「已连接」菜单/弹窗，主机才能看到准备状态并按 A 开始。
- **修复 4P 副机在等待开始时主机重开卡带后卡在房间**：房间还没真正开始时没有共享电缆，主机重开卡带会直接关掉房间 wire，副机原先不会处理，画面一直停在房间页。现在检测到房间 wire 在开始前被关闭时，副机会结束当前房间页并重新加入主机保留的监听；主机也会把提前断开的座位移除并广播 `SEAT_LOST`。
- **4P 房间等待不再把静音算成音频 underrun**：房间的 `HostStep/ClientStep::Waiting` 是刻意的长时间暂停，但音频输出环仍在被消费，日志会累计出 `audio: … starved` 的大数字。现在等待期间把 ring 标为 idle，不再计入 underrun；对局恢复后正常统计。
- **Wi-Fi 发现端口 7212 绑定增加重试**：主机快速重开或旧 advertiser 线程还没退出时，UDP 7212 可能短暂占用；现在会在 2 秒内重试绑定，避免直接放弃发现端口、让新副机找不到主机。

## v1.1.18（2026-11-30 构建）

- **FC 4 人联机（Four Score）**：4 台掌机先进入同一张 FC 游戏；主机在「创建 / 加入联机」界面用顶部 `2 人 / 4 人` 分段（或按 **X**）切到「4 人」并创建房间，副机加入后自动按主机的 `SEAT` 进入 4 人模式，不再需要每台都按 X。主机创建房间后最多接受 3 台副机（P2–P4），在联机页选「开始游戏（N 人）」后把状态广播给所有座位，四端用同一组四路掩码锁步。主机/副机进入 4 人房间后会打开四张座位卡的房间页（P1–P4，空座/读取中/已就绪/游戏不一致），主机会把已连接座位、设备名和卡带同步给所有副机；主机按 A 开始，开始人数按「已就绪」而不是「已连接」算。主机可选中 P2–P4 按 Y 移除该玩家。副机与主机不同卡时，主机卡会显示「游戏不一致」，副机按 A 跟随主机那张卡。开局后副机掉线有 2 秒宽限：宽限内暂停锁步，超时后只移除该座位，剩余玩家继续；房间开始后加入的副机会先经主机确认，再从当前帧同步进入。主机在 4 人房间中换卡时不再直接拆掉联机：监听保留，副机自动重连回房间，主机换好新卡后再由双方确认同卡/跟随并重新开始。Famicom 4-player adapter 尚未接入。已有 2P FC/SFC/MD/GBA 路径不变。

- **联机状态页改成房间式**：联机管理页不再是一行「已连接」，而是 P1/P2 大卡片，四人联机时是 2×2 座位卡；每张卡显示角色、对方名称、是否同卡、锁步状态、连接方式与断开操作。P1 的红色固定不随主题变化，断线确认改用项目的胶囊按钮。
- **联机细节**：房间成员按卡带身份而不是显示名比较（同名不同卡不再被当成同一张）；联机容量标注（2 人 / 4 人）与 X 提示补回；四人房要求所有副机先「就绪」主机才能开始；主机换卡时保留监听、副机自动重连回房间；开局后副机短暂掉座有宽限，不立刻拆房。
- **Windows 桌面版**：新增 `build/dist-windows.ps1`，组装 `dist\windows`（`slot.exe`、`linkSlot.exe`、SD 卡根目录、启动脚本、许可与 Windows README）并做布局冒烟检查；修好脚本在 PowerShell 5.1 下的解析、zip 路径变量，并在 Windows 上按顺序回退尝试多种 CLI 特性组合。
- **Windows 宿主窗口呈现**：每帧改由 user-event 定时线程驱动（窗口未聚焦时也能继续 tick 与呈现），按键后强制合成并刷新 DWM，不再每次按键闪一下窗口；被遮挡后也会重新绘制。之前试过的「软件帧缓冲」方案已回退。
- **亮度 20 档**：背光从 10 档（0..=9）细分到 20 档（0..=19），默认由 5 改为 10（写出的硬件值与原默认一致）；旧卡没有 `brightness_scale` 标记，读取时按比例换算；蓝光仍保持 0..9。
- **成就与金手指**：一局只要开过金手指就不再计入成就（首次开启时 toast 告知），Runtime 仍把已命中的成就保持住，避免同局重复领取；设备级成就（游玩时长、卡带数量）不受影响，插新卡即开始干净的一局。
- **街机小修**：板子没有简介时提示「没有可长按查看的简介」；机台上投的币会真正交给游戏；回到机台时卸下核心。
## v1.1.17（2026-11-30 构建）
- **街机开局、开服务门都会回到出发那块板**：从机台主屏按 START 开局或开服务门时，先存一张主界面快照（机种、当前筛选、光标位置），退出游戏 / 关服务门、以及在菜单里换过库之后回到机台，都停在那块板上，而不是光标回第 1 块的全新机台。快照只带界面状态：卡槽清空、币清零、红字与简介框合上，FREE PLAY 仍按设置重读。
- **回柜按 set 名重落光标**：游戏期间卡库可能变了（卡带传输收到新板、Web 端加了 ROM、平台包被卸掉），回柜时按板名在最新列表里找回原来那块板，找不到就停在夹紧后的位置；包被卸掉则不留人在不存在的机台上。回到机台只重算板列表、不重读 DAT，避免筛选光标落进空列表。
- **从货架进柜一律全新机台**：进柜前清掉上一局留下的开局 / 服务门快照，不把旧光标带进新机台。

## v1.1.16（2026-11-30 构建）

- **上传演示视频时先做掌机可播放检查**：Web 上传接口现在会解析 MP4，只接受 H.264 8-bit 4:2:0（Baseline/Main/Extended/High）、最大 640×480、最大 30fps 的视频；H.265/AV1/VP9、10-bit/4:2:2/4:4:4、超分辨率或高帧率文件会在写卡前被 400 拒绝。服务端把具体原因放在 `{"error":"…"}` 里，网页用 6 秒错误提示原样显示（无 H.264 轨 / 配置不支持 / 分辨率 / 帧率），不再只报「上传失败」。网页上传提示同步写明限制。
- **街机插槽卡显示介绍**：选中板的介绍（与卡带页用的是同一份 `Info/<平台>/<stem>.txt`）现在显示在插槽卡里，替代原来的空槽提示；长按 B 聚焦卡片（强调框 + 更亮的填充），上下键逐行滚动换行后的文本，B 退出聚焦。没有介绍文件的板保留原提示。
- **长按反馈更明显**：长按 B 时卡片边框顺时针亮起进度环、整卡逐渐变亮，卡下方出现更粗的强调条与亮头；进度环加粗到 3px 并随进度轻微脉动（只改透明度），长按阈值从 420ms 提到 650ms，填满后 3px 的环交给聚焦框。
- **街机图例调整**：主图例去掉 L1/R1 换机种，改为「长按 B 看介绍」；聚焦介绍时图例只留上下滚动与 B 退出，退出后恢复。
- **开机回到机柜**：机种与选中的板记进 `state.ini`，`start()` 直接回到那个机柜的同一块板，不再退回上一次的卡带架（文件夹模式的状态仍只属于卡带架）。
## v1.1.15（2026-11-30 构建）
- **机柜重绘，Arcade / NeoGeo 分家**：新增 `CabinetKind`，两种柜体各有自己的样子——经典街机立柜是纸质 marquee 配红条、单摇杆加六键与 1P/2P START；NeoGeo MVS 柜更宽、红底奶油字 marquee、红色 T‑molding 与 CRT 边框、双摇杆加 4+4 键、记忆卡板与红色面板条。外壳按主题取机型，前端按平台生成 marquee 文字，4:3 屏面保留奶油色侧框；CRT 测试同步改为断言「拉伸铺满」（此前的留黑边行为已撤掉）。
## v1.1.14（2026-11-30 构建）

- **同一张卡、不同核心不再直接判失败**：副机若装了主机用的核心，会先询问是否切换核心跟随（与换卡跟随同一入口）；主机保持当前游戏等待，对方切换后重新通告即可挂接。副机没有该核心时仍显示核心不一致，但会立即告知主机「对方无法切换」，不会让主机空等。
- **修复热点重建竞态**：host / join / warm / cool / down 等所有无线脚本现在共用一把锁串行执行；此前主机关房后立刻重开，旧 `down` 的收尾会在新 `host` 启动后删掉新热点的 supplicant，副机扫描不到主机（`no host found after 2 attempts`）。
- **街机不再有独立机柜页**：卡带架上切到机柜栏（L1/R1、左右键或更新后的兜底路径）直接进入街机主屏，原来的「机柜预览 + A 进入」页取消；从游戏列表返回（B）会落到最近的可玩卡带架，跳过机柜与空架；只有街机游戏的卡则留在街机里，不会来回弹。
- **街机入场流程**：进入街机屏时插槽是空的、不再自动插卡——在封面网格里移动只移动高亮，按 A 才把选中的卡插进去；落卡后机器自动上电（消磁）停在 attract，按 START 直接开局。B 在 attract 弹卡回网格，再按 B 离开街机；空槽提示改为「←/→ 选游戏 · A 插入」「B 返回书架」。
- **街机封面网格调整**：每页从 4×2 改成 3×2 六格，卡片变大并改成竖版（97×110），方形封面铺满整张卡；封面按 alpha 边框裁切，不再出现左右透明空隙；选中卡片加脉动光晕、抬高 2px、亮色双框加白色内线与四角刻度，深色主题下也能一眼认出。没有封面的板改用标准占位标签（暖色封面 + ARC/NEO 与 NO COVER + 标题 + JAMMA PCB 行），不再是一块深色空矩形。
- **街机 CRT 更大，能放片头视频**：去掉 marquee 下的喇叭格栅，屏幕面板紧贴 marquee 并把 4:3 玻璃从约 189×142 长到约 224×168（控制台、投币门、JAMMA 板仍放得下）。板子若有 `Info/<平台>/<stem>.mp4` 片头（天马导入写的位置），CRT 会循环播放 H.264，视频按 contain 合成进 4:3 屏面（不是拉伸），没有视频时仍显示封面；在街机屏开着时从 Web 上传视频，一秒内就会接上。
- **Windows 也能解码 H.264**：`openh264` / `mp4` 移到公共依赖，Linux 与 Windows 都编真实解码器（其它平台保留 stub），PC 版从此能播放片头视频。
- **街机图例与键位**：恢复「X 筛选」提示；去掉街机屏的 Y 收藏（街机收藏以后单独做），Y 在街机屏暂时不做事。MD 帮助页与注释修正：L1/R1 对应 MD 的 C/Z（不是 X/Z），X/Y 是面键。
- **Web 机种标签**：Arcade / NeoGeo 的机种 chip 上显示该机种 ROM 数量。

## v1.1.13（2026-11-29 构建）
- **街机浏览改成封面网格**：右侧的 PCB 架变成 4×2 的游戏卡网格，每张卡带封面、标题条与金手指边；机柜留在左侧，CRT 继续显示所选游戏的封面。选中跟着网格走——左右移一格、上下跳一行，翻页随光标自动发生。选中的卡仍会落进下方的 JAMMA 插槽（飞行的卡带带着封面与触点，插好后只留顶边）；封面按路径缓存、翻页时清理旧页，机柜标题也从「PCB 架」改为「ARCADE GAMES / PAGE」。
- **街机换板动画修正**：换板不再「插入 → 弹出 → 再插入」——选中另一块板时直接 Dock，只有 B 才播放弹出；B 的插值方向也与 Dock 相反，卡带是升出插槽而不是沉进去。
- **L1/R1 换机种**：街机画面的 L1/R1 现在和其它机种一样——离开当前架、切到上/下一个机种（Arcade ↔ NeoGeo，跳过空架与机柜栏，光标随之停在目标机柜），图例写着「换机种 / MACHINE」。它只在浏览态生效，attract 里的游戏保留自己的按键；没有其它可选机种时停在原地而不是退出街机。旧的翻页键（PagePrev/PageNext）一并移除。
- **快捷菜单页头坐标**：右侧原来是硬编码的英文 `SETTINGS / NN`，那个数字其实是本页行数，看起来像「第 6 页」，而且任何语言下都显示英文、还和左侧的本地化标题重复；现在显示真实的页位置（例如 `03 / 12`，当前页 / 总页数），与菜单翻页一致。
## v1.1.12（2026-11-29 构建）
- **街机：JAMMA 插槽卡**：右下角信息卡改成真正的插槽——卡口、金属导轨、卡扣与状态灯齐备。选中一块板（或按 A）时卡带从架子上落下插入，金手指先入，卡片遮住插入部分，只留顶边标签；B 把卡弹回架子，再按 B 退出街机；进入画面 150ms 后会自动把第一块板插好。插入动画 0.34s 期间吞掉输入，换板时先 0.12s 弹出再插入；A 给插好的卡上电（原来的 0.18s 消磁）并进入 attract，A 的文案相应变成 START；空槽显示 NO CARTRIDGE 与自动插入 / 取消提示。
- **街机画面填满高度**：街机画布不是面板的整数倍，按整数倍缩放会在四周留黑框（384×224 的板在 720×480 上按 1 倍画）；Arcade / NeoGeo 改用等比铺满，只保留左右两条边条，`picture_rect` 把整帧交给 CRT 效果、由机柜边框盖住侧边。
- **街机图例去重**：键帽后面又跟了「A 进入」，读起来像 `A A`；现在键帽旁的标签只写动作（进入 / 服务 / 投币 / 开始），插板行沿用原有的「插板」。
- **开机画面填满整屏**：启动图是 640×480、面板是 720×480（或其它 BaseOS 尺寸），原来居中按原尺寸画、背后又铺一层近黑，结果上下或左右有黑边；现在按 cover 居中裁切铺满整块面板，不再画背景矩形。
- **Web 机种背景独立成页**：设置新增「机种背景」页，按机种的背景列表从「通用」移过来，并提供「恢复默认背景」一次清掉所有自定义背景。同一页可上传屏幕遮罩（bezel）：4:3 PNG 存到 `linkSlot/Bezel/`，优先于内置 `System/linkSlot/assets/bezels/`，另有「恢复默认遮罩」。新增接口 `POST /api/backdrops/reset`、`GET/PUT /api/bezel`、`POST /api/bezel/delete`；非 PNG 或非 4:3 的上传会被拒绝。
- **连发行在 XY 当 L/R 时也能切**：以前把「肩键布局」设成 XY 替代 L/R 后，「连发按键（GBA）」这一行无论怎么按都不会变（内部逻辑直接判定关闭）。现在两个设置互斥：开连发会清掉 XY→L/R，开 XY→L/R 会关掉连发，行本身始终可以切换，帮助文案也写明这一点。
## v1.1.11（2026-11-29 构建）
- **MD 六键修好**：不再对 genesis_plus_gx 强制 port device——那个核心构建反而会因此当三键处理，表现就是 A/B/C 正常、X/Y/Z 没反应。改为在交给核心的内存 ROM header 里补上六键码（只随带了 `J` 三键码的头也补，磁盘上的文件不动），并移除未使用的 port-device 表项。SSF2 实测 X 出拳、A 出短踢。
- **Web 拒绝核心读不了的街机包**：FBNeo 只在压缩包根目录或与 set 同名的子目录里找 ROM；像只带 `ddonpacha/`、`ddonpachj/` 的容器会启动到 `No romset found`。新增 / 替换上传现在先分类，遇到这种布局直接拒绝并说明原因，不会再存进一张起不来的板；被接受的包原样保存、不做任何改写。添加游戏对话框的替换路径同样接受 `.zip`，提示里说明布局要求，`EXTENSION-PACKS-ZH-CN.md` 补上父集要求。
- **街机 TATE 改为听核心的**：FBNeo 通过 `RETRO_ENVIRONMENT_SET_ROTATION` 告诉前端该怎么转（1 = 竖板，3 = 镜像那一半）。之前靠 DAT 的 orientation 字段，而实际发布的平台包里根本没有这个字段，所以真机上 TATE 从未触发。现在逐板采用核心上报的方向（1941 / Daioh / DoDonPachi 逆时针转正，Contra 顺时针转正），手动的「竖屏方向」仍可翻转结果；`fbneo_dat.py --drivers` 可以从 FBNeo 驱动表补上 orientation / players，重建包后机柜卡片会显示「竖屏 / NP」。
- **撤回 START 暂停提示**：`a1d3493` 曾加过「START：多数游戏里是暂停 / 继续」，但 App 没法知道游戏是否真的暂停（只知道自己收到了按键），这行会被读成状态汇报、反而误导；`f2dec5f` 连同每卡计数与帮助行一起撤回，START 恢复为只把按键交给游戏。
- **画面冻结诊断（仅 debug）**：新增帧指纹（每 64 像素取一点）与「连续 120 帧完全相同」判定，冻结开始与结束时各打一行 `slot: freeze: …`。它只写日志、不向玩家显示任何提示，用来先量清标题画面、菜单、对话与真正暂停的冻结规律，再决定要不要做暂停提示。
## v1.1.10（2026-11-29 构建）
- **START 归还游戏本体**：游戏运行中按 START 不再顺便弹出街机专属的「设备运行中不能开门」，现在它就是手柄的 START——按下进核心、松开清位，别的机种也不会再看到那条街机提示。「不能开门」改到真正该出现的地方：机柜界面用服务键开门时，如果当前不在主界面才提示。
- **「按 START 弹即时存档已保存」排查结论**：用 1.1.9 新加的诊断日志复现不了——日志里九次 `playing` 状态的 START 都没有伴随 `slot: save:`、`slot: shortcut:` 或 `slot: toast: StateSaved`，那个窗口里唯一画出的 toast 是 `slot: toast: ServiceBusy`。也就是说这条提示来自上面那条被误用的街机 toast，不是存档真的写了；本版把误用去掉后提示随之消失。若之后仍出现，`slot: save: … -> <目录>` 与 `slot: shortcut: …` 会直接指出是谁写的、写到了哪里。
## v1.1.9（2026-11-29 构建）
- **MD 按键按面板标签重排**：genesis_plus_gx 的 libretro id 与面板标签并不一致（retro Y = MD A、retro B = MD B、retro A = MD C、retro L = MD X、retro X = MD Y、retro R = MD Z），原来的 id 表会让「按 A 出 C、按 Y 出 A」。新增 `PadLayout::Md`：A/B/X/Y 直接对应 MD A/B/X/Y，L1 → MD C，R1 → MD Z，方向与 START/SELECT 不变。六键手柄在加载前已对两个端口设置并打日志，三键不再由 App 选择。
- **XY 当 L/R 不再吞掉 X/Y**：`ButtonLayout::XyShoulders` / `Both` 原本对所有机种把 X/Y 改写为 L/R，SFC、MD 与街机这些本来就拥有 X/Y 的机种面键被吃掉；现在这些平台只应用「肩键互换」那一半，XY 那半忽略，GBA/GB/GBC/FC 仍按设置生效。
- **组合键绑定**：映射捕获现在会识别「按住一个键再按另一个」——按 A 打开面板、按住 X 再点 B，这一行就绑定 `X+B`；SELECT 仍作为通用修饰符，所以 `SELECT+B` 与 `select+b` 是同一种写法。捕获面板显示「已选：X+B」，确认后写进 `controls.txt`，映射行也直接显示 `A+B` 这样的组合。
- **页脚键帽栏收尾**：热点频段、关于 / 感谢名单、卡带传输内容选择与字母/数字盘、金手指 / 相册 / 即时存档共享面板、成就页全部改用 `draw_hint_bar`；空的列表面板也显示 `[B] 返回`，关于页原来的灰色药丸换成真正的键帽。
- **诊断日志**：启动时打一行 `slot: version: linkslot <version> (<commit>)`（卡的 `version.json` 只说明拷了哪个包，不说明跑的是哪个二进制）；START/SELECT 按下（`slot: input: GbaDown(Start) in playing at …`）与 toast 变化（`slot: toast: StateSaved at …`）默认只在日志级别为 debug 时输出，`version` / `shortcut` / `save` 三行无条件保留，便于下一次排查「按 START 弹出即时存档已保存」。
## v1.1.8（2026-11-28 构建）
- **菜单页脚统一成键帽栏**：Wi‑Fi 连接、同步存储、扩展、扩展选择弹窗、同步冲突、关于 · 感谢页、屏幕键盘都改成和卡带架 / 快捷菜单 / 街机一致的奶油键帽栏（居中、按宽度自动缩字、到面板边缘裁切），不再是灰底一行小字；`M 关闭` 也从暗底暗字改为同一套奶油键帽，并新增「输入 / 删除 / 切换布局 / 确定 / 取消」「候选 / 搜索 / 选字 / 翻页 / 返回键盘」等键盘页脚文案。
- **↕ 键帽改为几何绘制**：之前用 8px 私有区字形光栅化，粗体键帽字体里没有这两个字形，覆盖率算出来是空的，键帽只剩一个白方块；现在直接画上下两组三角（各 5 行、中间空 5 行），20px 下与 ◀▶ 并排也能读。
- **快捷键捕获先暂存再确认**：快捷键页原来是「按下第一个键立刻生效」——在「保存状态」里轻按 START 想看看面板效果，就直接把保存状态绑到了 START，之后每按 START 都存档、并弹「即时存档已保存」。现在捕获面板只暂存按键，M 进入确认面板「把「保存状态」设为「START」？」，上下选确认设置 / 取消、A 执行高亮行、B 退出；和弦冲突在确认阶段就拒绝，A 之前不写文件。空捕获（M 没按键）仍先问「设为无？」。
- **映射确认面板可用十字键**：「把「上」设为「Y」？」以前只认 A 写入 / B 取消，画出的两行不能选；现在上下（左右同样）移动高亮，A 执行高亮行，B / M 退出，捕获阶段仍接受任意键作为绑定。
- **存档落点可诊断**：新增两行日志——每次自定义快捷键按下（`slot: shortcut: SaveState from Start (select=false menu=false)`）与存档写入后的目标目录（`slot: save: <bytes> as <stamp> -> <States/…>`）；若目录回读不到新存档，再记 `wrote <stamp> but the ring does not list it`。toast 改为等 `StateRing::list()` 真的列出新 stamp 才弹，写不进去就直接拒绝，不再「说成功」。真实写入路径下玩家看到的提示不变。
## v1.1.7（2026-11-28 构建）
- **Web 批量删除**：游戏库「批量导出」旁新增「批量删除」。选择对话框自带机种筛选（只列实际存在的机种）、搜索框、全选 / 清空与「已选 N / M」计数；「删除所选」会再弹一张逐项清单做二次确认。`POST /api/roms/delete` 一次最多 `MAX_BULK_DELETE` 条并逐条回报（`deleted` 与 `failed:[{rom,error}]`），只删 ROM 文件，存档、封面、介绍、攻略与金手指都保留；路径仍走 `RomRef` 规则，`..` 与绝对路径到不了文件系统。
- **按键捕获**：映射行按 A 不再用左右循环取值，而是打开捕获面板（显示行名并等待按键）；按下的键先暂存、可再按另一个换掉，M 结束后弹「把「上」设为「Y」？」确认，A 写入、B 放弃，两者都回到原映射页。重复绑定照样给警告，写入前仍先用默认表 seed 该机种，只有这一行变化。
- **机种映射状态与重置**：机种列表每行现在显示「默认」（跟随默认表）或「自定义」（已有一整套自己的映射）；映射页末行新增「恢复默认按键」，一键清掉该机种的覆盖（默认页则恢复出厂绑定、不动其它机种）。
- **机种映射只在游戏内生效**：输入层在非游戏状态直接用默认表（`Controls::fallback_only`），只有真正跑游戏时才用 `effective(platform)`。把 GBA 的 A 改到 Y，外壳菜单里的 A 不会再跟着变。
- **街机竖板（TATE）**：竖板不再要求玩家自己把掌机转过来——前端用 `rotate_cw` 把侧躺的画面转正，显示在屏幕中央的竖屏窗口里，画面尺寸按转过后的 `224×384` 适配（有余量补黑边）。横板游戏、卡带与机柜界面都不受影响。
- **竖屏方向设置**：画面菜单新增「竖屏方向」（正转 / 翻转），左右键或 A 切换并立即存进 `slot.state` 的 `tate_flip`；两种旋转互为 180°，反向就是反过来的那一个。
- **方向链路测试**：「上变成了下」查下来的结论是链路没问题——新测试把物理按键走完 重映射（默认表 / 机种覆盖 / 街机六键）再穿 pad mask，断言 UP 落到 UP、DOWN 落到 DOWN。看着上下颠倒实际是 TATE 画面转反了，用上面的竖屏方向设置纠正即可。
- **致谢页**：新增「测试人员」分区，写上 `@QQ 无聊的乌贼`；贴纸与 i18n 测试同步。
## v1.1.6（2026-11-28 构建）
- **充电闪电恢复**：`65ec984` 收敛主题时把闪电指示连同占位方块一起删掉了，插着电的机器与纯电池供电画出来一模一样。现在电量仪表重新在原来的 12×12 槽位里画闪电（`充电中` 与 `已满` 都算），槽位始终预留，插拔线缆不会让电量簇横向跳动；不充电时状态栏与之前完全一致。
- **Web「添加游戏」支持街机**：添加游戏对话框与游戏库的机种筛选新增 ARCADE / NEOGEO，选它们时只收 `.zip`，上传后落到 `Games/Arcade` / `Games/NeoGeo`（扫描就认这两个目录）；对话框同时提示：机柜要先装街机平台包（核心 + BIOS + DAT）才会出现在架上。
## v1.1.5（2026-11-28 构建）
- **Web 大平台导出分卷**：整个平台的导出不再写成单个 ZIP。文件先量尺寸，超过 3.2 GB 就滚成编号分卷（`linkslot-gba-<时间>-1.zip`、`-2`……），每卷都是独立包（清单只列本卷游戏与哈希，带 `part`/`parts`），可以逐个导入；放得下的平台仍是原来的单文件名。修掉了 FAT32 单文件 4 GiB 上限导致的 `FileTooLarge` 中断与「复制…失败：File too large」这种把锅甩给 ROM 的提示——现在会说明是「存储卡已满 / 文件系统单文件上限」，失败或取消时删除写了一半的卷；面板每卷给一个下载链接。
- **恢复按机种背景图**：`65ec984` 换成单一 Console Flat 主题后，卡带架只画平面底色，Web 上传到 `linkSlot/Backdrops/<platform>.png` 的机种背景图（有保存、有列出、启动时也有加载）却不再绘制；现在重新经由 `draw_backdrop` 画出来（保留压暗与强调色洗），没上传时仍画平面底色。街机 / NeoGeo 机柜栏保持平面舞台。
- **状态栏 Wi‑Fi 图标居中**：Wi‑Fi 字形原本把圆点放在方块 80% 处、弧线向上扇开，墨迹比 22px 字面中心低约 2px，于是卡带架上图标比电量低一截、菜单页紧凑栏里又比仪表中心低约 4.5px；现在按墨迹范围推算圆点位置，并在两种栏里都对准电量中心线（间距也用同一个 `CLUSTER_GAP`）。
- **街机页脚文案**：选板提示从 `←→ 选板` 改为 `L1/R1 选板`（英文 `SELECT`），不再宣传已经失效的左右键；`A` / `START` 提示去掉重复的键帽前缀（原来读成 `A A 插板`、`START START 服务`）；`FREE PLAY` 没有键位，不再画一个 20px 空键帽。
- **机柜栏不再被左右键带走**：站在街机 / NeoGeo 栏上按左右键原本会顺带切到 GBA / FC 等卡带架，与页脚写的 `L1/R1 选柜` 矛盾；现在左右键在机柜栏上是空操作（和其它仅卡带可用的键一样被吞掉），L1/R1 与轮播动作仍可切柜，A 仍进入机台。
## v1.1.4（2026-11-28 构建）
- **街机：真实 DIP 开关**：核心通过 `RETRO_ENVIRONMENT_GET_DIP_SWITCH_VALUES` 提供开关布局，加载时下发已保存的值；布局按 `<set>.dips` 记进 `Config/arcade.ini`（与 launches / last_played 同一文件，未知键保留），下次启动前回传。检修门 DIP 页每个开关一行（`DIP n: 开/关`），A 切换、B 走与 FREE PLAY 相同的确认流程保存 / 放弃；从未启动过的板子会提示先跑一次游戏。
- **街机：载入进度条**：从机柜启动游戏时，`正在载入 <set>` 下方画 360×6 轨道，填充在插入时长内升到 95%，核心仍在工作时保持并缓慢扫描，`core_ready` 一到就结束，不会假装加载完成；卡带插入仍是原来的插槽动画，不画进度条。
- **街机：游玩中的铭牌**：从机柜启动的游戏运行时，左下角显示 2.6 秒铭牌（set 名 + `system · year`，FREE PLAY 时再加一行）；卡带游戏不画。attract 的 `INSERT COIN` / `CREDIT n` / `FREE PLAY` 三条标签各自加 45% 黑底，压在亮色封面上也能读。
- **街机：所有可见板都标名**：选中板保留奶油贴纸深色字，其余两块改用更小的灰贴纸暗字；插入动画期间被留在架上的板同样保留名字。
- **街机：CRT 显示选中板封面**：4:3 玻璃里按 contain 适配（宽图补黑边，不再拉伸），并在上面铺每三行一条的扫描线；没有封面时仍显示霓虹占位。
- **街机：纸面机柜与选板界面**：机柜改用方案 B 的纸面配色（架上小机柜与预览一致）；街机页换成主机配色（同一 ground、红色强调条、页头下 1px 发丝线），筛选 chip 的选中态是奶油胶囊，JAMMA 板重新调色且只有选中板带红系统条与边框，信息卡改 surface 卡 + 红脊，检修门沿用同一红强调。
- **机柜配色收敛**：机身、侧板、前面三条阴影、T‑molding、踢脚、marquee 三段、控制台、投币门、按键行、金手指全部改由 `CabinetStyle` 一张表提供，`neon()` 复刻原来的效果并保持默认。
- **街机按键调整**：选板改到 L1/R1（左右键不再动板），图例同步成 `L1/R1 选板`；M 不再被街机输入吞掉，改为在街机屏上压住画面打开快捷菜单，关闭后回到原来的板、筛选与阶段（平台包期间消失则退回卡带架）；顺带去掉了冗余的 X 筛选提示。
- **载入闪光配色**：启动游戏那 0.73 秒闪光从街机青绿改为主机红（`switch_style::accent()`），街机界面不再有旁色残留。
## v1.1.3（2026-11-28 构建）
- **按键映射按机种**：「按键映射」从一套全局映射改为「默认（全部机种）+ 每个机种一套」（GBA / GB / GBC / FC / SFC / MD / 街机 / NEO GEO），`controls.txt` 以 `[GBA]` 这样的段保存；老的无段文件仍读进默认映射，没有覆盖的机种走的仍是默认表。页面先列出机种再进映射，标题旁显示当前机种 chip，B 回到机种列表；「肩键布局」仍是全局设置。
- **主界面 L2 进收藏夹**：「主界面按键」页新增「进入收藏夹」一行（默认 L2，可改键并持久化到 `carousel.txt`）；卡带架底部图例恢复成 Y / X / B 三键，不再把 L2 塞进图例。
- **备用芯片改为侧边条**：第三颗 GBA 核心的备用座从板下宽托盘改成 PCB 右侧的竖条（顶部「备用芯片」标签、中间空座与芯片、底部上电灯），带独立的淡入滑出动画，PCB 不再被顶高 30px。
- **街机机柜重绘**：marquee 灯箱（暖色三段 + 城市条纹）、喇叭网、4:3 黑边框、凸出机身的控制台、摇杆 + 4/6 彩键、两个点亮投币口与锁、JAMMA 金手指、踢脚板，加深色侧板与 T‑molding；架上的小机柜与大预览共用同一套绘制，attract 的霓虹 CRT 在小机柜里也能看到。
- **贴纸留白改用卡带塑料**：非等比贴纸按 contain 装入标签窗口时，边距改为采样标签外侧的卡带外壳色（含壳染色），不再出现一圈白纸；内置生成封面与云贴纸仍保留纸面。
- **Wi‑Fi 当前网络突出**：已连接的行左侧加红色内轨，「当前」改为状态胶囊（普通行奶油底深字，光标移到该行时红底白字）。
- **热点频段页**：说明文字移到页脚 meta 行，不再压住标题；每个选项都有卡片（2px 边框 / 奶油选中胶囊 / 5GHz 不可用的深色卡），正在使用的频段带红色「当前」标记；标题与提示字号 20/11 → 22/13。
- **云同步页字号**：标题 20→26、副标题 11→15、横幅 20→24、阶段轨 9→12、底部 9→13、百分比 12→15，并修好 mod 百分比与右下键位提示重叠；同步页打开时不再叠画卡带架的居中游戏名。同步五段标签 12→16px，胶囊 68px、行距 76px。
- **卡带传输匹配页**：右侧行图标改成与菜单同规格的矢量字形（创建 / 加入 / 返回），底部文字换成键帽胶囊（↑↓ / A / SELECT / B）；B 与「返回」改为回到进入前的菜单页，选创建 / 加入仍进入卡带架上的传输房间。
## v1.1.2（2026-11-28 构建）
- **菜单字号整体放大一级**：快速 / 电源菜单行标题 18→24px、值 13→17px、页标题 30px、图标 34px；Wi‑Fi / mods / 云同步 / 搜索 / 冲突 / 键盘 / mod 选择正文与提示提到 14–22px，卡片随字号重新排版；字体面按 1.2× 字号预留高度（修好标题顶部被裁）；顺带修掉搜索标题与查询、同步密码标签与「当前」、成就页游戏名与标题三处文字重叠。
- **菜单图标改矢量字形**：新增 `menu_icon`，每个图标在 34×34 设计栅格上用 2px 等宽线 + 圆头绘制，按最终尺寸解析覆盖率光栅化，不再把小图放大；带徽标的行把图标缩到 72% 并在角落放机种/键位小标。修掉重复或误读的图标（语言与 Web 服务相同、「更新」像第二个下载箭头、存/读难分、网络像锁、月亮是两段弧），电源菜单也改用同一渲染器；87 行两态一次启动 20ms 生成，移除旧的 22px 光栅器与 `plate::upscale_nearest`。
- **菜单页留白**：快速菜单行 52px / 节距 58px，页标题与底部图例各多留 10–12px；Wi‑Fi 页卡片间距拉到 8–10px、扫描行 44px；云同步页 profile 行改三行 56px、两张动作卡 48px 且间距 10px；键盘页输入卡、键位网格与底注之间各加 4px。
- **冲突页存档卡放大**：面板 624×400，两张存档卡 66→94px，卡内 22px 机种标签与 18/17px 本机/云端行，方向胶囊 48px；单机种页用页签名标注卡片；锁定态的提示改画在独立卡片上，不再压在存档行上。
- **通知按语气区分**：Toast 现在分成功 / 警告 / 信息三种——成功是绿底绿边 + 实心勾、停留 2.4s（存档、同步、传输、收藏等），警告是红底感叹号、停留 3.0s（失败、不支持、重复等），信息保持中性 1.5s；文字改为紧跟徽标左对齐，整行读作一条；云同步结果用成功样式，「mod 运行中」保持中性。
- **街机主界面修复**：去掉压在街机屏上的卡带架状态栏（街机自带顶带），恢复街机页头、筛选 chip 与检修门标题；选中 PCB 的贴纸改用 10px 字面、放在芯片下方的奶油标签上；marquee 改用专用 250×24 字面（游戏名不再被压扁）；筛选 chip 按各自文字宽度生成，不再互相覆盖；CRT 没有 attract 图时改画霓虹占位（天际线、地面网格、两个剪影、扫描线），不再是拉伸的竖条。
## v1.1.1（2026-11-27 构建）
- **本版内容**：把 `test` 分支的 1.0.43–1.0.60 全部并入街机线（v1.1.0）。下面按块归纳，逐条细节仍见下方各 v1.0.x 小节。
- **主题统一（Console Flat）**：两份纸墨主题（暖墨 / 纸本）收敛为唯一的「掌机平面」：近黑底、白胶囊选中、红色小标记；Wi‑Fi / 搜索 / 介绍 / 电源 / 云同步 / 传输 / 通知 / 弹窗 / 关于/指南全部重绘，旧的纸张、奶油色、阴影资源与 `paper.rs` 删除。
- **主界面回收**：卡带架去掉页头与大铭牌，恢复居中游戏名（统一 20px）、原始卡带比例、底部卡槽与键位；游玩时长去掉底板；文件夹与传输房间头部下移到 40px 安全区；文件夹头部与游戏名 chip 字号上调。
- **菜单可读性**：快速 / 电源菜单与二级页字号整体上调，选中胶囊改为暖灰；87 个菜单行改用 22×22 线稿图标，并加 6–9px 的键位小徽标。
- **通知体系**：HUD 只保留联机与快进徽章；Toast、音量/亮度/蓝光/倒带、存储卡警报、云同步结果统一进顶部通知栈依次排布，互不覆盖。
- **云同步**：重建为「同步环」五段阶段轨道（不再把阶段映射成伪造百分比），运行页补本机/云端节点与流动数据点，结果改为小状态行；无更新时提示「云端没有新版本」。
- **卡带传输**：改成「传输链路」卡片（真实百分比、逐项状态、链路箭头）；传输内容三选一（仅卡带 / 仅存档 / 卡带＋存档），存档与进度状态跟着卡带走，覆盖前先备份，与旧版本互通；冲突页两个方向常驻并排。
- **输入**：SFC 的 X/Y 变回正式按键、MD 强制六键手柄（官方头没写也能用 X/Y/Z/MODE），`controls.txt` 新增 `x=` / `y=`；修好松开肩键后快进 / 倒带卡住；armGBA 可以联机（走 netpacket，与 gpSP 同一房间逻辑，两端需同一构建）。
- **Web**：整库批量导入（逐项进度、可取消、同内容跳过、同名不同内容覆盖）与批量导出（计划存浏览器、可暂停/继续、断点续传）、日志一键清理与级别切换即存、术语「合集」统一为「游戏包」。
- **其他**：无封面卡带改用暖墨景物默认封面（按 7 种真实标签窗口适配）；侧边卡带背板在卡带架重建后不再丢失；封面说明按真实标签窗口尺寸修正；清理未使用代码与编译警告。
## v1.1.0（2026-11-24 构建）
- **平台包机制（schema 2 / `kind=platform`）**：LSP 平台包可以新增机种与核心。一个 `arcade-neogeo` 包同时开启 Arcade 与 NeoGeo，两台机器共用 FBNeo 核心；不装包时这两个平台不存在，`Games/Arcade` / `Games/NeoGeo` 不扫描，架上也不会出现空机柜。
- **安装约束**：平台包只能写 `cores/<core>/`、`metadata/<platform>.dat.json` 与 `assets/`（png/jpg/webp，单张 4 MiB）；单文件上限 96 MiB、负载 128 MiB（系统升级包仍是 64 MiB）。一个平台只能属于一个包；卸载只删登记过的文件，不动 `Games/` `BIOS/` `Saves/` `States/` `Cheats/`；`installed.json` 损坏时先改名 `.bad` 再当空处理。
- **街机主界面**：卡带架末尾新增 Arcade / NeoGeo 两个机柜栏（装包后才出现），A 进入街机界面：左侧机柜预览、右侧三块 PCB、信息卡与筛选条；B 返回卡带架。
- **投币与启动**：A 把选中的 PCB 插入 JAMMA 槽（180ms），CRT 消磁闪白后进入 attract，INSERT COIN 以 1 Hz 闪烁；SELECT 投币（上限 9 枚，FREE PLAY 只计数不消耗），START 走与卡带相同的插入管线启动 FBNeo，缺核心会退回 attract 而不会黑屏。
- **存档与手柄**：街机板与卡带共用同一套路径规则（`Saves/` + 每核心的 `States/` 环），改过核心也能找到旧存档；手柄改六键布局（B/Y/A/X/L1/R1），方向沿用卡带表，Start/Select 仍是开始/投币。
- **DAT 扫描**：读取包内 FBNeo DAT 来命名、筛选、贴标签；BIOS 集合不占架位，clone 在有父集时并入父集，标题缺失回退文件名；没有 DAT 也能正常浏览，只是丢标题与筛选。实测 8039 个 arcade 集 + 708 个 neogeo 集。
- **检修门（service door）**：START 打开，五页——概览（核心 / BIOS 状态 / FREE PLAY）、板子（set / system / year / 启动次数 / 最后游玩）、BIOS、核心、DIP（FBNeo 不暴露 DIP，页面如实说明而不是画假的）。FREE PLAY 是唯一可改项，关闭时询问保存 / 放弃 / 取消；`Config/arcade.ini` 记录每套启动次数与最后游玩时间。
- **FBNeo 交付**：核心由平台包分发，不进卡包；`cores/fbneo/build.sh` 记录构建方式（aarch64 原生或 bullseye 交叉，GLIBC ≤ 2.29，strip 后约 83.5 MB）。FBNeo 是 Non-commercial 许可，`licenses/fbneo-license.txt` 与 README 写明不可商用、须随附许可与源码。

## v1.0.60（2026-11-27 构建）

- **Web 批量导入**：游戏库工具栏新增「批量导入」，可选择整个文件夹或一次多选 ZIP，逐个导入；相同内容的 ROM 自动跳过、同名不同内容覆盖，过程中显示逐个进度并可取消。
- **Web 批量导出（导出计划）**：新增「批量导出」，勾选一批游戏后逐个打包下载；计划保存在浏览器本地，可暂停 / 继续 / 取消，刷新或中断后横幅提示继续，已完成的打勾且不重复下载。
- **Web 措辞**：界面上的「合集」统一改为「游戏包」，导入 / 导出按钮、标题与提示语同步更新。
- **菜单图标细化**：色温、最近游玩、云同步内容、网络、画面亮度、两种着色器改用各自线稿图标；22×22 图标右下角新增 6–9px 小徽标（键帽、上下左右、卡带型号、屏幕型号、A/B/L/R、SELECT/START），同类行一眼可分。

## v1.0.59（2026-11-27 构建）

- **修复侧边卡带背板丢失**：收藏、游玩、Web 刷新、删除、进出文件夹等会整体重建卡带架；新架子拿不到启动时上传的背板贴图，两侧卡带的阴影就消失了。现在把底板 id 存在 App 上，每次重建（含文件夹视图）后重新套用。
- **封面尺寸说明按实测修正**：README 与卡内 `Labels/README.txt` 改为按真实标签窗口给出比例与建议尺寸（GBA 246×129、GB/GBC 186×166、FC 296×202、NES 121×200、SFC 305×106、MD 256×206）；并写清「直接拷卡是等比装入、不裁切，Web 上传是裁满并存 2 倍」，以及 FC 卡带（横版）与 NES 卡带（竖版）需要各自的一张图。

## v1.0.58（2026-11-27 构建）

- **HUD 控制条改小通知样式**：音量 / 亮度 / 蓝光 / 倒带从 320×54 大面板改为 378×40 小通知行——左侧 3×24 标记与 16px 图标、13px 机种名（新增本地化「亮度 / 蓝光 / 音量 / 倒带」）、右侧 18px 数值、底部 2px 进度轨。
- **云同步结果改小状态行**：同步结束不再播放全屏黑场和大结果横幅，改为顶部通知栈里的 378×40 小行（勾 + 文案）；没有 `ui` 的 manual mod 运行期间同样常驻这一行，运行与结果不再各用一套界面。

## v1.0.57（2026-11-27 构建）

- **云同步改成「同步环」**：运行页换成一张 520×400 卡片，中间是五段环形阶段轨道（每段 72°、间隔 6°）；环内按阶段切换图标（云端 / 勾选 / 箭头 / 印章 / 进度头 / 扫描 / 目标），阶段推进只换环面，不再有轨道上的移动数据包。
- **卡带传输改成「传输链路」卡**：560×344 卡片，百分比、进度条、逐项状态、链路箭头与数据点由主程序绘制，卡带缩略图框与字节位置一并重排。
- **传输房间抬高视野**：进入传输房间时把卡带架整体下移，GB/FC/SFC/MD 这类高卡带不再顶进房间头部和游戏名 chip；其他页面仍按原位绘制。
- **通知分层**：HUD 只留联机与快进徽章，Toast、音量/亮度/倒带条、存储卡警报改由顶部通知栈依次排布，互不覆盖。
- **云同步无更新提示**：同步完成且云端没有新版本时显示本地化文案「云端没有新版本」。

## v1.0.56（2026-11-27 构建）

- **选中色再压一档**：选中胶囊由 `#DEDCD6` 改为暖灰 `#CBC9C3`，选中行内的次要数值改为深灰 `#3A3A40`，保留深色文字对比并进一步降低长时间使用的刺眼感。
- **主界面游戏标题恢复**：卡带架重新在顶部居中显示游戏名和「平台 · 游玩时长」，位置在状态栏与卡带之间，不再压住卡带标签；随后收敛为只显示游戏名，时长仍由卡带下方的时长铭牌承担。
- **主界面标题统一**：所有平台游戏标题统一为 20px；GBA 用完整标题，GB/GBC/SFC/MD/FC 用 24px 高的单行紧凑标题，字号一致且不重叠。
- **游玩时长去框**：卡带下方的「游戏时长 …」去掉深色圆角底板和描边，只保留文字，避免看起来像一个按钮。
- **文件夹头部状态**：右上角「文件夹 GBA · 1/1」从 8px 提升到 12px，状态点 7→10px；游戏名 chip 从 14px/30px 提升到 18px/32px，文件夹标题同步到 18px。
- **文件夹切换标题**：进入/离开文件夹动画期间不再绘制游戏标题，避免标题在文件夹头部滑动时一闪而过。
- **传输网络 chip**：右上角「同一 Wi-Fi」从 10px/22px 提升到 14px/30px，状态点 6→8px，文字与圆点重新居中。
- **菜单可读性**：快速/电源菜单行标题 13→18px、值 10→13px、图标 22→30px（图标线稿按 30px 重绘）；Wi‑Fi/Mod/云同步/搜索/冲突/传输等二级页正文与提示同步提升，行高与布局不变。
- **全局小字下限**：冲突页顶标、传输页 LIVE LINK/MODE、通知眉题、卡带架标题元信息、页面计数、右侧辅助文本等 7–9px 信息全部提升到 9–11px；PCB 丝印等装饰性微标识保留。
- **设置菜单图标**：主界面→房子、游戏→卡带、按键与快捷键→键盘，三种图标轮廓明确区分。
- **重复图标审计**：画面效果页的着色器改用屏幕波形图标、GB 调色板保留调色板、色彩校正改用太阳；网络页云存储保留云图标，同步内容改用内容列表图标。

## v1.0.55（2026-11-26 构建）

- **冲突页方向选择**：两个方向（覆盖本地/覆盖云端）并排常驻显示；上下只移动白色选中胶囊，A 确认；同步中两个选项保留并显示“同步中”。
- **选中色柔化**：选中胶囊从纯白 `#F6F6F3` 调整为暖灰白 `#DEDCD6`，保留深色文字对比，降低长时间使用的刺眼感。
- **菜单可读性**：快速/电源菜单行标题 13→16px、值 10→12px、图标 22→26px；Wi‑Fi/Mod/云同步/搜索/冲突/传输等二级页正文与提示同步提升到 10–16px，行高与布局不变。

## v1.0.54（2026-11-26 构建）

- **云同步传输效果**：轨道增加完成段/高光、四个带拖尾的数据包、上传/下载方向标签，以及起点/云端端的 1px 脉冲环。

## v1.0.53（2026-11-26 构建）

- **二级界面统一**：Wi‑Fi、搜索/键盘、游戏介绍、电源、云同步、卡带传输改为 Console Flat 页头、白胶囊选中行、深灰面板；移除旧暖棕面板、奶油纸清单、红色印章和旧 88px 色带。
- **通知面板统一**：Toast、Notice、成就通知、确认/选择、升级改为深灰面板 + 白胶囊选中 + 金色成就/红色错误标记；移除纸张、阴影和旧字体图标。
- **HUD 通知栏重构**：移除 720×40 全宽黑色底板；Toast 改为底部独立面板，音量/亮度/倒带改为 320×54 独立 HUD 条，存储卡警报改为 480×80 底部面板；不再铺 120px 红带。
- **旧页面收尾**：Mod 设置、导航/工具页、关于页、Web 服务弹窗、搜索候选条、同步方式、存档冲突、传输清单、同步舞台、指南页改为 1px 页头、透明行、白胶囊选中和平面面板；冲突页改为模态面板，传输/舞台移除阴影与奶油色残留。
- **F 组细节**：同步舞台改为平面信息面板；Toast 增加成功/警告图标；成就通知眉题按语言显示，不再硬编码中文。
- **E 组传输/文件夹头部**：文件夹、HOST、JOIN 保留金/青绿/蓝模式色和状态灯，改为不透明平直面板；文件传输模式改为双机桥 + 模式列表。
- **G/H 组收尾**：传输内容选择改为 64px 平铺行；文件夹长按改不透明面板；EPUB 指南图片页改 1px 页头；传输清单去掉红条和纸质双列，改平铺信息行。
- **I/J 组收尾**：传输清单正文改模式色进度/状态灯与白色完成勾；同步完成横幅改平面面板；模式标签接入中英文本地化。
- **页面 chrome 收尾**：核心选择器改为 1px 页头，PCB 保持；Front Deck 去掉红条/旧标题和黑色控制条，改为细线页头与白点分页。
- **传输模式动画**：待匹配页左侧改为联机动画裁切视口，右上网络模式改为带状态点的胶囊；模式列表和键位保持。
- **顶部安全区**：文件夹头/传输房间头下移到 40px，避开 36px 时钟电量状态条；文件夹长按提示同步下移。
- **游戏名可读性**：文件夹头/传输房间头的游戏名 chip 从 11px 提升到 14px，chip 高度 27→30px，仍低于 16px 文件夹标题。
- **死资源清理**：移除运行期不再上传的同步 sheet/dock/lane/packet/stamp/direction/chip 与传输 docket shadow/stamp，以及未采用的 flat header 资源；删除从未绘制的奶油纸云卡片和 `paper.rs`。
- **云同步动画**：运行页补本机/云端节点、轨道与移动数据包；上传/下载决定方向，校验/提交在云端侧停靠。
- **云同步结果**：去掉全屏黑场，改为轻压暗 + Toast 上浮 6px、220ms 淡入。
- **传输清单分组**：保留双列，两列改为等宽 244px；分组标题加底层和数量，超过 4 行显示 `(+N)`；空组显示“不包含”。
- **关于页收口**：页头与面板分离，品牌/作者/感谢/原项目/构建信息之间加 1px 分节线；感谢页提示改为返回操作；右下返回提示改为圆角胶囊。
- **圆角收口**：云同步运行面板改为 12px 圆角纹理，结果横幅改为按文本宽度生成的 10px 圆角 Toast 面板。
- **传输匹配动画**：改为按链路类型选择 WiFi / 热点动画，不再复用 GBA 线缆/无线适配器画面。
- **文字对齐**：联机菜单的“创建联机/加入联机”行下移 7–11px，与左右箭头垂直居中；云同步阶段名改为按阶段点高度居中。
- **频段块圆角**：热点联机的 5G/2.4G 频段底块改为 6px 圆角纹理，宽高与文字位置保持不变。
- **匹配动画背景**：联机动画视口先铺不透明深色舞台，避免透明窗口露出主界面货架背景。

## v1.0.52（2026-11-26 构建）

- **默认卡带封面换成景物画**：无封面卡带改用暖墨风的全幅默认封面：深蓝夜空、亮黄日轮、蓝色地平线、`NO COVER` 标记与游戏名占位，按 7 种真实标签窗口（GBA / GB / GBC / FC / NES / SFC / MD）分别适配；取代 v1.0.51 的米白纸标签。

## v1.0.51（2026-11-26 构建）

- **单主题掌机平面**：只保留「掌机平面」（近黑底 + 纯白选中面 + 红色小标记）；旧的纸本、青色、Web 主题名全部映射到掌机平面。主题设置里不再出现第二套配色。
- **卡带架回最初版**：去掉「游戏库」页头和大号机种铭牌；居中标题/平台时长、旧卡带比例、屏幕底部卡槽和底部键位回退到最初项目布局。L1/R1 仍切换最近、收藏和各机种，插卡动画保留。
- **非 mod 屏统一**：网络、搜索、电源、游戏内菜单、联机、同步/传输、通知/弹窗等使用掌机平面 token；游戏介绍面板同步近黑底；mod 保持现状。
- **状态栏**：去掉独立横条和充电闪电占位；时间/电量字号按设计稿收紧，电量直接显示百分比。
- **默认封面**：无封面时使用暖白纸标签 + 左侧平台色细条 + 左对齐游戏名 + 底部条码，不再用 `resume.png` / 存档截图兜底。
- **统一视觉**：状态栏、菜单、纸品组件、同步/传输、背景统一使用掌机平面 token；红色只保留极小标记，主界面无阴影/描边/渐变。
- **主界面与菜单**：卡带架主界面保持 v1.0.49 布局，材质改为 Console Flat（平底舞台、奶油纸卡带标签、平色时长牌/卡槽、白键帽）；电池保留当前圆角电量样式。系统菜单改为 48px 白胶囊选中行、红色左标记、线性图标；页面、键位、设置值逻辑不变。
- **菜单图标**：全部 87 个 `QuickRow` 使用 22×22 容器内的线稿图标，移除文字/字形兜底，覆盖系统、画面、游戏、按键、网络、存档及所有二级/快捷键/控制行。
- **Web**：跟随设备暖墨主题，不再保存独立主题。概览页按设计稿重排为四张指标卡 + 最近游玩 + 最近同步凭条 + 快捷操作 + 最近活动 + 设备状态；顶栏改为品牌 / 导航 / 状态同排。
- 测试：`cargo test --workspace` 全部通过；覆盖单主题、旧主界面页头/状态栏、旧行卡菜单、网络/搜索/电源/同步/传输模块和 Web 主题注入。

## v1.0.50（2026-11-25 构建）

- **双主题**：设备端默认「暖墨」（暖炭灰 + 黄铜），可选「纸本」（米白纸 + 深墨 + 黄铜）；旧的 `default` / `web` 配置自动映射到暖墨，主题仍在重启后生效。
- **卡带架 v2**：页眉 + 架位导航（最近/收藏/各机种）、居中游戏名与「平台 · 时长」meta、统一 186px 高的选中卡带；底部卡槽与现有插卡动画保持原样，仍然是插满后才启动游戏。
- **默认封面**：无封面时使用米白纸标签 + 平台色细条 + 游戏名，不再用 `resume.png` / 存档截图兜底；「无封面用存档图」设置入口移除。
- **统一视觉**：状态栏、菜单、纸品组件、同步/传输、背景与 Web 管理页统一使用纸/墨/黄铜 token；红色只保留红章、错误和危险语义。
- **Web**：默认纸本，顶栏可切换暖墨；主题保存在浏览器本地。
- 测试：`cargo test --workspace` 全部通过；新增主题、卡带架标题/页眉、默认封面相关测试。

## v1.0.49（2026-11-25 构建）

- **云同步动画重做**：把原来的霓虹网格、两条数据弧和假进度条换成「同步工位」：半透明整页 sheet、游戏卡坐进卡座、右侧云端贴纸卡（`show_cloud=false` 的 mod 用网络目标卡）、中间一条短传输导轨、底部五段阶段轨（网络 / 云端 / 传输 / 校验 / 完成）。
  - 阶段轨只表达阶段，不再把 Net / Connect / Transfer / Verify / Commit 映射成伪造百分比；manual mod 只有上报 `mods.progress` 时才显示真实百分比。
  - 完成时在云端贴纸（或 mod 的网络目标卡）右下角盖红章，再进入结果横幅；无更新不盖章，只播放一次贴纸/目标卡描边脉冲。
  - 带 `ui` 的 manual mod 与云同步共用「运行 + 完成停顿 + 弹卡」流程，保留自己的标题、目标卡和方向；没有 `ui` 的 mod 仍走简洁暗幕。
  - 半透明底保留来时的卡带架，同步期间把卡带架压到 35% 亮度并隐藏顶部时钟/电量/Wi-Fi；结果/弹卡阶段恢复。
  - 动画仍与声明了 `ui.animation = "cloud_sync"` 的 manual mod 共用；没有 `ui` 的 mod 保持原来的简洁暗幕。
- **卡带传输进度画面重做**：原来的青色大百分比、一排 52×24 素材芯片、左下小卡带和装饰弧/轨道，改成一张从主机里出来的米色「传输清单」。
  - 清单写清本机/对方角色、发送/接收方向、游戏、真实百分比与字节；卡带和存档分两列，每个条目按自己的真实字节推进：已完成打勾，当前项带行内小进度，未到项空框。
  - 修复 7 项素材按 4 项等权的问题（`(index+1)/4`），不再出现 7 项 60% 只亮 2 项、或 3 项 75% 全亮；清单也不会因为项数不同而偏移。
  - 等待对方确认时显示「等待对方确认…」和虚线槽，不再显示 0%；完成时全勾并在右上角盖红章，然后按原有链路弹卡。
  - 收发方向、主机/副机点、仅卡带/仅存档/补内容都沿用房间已有的语义；接收方在真实卡带落盘前仍显示空白预览卡。
  - 插入/弹出、失败、重复检测、结果 toast 和传输协议不变。
- 测试：`cargo test -p slot-ui`、`cargo test -p slot` 全部通过；新增卡带传输每项进度、等待/完成、补充内容和 docket 版面测试。

## v1.0.48（2026-11-24 构建）

- **Web 端一键清理日志**：维护页新增「日志清理」卡片，一键清空 `Logs/`（含 `crash/`）下的全部日志；原地截断并保留文件，正在写日志的进程继续正常追加；完成后显示清理文件数和释放空间。写操作仍要求 `X-Slot-Web` 且设备可写。
- **Web 端日志级别自动保存**：服务日志卡的日志级别改为**切换下拉框立即保存**，不再依赖容易漏看的「保存级别」按钮；新增状态行提示“切换后立即保存 / 正在保存 / 已保存 / 只读 / 失败”，保存失败会恢复到实际级别。原按钮保留为手动重试；设备在游戏或同步中仍会提示只读，请回卡带架后再改。
- **包含 v1.0.47 的 armGBA 联机修复**：`game_can_link` 认可 armGBA，联机跟随也会采用主机的 armGBA；马车等电缆游戏请两端保持在 Cable。
- 测试：Web 库 185 passed，全量 `slot` 测试通过，中英文 Web 翻译键对齐。

## v1.0.47（2026-11-24 构建）

- **修复 armGBA 联机不配对**：`game_can_link` 仍把 armGBA 当作不能联机的核心，导致两端只发了 hello/保活、不广播游戏，主机等 5 秒后把对方判为掉线（日志里的“peer is a session too / core running attached=false / peer went quiet”）。现在 armGBA 的 GBA 卡会正常广播游戏并进入 attach；同时联机跟随（加入主机的游戏）也会把 armGBA 作为可选核心，不再回退到 mGBA/gpSP。
- **诊断日志**：核心注册 netpacket 接口时打印 `slot: core: netpacket interface offered`；如果开始联机时核心没有提供该接口，打印 `slot: link: the core offered no netpacket interface`，方便判断 LSP 里的 armGBA 是否带 netpacket。
- **测试**：更新 armGBA 帧链接能力的单测，新增“跟随主机采用 armGBA”的测试。
- 注意：v1.0.46 的测试包有上述不配对问题，真机请用 v1.0.47；马车是**电缆**联机，两端联机页要保持在 Cable（不要切到 Wireless）。

## v1.0.46（2026-11-24 构建）

- **armGBA 可以联机了**：不再把 armGBA 当成单人核心。它的 libretro 核心已经提供 netpacket 接口（协议 `armGBA link 3`），linkSlot 现在给它设置 `Link Mode = Separate` 和电缆/无线端口，走与 gpSP 相同的 2 人联机会话；任意 GBA 卡都能创建/加入，主机先等、副机后进、掉线重连沿用现有房间逻辑。
- **两端需同一构建**：armGBA 的 netpacket 协议按构建匹配；联机管理页会提示，开始联机时也会写日志。
- **不会重复重开游戏**：已经用同一端口开过核心时直接开始联机；换端口（电缆 ↔ 无线）才重载。
- **说明同步**：联机页文案改为 `gpSP / armGBA 连接：不传进度`；README / 扩展包文档更新 armGBA 联机说明。

## v1.0.45（2026-11-24 构建）

- **MD 强制使用六键手柄**：genesis_plus_gx 默认只给三键手柄，只有 ROM 头里声明六键的游戏才能用 X / Y / Z；现在打开 MD 卡带时把两个端口都设为六键手柄，官方头没写六键的游戏也能用上 X / Y / Z 与 MODE。其他机种不受影响。

## v1.0.44（2026-11-24 构建）

- **SFC 的 X / Y 变回正式按键**：SFC 的 X / Y 现在和 MD 的六键 X/Z 一样直接传给核心，不再被「连发 A/B」的映射吃掉；FC、GB、GBC、GBA 仍用 X / Y 作连发键，帮助页按机种分开说明。
- **按住 SELECT 时松开肩键不再卡住**：进过画面切换组合键（SELECT+L2/R2）后再松开 L2/R2，快进 / 倒带会按预期停下；此前这次释放被组合键吞掉，游戏会一直快进或倒带。
- **`controls.txt` 可以换 SFC / MD 的 X / Y**：配置文件新增 `x=` / `y=` 两行（例如 `x=y`、`y=x`），掌机上仍是原来的 12 行换键页面；手改过的绑定优先于默认绑定，老卡上把连发 A 设到 Y 的写法继续生效。

## v1.0.43（2026-11-24 构建）

- **卡带传输可以选择传什么**：传输房间里按 Y 打开「传输内容」，三选一——「仅卡带」（默认，与以往一致）、「仅存档」、「卡带＋存档」。选择写进 `slot.state` 的 `transfer_content`，重启后保留；房间标题条的内容徽章一直显示这次会发什么，底部图例补上 Y。已经发出去报价的匹配阶段不能改，避免实际发送与报价不符。
- **存档跟着卡带走**：仅存档或卡带＋存档会带上电池存档（`.sav`，兼容旧 `.srm`）、续玩状态 `resume.state` 与进度缩略图 `resume.png`；状态按发送端的核心放回 `States/<机种>/<核心>/<游戏>/`，不会在另一个核心里打不开。
- **覆盖前先备份**：接收端替换本机已有的存档／状态／缩略图之前，先把旧文件复制成 `*.conflict.<时间戳>.*`，日志里会写明备份位置。
- **仅存档要求对方有这张卡**：本机没有同一张卡时直接拒绝并回执，发送端立刻结束等待，提示「本机没有这张卡，无法只同步存档」。
- **与旧版本互通**：卡带报价报文尾部新增「传输内容」「核心」两个字节；老版本读到多余的尾巴会当作「仅卡带」，老版本发来的报价也按「仅卡带」接收。
- **补充内容的提示合并**：同卡只补封面／介绍／视频与补存档合并成同一条「补充「{name}」的内容？只同步：…」确认。
- **文件夹模式不再拒绝没有子目录的机种**：按住 SELECT 时若当前机种（含收藏、「最近打开」里所选卡带的机种）没有子目录，改为打开第一台有子目录的机种，并按整张卡的目录列表翻阅；整张卡都没有子目录才提示「没有可浏览的文件夹」。

## v1.0.42（2026-11-23 构建）

- **SFC / MD 的 L/R 归还游戏**：SFC 与 MD 的裸 L1/R1（MD 为六键 X/Z）现在都作为手柄按键传给核心（SFC 单机双人联机时也会过电缆）；两机种的画面切换改用 **SELECT+L2/R2**（L2 铺满高度、R2 原始比例），**SELECT+L1/R1 继续保留为即时读/存档**。FC/GB/GBC 仍用裸 L1/R1 切画面，GBA 行为不变。
- **修复 FC 收藏金星位置**：FC 卡面在架子上按 85% 显示，金星锚点此前仍按卡面原图的标签坐标乘以显示比例，星会落到标签右侧的机壳上；现在标签坐标按真实卡面比例换算，星的大小和 6px 内缩仍按显示比例，FC/NES 与其他机种一致。

## v1.0.41（2026-11-23 构建）
- **GBA 换芯界面更醒目**：选中的芯片抬高 5px 并带投影，未选中的压到 45% 亮度；选中态改为双层描边（外深内冰蓝）+ 呼吸式底部光晕 + 指示箭头，在绿色 PCB 上也能一眼看出选的是哪颗。
- **运行状态简化**：原来的大药丸标签换成小绿灯加细标签。
- **行为不变**：两核心选择器，以及所有选择 / 换芯操作保持原样。
## v1.0.40（2026-11-23 构建）
- **GBA 三核心换装**：装上第三颗 GBA 核心后，mGBA 固定占第 1 槽、第 2 槽是可热插拔的插座、托盘只放备用芯片；左右键移动高亮，在备用芯片上按 A 就与第 2 槽互换。提示按位置显示「运行 / 选择 / 换芯」。
- **记住备选核心**：最后用过的备选核心记在 `core_tray.txt`，切回 mGBA 不会把板面重排。
- **扩展包与核心联动**：Web 端安装 / 卸载扩展包会关掉已过期的选择器；写配置前用 `Core::is_available` 校验，核心被卸载后启动回退默认核心并提示「扩展核心已卸载」。
- **卸载提示更清楚**：卸载扩展包时说明「使用该核心的卡带会暂时回退默认核心，重新安装后恢复原来的选择」。
- **两核心 / 单核心的卡带板保持原样**。
## v1.0.39（2026-11-22 构建）
- **第三颗 GBA 核心 armGBA**：作为可选核心接入，以 LSP 扩展包安装（`packs/armgba`），aarch64 构建配方与打包命令见 `cores/armgba/README.md`。核心选择器变成三项：卡带板两个插槽 + 板下的「扩展托盘」位（mGBA / gpSP / armGBA）。
- **armGBA 限制**：只支持单人游玩；选中它去联机会提示「该核心不支持联机」。核心没有自己的金手指目录时，回退到默认核心的目录。
- **状态卡滑动放慢**：传输房间与文件夹模式共用 450ms / 90px 的滑动节拍；去掉传输模式的全屏黑幕，改由房间卡片与标题承载过渡。文件夹模式保留标题交叉淡入，同机种切换目录仍是快速横滑。
- **文件夹模式可从收藏 / 最近打开**：在「最近游玩」「收藏」栏也能按住 SELECT 进文件夹模式，借用所选卡带的机种跳到对应栏，不再提示「没有可浏览的文件夹」。
- **文档与许可**：`README` 与 `EXTENSION-PACKS-ZH-CN.md` 补充第三核心说明；新增 armGBA 的 GPL-2.0 / MPL-2.0 / LGPL / MIT(Expat) 归属声明与依赖清单。
## v1.0.38（2026-11-22 构建）
- **收藏金星贴标签**：金星改贴到可打印标签的右上角内侧（缩进 6px），GBA / GB / GBC / FC（含 NES 竖版标签）/ SFC / MD 六种外壳一致；1:1 时 30px、SFC 短标签 26px，随卡带架的弹性一起缩放。徽章重绘为暖色描边 + 软阴影（超采样），定位按可见墨迹比例计算，透明留白不会把星星带偏。
- **文件夹标题动画**：文件夹模式标题改为从上方落下、退出上提，与传输房间共用 90px / 280ms 的节拍（原来只抖 6px）；同机种内切换目录仍是短横滑。
- **传输房间动画**：连接提示消失后房间标题落下，返回卡带架前先上提；退出那 0.28 秒冻结输入，随后卡带架淡入，关机路径仍立即拆掉。
- **传输模式淡入淡出**：从快捷菜单进入房间、返回卡带架改为 240ms 黑幕过渡（与同步结果淡出同一节拍），遮罩在最上层，工具面板与房间标题都在其下交换。
- **HUD 提示层级**：房间顶部的模式卡不再盖住「已连接 / 对方已有这张卡带」等 toast，提示结束后模式卡自动回到顶部，不会重建或闪烁。
## v1.0.37（2026-11-22 构建）

- **mGBA 不再提供「无线」联机切换**：mGBA 的联机模式只支持电缆，但联机菜单里的 SELECT 仍能把马里奥赛车这类电缆游戏切到「无线」；切过去后游戏被判定为不可联机，两端 TCP 连上却永远不挂接电缆。现在 mGBA 不提供该切换，残留的无线选择会在打开联机菜单时自动清回电缆。
- **联机电缆重新握手**：锁步卡住 60 帧时，主机不再只重发本地窗口掩码（对端帧号已经领先超过 `DELAY` 时这些掩码永远不会被接受），而是发出重新挂接请求：两端把当前电缆交回会话，再走一次正常挂接（主机重新发送状态、双方帧号归零）。这样两边帧号错位导致的永久卡死能自动恢复；每根电缆只请求一次，旧版本对端不认识该包会忽略，并回退到原来的静默超时逻辑。
- **攻略滚动阅读**：TXT 攻略改为整段连续文本，上下键逐行滚动（按住连滚）、L/R 翻一屏；右侧加滚动条，可视行数按字体度量计算，最后几行不再被底栏遮住；书签记住行号，旧的页码书签也能读。
- **卡带传输房间**：匹配后的房间顶部中间显示模式、主机 / 副机与所选卡带，替代原来的卡带架标题；按下创建 / 加入时匹配面板立即标出身份，中英文都跟随联机画面的「主机 / 副机」写法。
- **传输房间提示**：底部改为「A 同步卡带」「M 退出传输模式」，进度页隐藏底部图例；切换语言时图例也会重建。

## v1.0.36（2026-11-22 构建）
- **桌面版联机**：桌面版可以作为 Host 加入 FC 局域网联机。
- **桌面版管理服务器**：桌面版可直接启动网页管理服务器，URL 用本机局域网地址（离线时回退 `127.0.0.1`），不再走掌机的 Wi-Fi 检查。
- **桌面版云同步**：桌面版改为直接调用本机 `linkSlot` 可执行文件；掌机仍走 `System/linkSlot/shell/linkslot.sh`。
- **卡带插槽**：只装一个核心的 GBA 卡带落在第 1 个插槽，不再错位。
- **前盖重建**：换前盖、重建卡面期间 PCB 保持可见。
- **快捷菜单**：网络芯片选择器里保留旧式手动动作。
- **Web mod 操作**：导入、导出、编辑之后 mod 动作界面不再丢失。
## v1.0.35（2026-11-21 构建）
- **首次开机不再弹时区选择**：新卡首次启动直接进主界面；时间交给首次联网的 SNTP 校准，之后也可在设置里手动改。
- **RTC 掉电兜底**：读到的时间早于 2020 时判定为 RTC 掉电，先用固件构建时间顶上，等联网校时或手动设置覆盖。
- **恢复缩略图**：退出游戏、自动存档、后台落盘时，只要截到了图就写恢复缩略图，不再只在游戏没有封面时才写。
## v1.0.34（2026-11-21 构建）
- **设置分类改名**：上一版的「连接」改回「网络」，联机提示与快速菜单文案同步（「网络 → WiFi 连接」「网络服务器」）。
- **mod 文档对齐实现**：按实际行为改正 Web API 参考——`http.request(method, segments, opts)` 的参数形式、`library.write("intro")` 写入 `Info/<平台>/<游戏>.txt`、WebDAV 的 `(profile, path)` 形式、`zip.read` 按条目索引；`README-ZH-CN.md` 同步更新。
- **天马 mod 写入位置**：只把封面写入 `Labels/`，文字与视频写入 `Info/`，与扫描器一致。
## v1.0.33（2026-11-21 构建）
- **删除卡带二次确认**：第一道确认（X）后还要过一层弹窗，弹窗默认停在「取消」，A 才真正删除；提示会一起移除游戏文件、封面与介绍，存档保留。
- **删除确认显示**：确认弹窗在游戏介绍页等场景也能正常绘制，删除失败提示不再被吞掉。
- **联机前关闭金手指**：进入联机自动关闭金手指时给出通知，说明可在游戏菜单重新开启。
- **覆盖层快捷键**：弹窗 / 菜单打开时系统键与自定义 MENU 组合键仍生效，MENU 组合键不会再顺带弹出游戏菜单。
- **卡带传输**：同名文件的重名保持唯一，已完成的传输记录不再被后续扫描清掉。
- **Web 安全与稳定性**：收紧文件路径校验，堵住配置路径绕过；长任务（扫描 / 重算等）改为串行执行；成就、收藏等缓存会随数据变化刷新。
- **Web 界面修复**：修复存档页与按机种背景页的显示问题。
- **云同步 CLI**：`pull` 的数量统计把成就算进去，不再少算条目。
- **措辞统一**：「Web 服务」改为「网络服务器」、「升级」改为「安装」、设置分类「网络设置」改为「连接」、「卡带架」改为「主界面」。
## v1.0.32（2026-11-20 构建）
- **文件夹模式只列真实目录**：去掉「全部」「根目录」两个合成项，只列出真正含 ROM 的子目录；直接放在机种根目录的游戏仍可在普通卡带架看到。记住的目录消失时回到该机种的第一个目录。
- **Web 改动后重建目录**：通过网页增删 / 调整游戏后，文件夹清单会随之重建，不必重启掌机。
## v1.0.31（2026-11-20 构建）
- **文件夹模式标题**：标题卡按文件夹名宽度收缩并居中（350–520px），不再压到状态栏的时钟和电量角落；很长的路径名会按可用宽度自动缩小字号。
## v1.0.30（2026-11-20 构建）
- **游戏详情：成就**：显示该游戏已解锁的成就，超出部分可展开查看。
- **游戏详情：SHA256**：显示 ROM 内容的 SHA256，可一键复制，方便校验版本或对应成就数据。
- **游戏详情：金手指**：可直接上传 `.cht` 文件（≤ 1 MB），也仍可手填路径。
- **前盖新建**：新增「使用已有封面并自动套外壳」，自定义贴纸上传成为前盖操作的主按钮。
- **mod 授权**：新增「一键赋权」，勾选 mod 声明的全部能力后点「保存授权」生效。
- **Web 搜索框**：管理面板内搜索框统一风格，并带清除按钮。
- **日志页**：日志导出移到服务日志之前。
## v1.0.29（2026-11-20 构建）
- **文件夹模式**：卡带架按住 SELECT 进入「文件夹模式」，按目录浏览与搜索卡带；原文件夹消失时会提示并回到「全部」。
- **按机种背景**：Web 可为 GBA / GB / GBC / FC / SFC / MD 分别上传 PNG / JPEG 背景（存于 `linkSlot/Backdrops`），没有时回退到全局壁纸，重启掌机后生效。
- **Web 文件管理**：文件与存档支持搜索，新增文件复制、选择器内新建文件夹、Wi-Fi「忘记网络」；行内操作收进操作面板，扩展包可查看内容并校验最低版本。
- **Web 时钟**：设置页打开期间时钟持续刷新，并可用浏览器时间同步掌机时钟；修正手机端布局。
- **前盖生成**：几种创建方式合并进同一个操作面板。
- **Web 导航**：菜单分区合并，mod 文档独立成阅读页。
- **mod 文档**：文档由单一 Markdown 源生成，阅读页与导出 ZIP 同源，并加了防漂移测试；导出的 AI 提示词带当前构建版本。
- **坚果云 WebDAV 同步修复**：坚果云对已存在文件的 `MOVE` 一律返回 409（不遵守 `Overwrite: T`），此前同一存档第二次同步起必然失败。现在 MOVE 冲突（HTTP 409/412）会自动清理临时文件并改为直接 `PUT` 覆盖，`meta.json` 仍最后提交；MOVE 的其他失败也会清理临时文件，不再残留 `*.linkslot-tmp.*`。
## v1.0.28（2026-11-20 构建）
- **收藏金星位置**：金星内缩，留出上 / 右留白，不再压到卡带外壳边缘。
- **卡带架快捷键**：底部提示恢复为三键版；L2 跳收藏仍可用，只是不再单列一条图例。
- **Web 轮询降频**：状态心跳放宽到 30 秒；网络页离开后停止后台轮询，只在切回页签、用户操作、窗口重新获得焦点时刷新。
## v1.0.27（2026-11-20 构建）
- **收藏金星**：被收藏的卡带在选中时右上角显示金色星星，金星贴图启动时生成一次并复用。
- **L2 直达收藏**：卡带架上按 L2 直接切到「收藏」栏，底部快捷键提示同步加上 L2。
- **开机时区**：首次开机选择器改为从已保存的偏移开始（此前固定 UTC+00:00，新卡确认后时间会慢 8 小时）。
- **时区自动校正**：联网成功后按公网 IP 校正时区；Web 新增「强制校时」开关，默认关闭，设备显式时区优先。
- **mod 能力授予**：`mod.json` / `action.json` 可申请读取、游戏写入与特权能力，授权记录放在 mod 目录之外、在 Web 的 mod 详情页编辑；只有已授予的能力才暴露受限 Web 桥，管理接口保持私有。
- **mod：ROM 管理**：新增 `rom:manage` 高权限，被授权的 mod 可经 Web 桥新增、改名、替换、解压 ROM（`rom/delete` 仍关闭）。
- **mod：前置模板读取**：被授权的 mod 可读取前置编辑器模板与单张前置的元数据。
- **字符串加密**：新增 AES-GCM 加解密（`crypto.encrypt` / `crypto.decrypt`，凭 `crypto:use` 能力），密钥由设备密钥或调用方口令派生；用户口令用设备密钥包裹后持久化，Web 设置页可重设并提示轮换影响。
- **Web 存档上传**：单游戏上传时可选择「即时存档 / 电池存档」，按所选类型和当前机种写入 `States` / `Saves`。
- **Web Wi-Fi 凭据**：可在 Web 只保存 Wi-Fi 凭据而不切换网络，由掌机自己决定何时连接。
- **mod 文档**：Web 可一键导出 mod 文档 ZIP（`API.md`、`AI-PROMPT.md`、`WEB-BRIDGE.md` 与入门模板），文档补齐能力授予与受限桥说明；mods 页去掉重复的日志卡。
## v1.0.26（2026-11-19 构建）
- **Wi-Fi 连接修复**：连接前先结束上一次残留的 udhcpc 客户端、清掉临时扫描控制目录并复位 `wlan0`，解决再次连接时关联失败或拿不到 IP 的问题。
- **Wi-Fi 失败日志**：关联 / DHCP 超时时日志会带出 `wpa_state` 与 `operstate`，便于定位卡在哪一步。
## v1.0.25（2026-11-19 构建）
- **联机图案居中**：热点 / Wi-Fi 联机图案改为水平居中，去掉原来的 24px 左移。
- **桌面版音频修复**：音频流改由唯一的常驻音频线程持有。此前每次进入游戏都新开一条音频线程，第二次进入时 cpal 缓存的 WASAPI 枚举器属于已经结束的线程，音频初始化会崩溃；现在第二次及以后进入都能正常出声。
- **音频设备异常**：设备初始化 panic 会被捕获并报为普通音频错误，不再带崩整个前端。
- **内部清理**：删除未使用的辅助函数、失效的渲染测试与多余导入；测试改用内存音频 sink 启动会话，不再占用真实声卡。
## v1.0.24（2026-11-19 构建）
- **联机角色文字**：上移到 `y=40`，与左上角模式标签更贴近。
- **未连接 Wi-Fi 提示**：创建/加入时显示普通通知卡，不再弹出跳转 Wi-Fi 的二选一弹窗；不进入联机动画。
- **游戏帮助修复**：Wi-Fi 提示不再占用游戏内「快捷键一览」的弹层编号。
## v1.0.22（2026-11-19 构建）
- **GB 掌机风格联机图案**：Wi-Fi/热点 Host 使用葡萄紫机身，Join 使用 DMG 灰白机身；重排十字键、A/B、Select/Start 和扬声器槽。
- **无线握手动画**：选择时屏幕脉冲；Wi-Fi 握手阶段只用光点位移表现，不画连接线；匹配阶段显示路由器呼吸环；已连接后才锁定连接线并显示完成勾。
- **热点脉冲动画**：Host 信号弧逐层展开，Join 虚线扫描弧旋转；匹配阶段呼吸，连接后锁定为实线。
- **Wi-Fi 提示流程**：切换模式不再拦截；只有创建/加入时才检查 Wi-Fi，未连接则提示并跳过动画。
- **联机角色文字**：上移 12px，与左上角模式标签底部对齐。
- **卡带传输图案**：同步使用 GB 风格静态图案，菜单内不播放握手动画。
- **热点频段设置**：网络设置新增「热点频段」，可选 5GHz 优先 / 2.4GHz 兼容；本机不支持 5GHz 时灰掉并自动回退。
## v1.0.21（2026-11-19 构建）
- **FC/SFC/MD 同一 Wi-Fi 联机**：支持 SELECT 切换热点 / Wi-Fi，未联网时先提示连接。
- **联机模式标签**：左上角显示「热点联机 / Wi-Fi 联机」，无框、底部对齐强调竖线。
- **Host/Join 专用图案**：热点与 Wi-Fi 分别有主机、副机图案；Wi-Fi 副机补上 Host 到路由器的暗灰虚线。
- **联机布局统一**：图案整体左移、下移，避开角色文字；底部按键提示保留。
- **卡带传输新界面**：左侧 Host/Join 图案、右侧三项菜单，模式和 SELECT 提示独立显示。
## v1.0.20（2026-11-19 构建）
- **Wi-Fi 联机扩展到 SFC/MD**：FC/SFC/MD 都可通过 SELECT 在「专用热点 / 同一 Wi-Fi」之间切换。
- **未连接 Wi-Fi 提示**：切到同一 Wi-Fi 前若未联网，先弹窗提示并可进入 Wi-Fi 设置。
- **联机模式标签**：联机画面左上角显示「热点联机 / Wi-Fi 联机 / 有线联机 / 无线联机」。
- **Host/Join 图案区分**：热点和 Wi-Fi 模式分别有主机、副机图案；热点用掌机信号，Wi-Fi 用路由器居中。
- **卡带传输图案**：选择创建/加入匹配时显示对应 Host/Join 图案，切换网络时同步变化。
## v1.0.19（2026-11-18 构建）
- **FC 同一 Wi-Fi 联机**：Host 不创建热点、不暂停家里 Wi-Fi；两台掌机连同一个路由器即可发现并联机。
- **SELECT 切换联机方式**：FC 联机菜单可在「专用热点 / 同一 Wi-Fi」之间切换，Host/Join 选择保留。
- **路由器图标**：Wi-Fi 模式联机画面改用路由器图形；GBA 联机保持原热点路径。
- **卡带传输**：同样支持 SELECT 切换热点 / 同一 Wi-Fi，标题显示当前方式。
## v1.0.18（2026-11-18 构建）
- **本作公共成就**：每个 ROM 增加首次启动、本作 1 小时、本作 5 小时、启动 10 次、启动 30 次五个内置成就。
- **设备成就页**：公共成就与 RA 成就合并显示，没有成就扩展包的游戏也能看到公共成就；解锁写入原有每游戏解锁文件，跟随云同步。
- **Web 成就页**：拆分「本作公共成就 / 扩展包成就」两个 tab；公共成就展示 5 张聚合卡，每张下列出激活游戏，支持展开全部。
- **公共成就徽章**：新增 5 枚掌机/沙漏风格徽章，Web 与设备通知共用。
## v1.0.17（2026-11-18 构建）
- **卡带详情动画**：打开改成从卡槽口滑出（窄边 → 展开），关闭改成页面先收回、卡带最后入座；总时长 800ms，1/3 松手继续。
- **深色详情页**：整页纸白改为深色档案卡，浅色文字、强调色进度条、深色按键提示。
- **Web 游戏详情**：改成「概览 / 外观 / 内容 / 操作」四个页签。
- **Web 游玩**：增加「重新开始当前游戏」按钮；P2 数字键支持主键盘和小键盘。
- **Web 前盖**：快速前盖增加「上传图片生成前盖」。
## v1.0.16（2026-11-18 构建）
- **升级修复**：升级脚本改为从 `System/linkSlot/bin` 运行新 CLI；此前 Web 升级会因找不到 `System/bin/linkslot_sync` 报共享库错误并回滚。本版需先用 ADB 安装一次，之后 Web 升级才可用。
- **Web**：扩展包移入「mod与扩展包」菜单，页内双 tab（扩展包在前）；服务日志移到「关于」页最底部。
## v1.0.15（2026-11-17 构建）
- **Web**：「扩展包」从「关于」页移到新的「mod与扩展包」菜单；菜单改名，并在页内新增「扩展包 / mods 列表」两个 tab，扩展包在前且默认打开。
## v1.0.14（2026-11-17 构建）
- **卡带详情动画**：改为「抽出卡带 → 整页滑出」，去掉宽纸带和中心放大；长按 B 缩短到 800ms，页面滑出 1/3 后松手会继续完成。
- **通知**：修复通知显示时长——之前 App 与 Frontend 时钟不一致，5 秒通知实际只显示约 1 秒；现在完整显示 5 秒。
## v1.0.13（2026-11-17 构建）
- **卡带详情动画**：长按 B 改为「抽出卡带 → 抽出说明书 → 沿折线翻开」，去掉原来的翻转和中心放大；卡带保持正面，页面顶边固定向下展开，内容后段淡入。
- **按键**：卡带详情页 X 改为删除，Y 改为查看成就。
- **Web**：服务日志（最后 200 行）和日志级别从「云同步」页移到「关于」页。
## v1.0.12（2026-11-17 构建）
- **成就通知**：普通同步/联机提示不再覆盖成就卡片；多个成就排队显示；解锁通知带 44×44 徽章，完整 5 秒，仅 SELECT 可提前关闭。
- **成就进度**：支持 rcheevos Measured，设备成就页显示 `37/100`。
- **云同步**：成就合并写云端前重读并重新合并（最多 3 轮），降低多设备并发覆盖；从云端补进的成就会弹「云端成就」提示。
- **Web**：成就页支持按游戏名/机种搜索。
- **扩展包**：Web 关于页分组管理、文件夹批量上传。
## v1.0.11（2026-11-17 构建）
- **成就解锁通知**：卡片显示成就徽章（44×44），完整显示 5 秒；RA 成就与内置成就一致，只有 SELECT 可提前关闭。
- **构建可复现**：`card/System/linkSlot` 纳入版本控制，干净 HEAD/CI 构建不再缺 shell/资源/许可证；release workflow 改读 `linkSlot/version.json`。
- **工具拆分**：RA 成就打包工具迁移到独立仓库 `linkslot_tool`（`linkslot-ra`），本仓库保留 `.lsp` 格式规范与安装器。
## v0.9.9（2026-11-12 发布）
- **Web 快速前盖**：游戏详情的前盖区域新增「快速前盖」面板，可一键把当前封面做成保留原外壳的标签贴纸，也可批量添加多张封面；支持完整显示/填满标签，自动创建、自动应用，并保存为可继续高级编辑的项目。快速前盖与高级前盖共用同一个 5 张列表和设备前盖托盘。

## v0.9.8（2026-11-11 发布）
- **前盖编辑器图层缩放与拉伸**：图片/标签图层新增「图层缩放」「横向拉伸」「纵向拉伸」三个 10%–500% 滑杆；整体缩放保持比例，横向/纵向拉伸分别只改变宽或高并保持中心位置；W/H 手改或切换适应方式后自动把当前尺寸设为 100% 基准。

## v0.9.7（2026-11-11 发布）
- **Web 操作按钮层级更清楚**：新增次级按钮样式，用于「新建前盖」「导入前盖」「上传 txt/mp4/epub」「替换 ROM」「重命名」等操作；按钮从透明幽灵样式改为青绿描边/浅底，禁用态也更易辨认。
- **前盖编辑器新增「无封面外壳」**：左侧菜单可直接把当前机型、无封面的裸卡壳作为底层图片加入，方便从空壳开始绘制，不需要先准备外部底图。
- **修复取消选择图片会关闭整个编辑器**：文件选择器的取消事件可能冒泡成 dialog 的 cancel；现在选择图片期间有保护窗口，取消文件选择只回到编辑器，不会关闭前盖编辑窗口。
- **前盖编辑器画布可放得更大**：全屏后按舞台自动适应的缩放上限从 200% 提高到 500%，画布会填满可用区域，不再在 200% 时提前停住。

## v0.9.6（2026-11-11 发布）
- **前盖编辑器支持整窗全屏**：顶部新增「全屏 / 退出全屏」按钮，弹窗扩展到整个浏览器视口并保留左右侧栏；默认弹窗也放大到 1600×1000 / 97vh，最大画布缩放提升到 200%。
- **修复前盖编辑器两侧大片棋盘格**：画布外层不再铺满整个舞台的透明棋盘格，改为一个独立、带内边距和边框的画板；舞台其余区域保持深色，卡带轮廓与画板边框之间留出明确间距。编辑区进一步加宽，左右侧栏收窄。

## v0.9.5（2026-11-11 发布）
- **放大 Web 前盖编辑器工作区**：编辑对话框与中央舞台加宽，画布默认按可用空间自适应放大；画布四周增加 24px 衬垫和可见边框，满版图片不再绘制贴着卡带轮廓的选中框，方便看清卡带轮廓。
- **修复 Web 前盖编辑器缩小后无法再放大**：画布缩放宽度此前被限制在自适应宽度的容器内，而容器又随画布缩小，形成回缩死循环；现在画布按缩放值真实放大/缩小，超出舞台时可滚动查看。
- **修复切回默认前盖后 PCB 仍显示旧前盖**：PCB/核心卡带面的缓存原来只按 ROM stem 识别，旧前盖的异步构建结果可能在新选择之后到达并覆盖；现在请求和结果都携带前盖路径，过期结果会被拒绝并重新构建。补了“默认外壳重新打开 PCB”的回归断言。

## v0.9.4（2026-11-11 发布）
- **重做前盖选择界面**：选中卡带原本被一整块实心主题色矩形盖住，导致“红红的一片”；现在移除选中框/下划线，中央最前面的卡带即当前选择，卡带统一舞台尺寸，补齐名称、`2 / 6` 计数、底部大号按键条和页码。
- 新增前盖选择设计稿 `doc/front-deck-design.md` 与 `doc/front-deck-design.png`。

## v0.9.3（2026-11-11 发布）
- **一键游戏包包含卡带前盖**：单游戏导出/导入现在同时携带 `Fronts/<平台>/<游戏>/` 下的 `index.json`、前盖 PNG 和可编辑项目 JSON；平台合集导出/导入也包含该平台的 `Fronts/`。当前选择仍写入游戏元数据，导入后保持。

## v0.9.2（2026-11-11 发布）
- **PCB 菜单补充前盖提示**：核心/PCB 选择页新增 `X 切换前盖` 提示，与 Y 同步、B 返回、A 确认并列显示；提示随语言切换。
- **修复快速菜单左上角标题不随语言切换**：QuickRow 页面标题的翻译键缺少 `device.quick.title.` 前缀，实际一直显示 key；现在改回完整键，中文显示「设置 / 显示 / 系统」等，英文显示「Settings / Display / System」等。
- **前盖编辑器改为真实卡带轮廓**：编辑器通过 `/api/rom/front/template` 读取当前平台/机型的真实卡带正面图，使用 alpha 作为遮罩；底色、图片、文字和形状只在轮廓内生效，导出 PNG 轮廓外透明，预览仍显示卡带底图。
- **PCB 前盖托盘加入默认外壳**：默认卡带外形固定为第 0 项，始终显示；自定义前盖最多 5 张，托盘最多显示 1 个默认外壳 + 5 张自定义，选择默认外壳会清除 `front_face`。

## v0.9.1（2026-11-11 发布）
- **前盖编辑器收尾**：图层旋转、文字描边、形状填充开关、图层锁定和复制图层；旋转会同时用于编辑预览和最终导出 PNG。
- **卡带前盖 Phase B3 基础能力**：前盖可导出为 `.front.json`（包含合成 PNG 和可选项目 JSON），并可在另一张卡带导入复用；导入会重新校验画布、图层和 5 个上限。
- **卡带前盖 Phase B2**：前盖编辑器新增渐变背景、矩形/圆形/线条装饰、标题/边框模板和「复制前盖」操作；项目 schema 支持 shape 图层，服务端校验新图层与渐变对象。复制前盖会同时复制项目 JSON 和 PNG，仍受每卡 5 个上限。
- **卡带前盖 Phase B1**：Web 前盖编辑器支持固定画布、图层（图片/文字）、拖动/缩放、图层排序/显隐/删除、撤销/重做；项目以 `<id>.json` 保存，导出 `<id>.png` 供设备使用；支持重新打开项目编辑，Phase A 上传图可转成副本编辑。项目 API 带 revision 并发校验。设备端无需改动。
- **卡带前盖 Phase A**：Web 游戏详情新增「卡带前盖」列表，可上传整面前盖（最多 5 张）、切换和删除；上传图会按平台固定尺寸适配，空白保持透明。设备端在 PCB 界面按 X 打开五槽前盖托盘，左右按卡带架手感切换，A 应用，B/X 返回；前盖选择写入游戏元数据，并按 FC/NES 模型过滤。设计稿见 `doc/front-face-design.md`。

- **修复卡带架底部按键提示不跟随语言**：Y「长按同步」、X「检索」、
  B「长按查看游戏介绍」原来只在开机时生成一次；语言切换后现在会随
  `UiFaces` 一起重建为当前语言。英文提示为 `Hold to sync` / `Search` /
  `Hold for game intro`。尚未构建发布。
- **FC 机种新增 NES 卡带模型**：FC 游戏默认仍是 FC 磁碟卡带；可在 Web
  游戏详情里切换 FC / NES 模型。NES 使用竖版灰色卡带和竖版标签窗口，
  模型写入游戏元数据并保留在重命名/同步/重启后。

## v0.9.0（2026-11-11 发布）

- **完整中英双语**：设备端 720×480 UI、Web 管理页、浏览器游玩页和三个自带
  mod（GBAStation ROM 下载、AI 游戏资料补全、旧版元数据迁移）支持
  `zh-CN` / `en-US`。语言在掌机系统菜单或 Web 设置页切换，写入
  `Config/linkSlot/language.txt` 后设备与网页共用。
- Web 管理页的静态骨架与动态文案全部走 `/api/i18n`，共 613 个 `web.*`
  key；浏览器游玩页 44 个 `play.*` key；英文表无中文，key/占位符有测试。
- Web API 的常用错误（路由、写保护、设置、WiFi、浏览器游玩）按设备语言返回；
  mod UI SDK 会把宿主 locale 传给 mod 页面。
- Web 管理页内嵌的 mod 开发长文新增英文版：英文模式显示英文 card，
  中文模式保留原文；两边通过同一个“复制 API / AI 提示词”机制工作。
- 英文模式下，仍未单独翻译的深层 API 错误不再露出中文详情，统一返回
  “Request failed; try again.”；中文模式仍保留详细原文。CLI 自身的同步日志
  仍按 CLI 输出。
- mod 页面新增自己的本地中英对照层，不再要求宿主把整页文案塞进主翻译表。
- **Web 游戏库支持重命名游戏**：改名会同步移动 ROM、电池存档、即时存档目录、
  封面/介绍/视频、攻略、金手指和元数据，并更新最近游玩/收藏引用；重名或
  非法名称会被拒绝。
- **封面编辑器不再画黑色底**：图片未对齐/缩小时，空白区域显示当前卡带颜色，
  保存的 PNG 仍保留透明，设备上会透出卡壳颜色。

## v0.8.8（开发中）

- **Web 双人同屏键盘改为更像两人共用的布局**：
  - 1P：`W/A/S/D` 移动，`J/K/L`（J=B、K=A、L=连发 A），`U/I` 为 Select/Start；
  - 2P：方向键移动，数字键 `1/2`（B/A）、`3/4`（连发 A/B）、`5/6`（Select/Start）；
  - 单人模式仍保留原来的 Z/X、A/S、回车/退格布局；
  - 双人模式仍只支持 FC，手柄仍按连接顺序分配给 1P/2P。

## v0.8.7（2026-11-09 发布）

- **GBAStation ROM 下载 mod（仅 Web 端）**：新增
  `mods/gbastation-rom-sync/`，在 Web 管理页读取 GBAStation `/api/games`，
  用户勾选后按需下载 ROM 到 `Games/<平台>/`；列表阶段不下载。
  支持 GBA/GB/GBC/FC/SFC/MD，支持 `.zip`，不支持 7z/rar 和本机不能运行的机种。
  Web 端新增受控的 `gbastation.*` bridge（`games/start/status/cancel`），
  仍然不写掌机 UI、按键或动作。
- **MD 的 L/R 改为游戏键**：普通 L1/R1 现在直达 MD 的六键 X/Z；
  屏幕铺满/原始比例改为 **SELECT+L1 / SELECT+R1**。
  MD 下 SELECT+L1/R1 不再触发即时读/存档，请用游戏菜单。
  FC/SFC/GB/GBC 的 L/R 显示行为不变。

## v0.8.6（2026-11-09 发布）

- **MD 单机双人联机**：MD 接入 FC/SFC 的 `SingleMachine` 锁步链路，
  两台 H700 跑同一台 MD、各控 P1/P2；MD 的 X/Y 按真实按键直通，
  不再被 FC/SFC 的连发逻辑清掉。**不是 Sega Net Link / 双主机对战线**：
  `genesis_plus_gx` 没有串口或 netpacket 接口。
- **清理 `System/assets/carts`**：删除未再被前端使用的 `cart_sfc.png`、`cart_md.png`、
  `SLOT_SYS_SFC.png`（卡图已编进 slot-ui）；目录保留给用户/铭牌 mod。
  开机时按“尺寸 + SHA-256”删除旧版本残留的 6 张出厂铭牌和这 3 张旧卡图，
  自定义铭牌/图片不动。
- **修复 MD 长按 Y 存档同步报错**：`linkslot` 的 `rom_extensions` 表没有 MD 分支，
  `sync --platform MD` 找不到 `Games/MD` 下的 ROM，直接报错。补上
  `.md/.gen/.smd/.bin`，并加 `discover_rom("MD", …)` 回归测试；
  MD 的 `States/MD/genesis_plus_gx`、`Saves/MD/*.sav` 路径本身是正确的。

## v0.8.5（2026-11-09 发布）

- **新增 MD（Mega Drive / Genesis）机种**：
  - `Platform::Md`、`Games/MD`、`Saves/MD`、`States/MD`；扩展名 `.md/.gen/.smd/.bin`（`.bin` 由目录决定）；
  - 核心 `genesis_plus_gx`（aarch64，按 GLIBC 2.29 重新编译，兼容设备）；
  - 320×224 画面、2× 整数缩放；L1 按比例铺满高度；
  - 默认卡图 `66SLOT_CART_MD.png`，标签窗约 256×206；
  - MD PCB：核心芯片缩小放在左侧插座，中央大凹槽留给游戏名，联网芯片在右上角；
  - Web「添加游戏」和 linkslot 平台表加入 MD。
- **边界**：MD 不参与联机（核心无串口/netpacket）；Web 端只做上传/管理，暂不支持浏览器直接游玩。
- 包内加入 `System/cores/genesis_plus_gx/genesis_plus_gx_libretro.so` 和 `System/licenses/genesis_plus_gx-LICENSE.txt`。

## v0.8.4（2026-11-09 发布）

- **SFC / FC 的 L1 铺满高度**：游戏中按 L1 时保持 256×224 的画面比例，
  把上下黑边收掉，只留左右黑边；不拉伸、不裁切。默认仍是整数缩放的
  `actual`，按 R1 回到原始比例；GB/GBC 的 L1 拉伸和 GBA 全屏保持不变。
- **SFC PCB 的核心名称**：卡槽 socket 和核心芯片不再显示「SFC 模拟器」，
  改为实际核心名 **`supafaust`**。
- **最近游玩 / 收藏也统一大字号**：`slot_back_recents.png` /
  `slot_back_favorites.png` 不再随包提供，所有合集卡槽默认都使用内置铭牌；
  玩家自备同名 PNG 仍可覆盖。
- **SFC 屏幕遮罩**：`M → 画面 → 遮罩` 新增「SFC 遮罩」，读取
  `Overlay/SFC/*.png`，选择保存为 `Config/linkSlot/slot.state` 的 `sfc_mask`；
  FC / GB / GBC 遮罩保持不变。
- 每局模式继续写入 `Config/linkSlot/video_mode.txt`，没有新增配置格式。

## v0.8.3（2026-11-09 发布）

- **Web 端「添加游戏」支持 SFC**：机种下拉框新增 `SFC · Super Famicom / SNES
  （.sfc / .smc / .fig）`，游戏库平台筛选也新增 `SFC`；上传读写、替换 ROM、
  合集导出/筛选都复用现有平台逻辑。
- **修复 SFC PCB 的核心位置**：单核主板的芯片腔位表 `CAVITIES` 少了 SFC 一行，
  SFC 打开 PCB 时 socket/核心芯片退回 `(0,0,0,0)`，跑到板子左上角。SFC 复用 FC
  板图，现在使用与 FC 相同的腔位，并加了回归测试。
- **默认卡槽铭牌统一字号**：GBA/GB/GBC/FC 也不再随包提供 `slot_back_*.png`，
  与 SFC 一样默认使用内置的大字号蚀刻铭牌；玩家自备 380×44 PNG 或铭牌 mod
  仍可覆盖。v0.8.3 包已按此重新打包。
- 浏览器游玩仍只支持 GBA / GB / GBC / FC（缺 snes9x wasm 核心），SFC 只做上传/管理。

## v0.8.2（2026-11-09 发布）

- **修复 SFC 版本开机卡死**：`App` 的合集贴图表（`collection_overlays` /
  `collection_slot_back`）仍按 6 个合集分配，而 SFC 加入后
  `CollectionKind::ALL` 已是 7 个。开机 `upload_boot_faces` 遍历到 SFC 时数组越界
  panic，进程停在开机画面。现在表长直接从 `CollectionKind::ALL.len()` 派生，
  并加了启动路径回归测试；v0.8.0 / v0.8.1 的卡开机画面都是这一个原因。
- 包含 v0.8.1 的全部 SFC 双人联机功能（SFC 主机 1P / 副机 2P、状态+SRAM 过线、
  联机菜单放开、跟随换卡、SFC 存档同步）。
- **SFC 卡槽铭牌不随版本包提供**：`System/assets/carts/slot_back_sfc.png` 留给玩家替换，
  缺省使用内置铭牌；需要自定义时把 380×44 PNG 放到卡的该路径（或装铭牌 mod）。
  v0.8.2 包已按此重新打包。

## v0.8.1（2026-11-09 发布，已废弃）

- **SFC 双人联机**（照 FC 的「单机双柄」线缆路径，不依赖核心串口）：
  - 游戏菜单里的「联机」不再是「联机（暂不支持）」；SELECT+M 与菜单行都能进入
    创建/加入联机，复用 FC 的会话页、角色交换、断开与重连逻辑；
  - 线缆协议新增 `Pairing::SingleMachine`：主机先把存档状态 + SRAM 发给副机，
    之后双方按 3 帧延迟锁步交换手柄掩码；**主机 = 1P，副机 = 2P**；
  - SFC 的 A/B/X/Y/L/R/START/SELECT 全部在线缆掩码内；
  - `root::DIRS` 补 `Games/SFC`、`Labels/SFC`、`Saves/SFC`、`States/SFC`；
  - `linkslot` 同步平台表补 `SFC` / `supafaust`，SFC 存档可以正常同步。
- 构建改为 release（与 v0.7.x 一致）；但 v0.8.1 包仍因合集表越界而卡开机画面，
  **请使用 v0.8.2**。

## v0.8.0（已发布）

- 版本号提升到 **0.8.0**，作为多机种扩展的里程碑。
- SFC（Super Famicom / SNES）集成方案设计完成：
  - 新增 `Platform::Sfc`（256×224 画布，`.sfc/.smc/.fig`）；
  - 新增 `Core::Snes` → **supafaust**（参考项目同款，ARM 上比 snes9x 轻）；
  - 卡带/背标/架子铭牌/背板/介绍页按 SFC 实物比例（240×165 基准，A 面 1.4521）；
  - Web 端增加 snes9x 浏览器游玩核心，linkSlot 平台表增加 `SFC => sfc/smc/fig`；
  - 详见 `workdoc/note/sfc-integration-design.md` 与设计图。

> 本文件前半部分记录 linkSlot 中文定制版的版本；上游 Slot 的原始变更记录从 1.6.0 开始保留在下方。

## v0.7.32（未发布）

- 省电优化（第一批，低风险项）：
  - **Web 状态接口缓存**：`/api/status` 和 `/api/network` 的 Wi-Fi 探测（fork `wifi`
    脚本）与存储统计（遍历 `States/`、`Saves/`）改为 **10 秒 TTL 缓存**；
    管理页每 5 秒轮询时不再每次都起 shell、扫全卡；
  - **音频释放窗口 3s → 15s**：浏览架子/菜单时，UI 音效不再每次静音 3 秒就关闭、
    下一个音效又重新打开 codec/功放（减少反复上电和咔哒声）。
  - 电量轮询保持 1 秒（插线后的反馈要及时，读取开销本身很小）。
- 下一步（改动较大，单独做）：静止画面降帧/脏帧渲染。

## v0.7.31（未发布）

- 抽出的说明纸长度改为**跟随背标高度**（约 1.05 倍标签高，最少 40px）：
  - 之前按背标上方的空白算（`ly * 0.85`），GB/GBC/FC 的背标位置靠下，
    抽出的纸几乎占满整个背板，显得不自然；
  - 现在 GBA 约 78px、GB 约 82px、GBC 约 76px、FC 约 80px（美术像素），比例协调；
  - 动画节奏、抽纸方向不变。

## v0.7.30（未发布）

- 背面贴纸上的「说明纸边」从标签下缘挪到**上缘**，和新的抽纸方向一致：
  纸边从背标上方露出来，抽纸动画也从这里向上抽出，再展开成介绍卡片。

## v0.7.29（未发布）

- 抽纸起点改成**从背标背后向上抽出**，不再从卡带下缘冒出来：
  - 纸张底边贴在背标上沿，向上生长，看起来像从背标背后被抽出来；
  - 纸画在卡带背面之上，上缘圆角、顶部在外壳上投一条软阴影，
    底部加一条“口袋”线；
  - 展开起点也随之改为这张纸的位置（背部偏上），不再从卡带下方开始；
  - 节奏不变：停 120 → 翻面 600 → 停 60 → 抽纸 200 → 停 60 → 展开 160（共 1.2 秒）。

## v0.7.28（未发布）

- 长按 B 的整体时长拉到 **1.2 秒**（进度条也按 1.2 秒填满）：
  - 停 120ms → 翻面 **600ms**（侧面停约 78ms）→ 背标停顿 60ms →
    抽纸 200ms → 停 60ms → 展开 160ms；
  - 翻面仍然是接近匀速 + 侧面停顿，配合更长的总时长，转动更从容。

## v0.7.27（未发布）

- 翻面动画可读性优化：
  - 按下后先停 **100ms** 再开始翻转（画面不动，进度条已经在走），
    让用户知道“长按已经生效”，而不是一按就突然转；
  - 翻面改为接近**匀速**：原来 ease 让中段加速、峰值角速度太快；
  - 转到**侧面时停约 65ms**（`flip_turn` 分段映射），能看清卡带正在翻面；
  - 其余节奏相应收紧：背标停顿 50ms、抽纸 170ms、停 50ms、展开 160ms；
  - 总时长仍是 1 秒：停 100 → 翻面 470 → 停 50 → 抽纸 170 → 停 50 → 展开 160。
- 如果实机还觉得快，把总时长拉到 1.2 秒、翻面 600ms 是最直接的下一个档位。

## v0.7.26（未发布）

- 长按 B 改为**按下即开始翻面**：去掉原来的 120ms「卡带抬起 + 微倾」预备动作，
  频繁短按 B 时不会再反复抬起/回弹，看起来像卡带一直抖动；
- 新的 1 秒时间线：翻面 480 → 停顿 50 → 抽纸 220 → 停 70 → 展开 180；
- 进度条仍在按下时开始、1 秒填满；未满 1 秒松手仍会反向收回，但只剩翻面本身，
  不再有抬升/倾斜。

## v0.7.25（未发布）

- 抽纸动画优化：
  - **遮挡关系**：先画纸条、再画卡带，纸真正从卡带背后抽出来，外壳挡住上半段；
    卡带下缘在纸上投一条 3px 的渐变阴影；
  - **纸的细节**：下缘圆角、上沿折痕线、左右 1px 纸边高光、横线只在露出部分绘制；
  - **节奏**：抽纸 220ms（ease-out），完全抽出后停 70ms 再展开；
  - **展开方式**：不再从纸条位置整体放大，改为以纸的上沿为折页向上展开
    （顶边先上移、底边随后到位，180ms），像翻开一页说明书；
  - 总时长仍是 1 秒：抬起 120 → 翻面 360 → 停顿 50 → 抽纸 220 → 停 70 → 展开 180。
- 新增 `unfold_intro_draws` 替换原来的整体缩放变换。

## v0.7.24（未发布）

- 修复「同步动画期间取消后卡带消失」：
  - 同步完成后的 Settling 停顿阶段，原本任意按键会直接跳到 Idle，
    但没有弹走槽里的网络卡带（`sync_card` 仍为 Some）；
  - 绘制架子时 `card_away = sync_insert.is_some() || sync_card.is_some()` 会
    一直隐藏选中的卡带，于是重启前再也看不到它；
  - 现在 Settling 阶段按键会先进入正常的 Ejecting 流程（把网络卡带弹出、
    再显示结果并回到 Idle）；Connecting 阶段取消也会清掉已插入的卡；
  - 新增回归测试：跑到 Settling 后按键，等动画结束，选中的卡带必须重新画出
    （去掉修复时该测试会失败，已验证）。
- 日志分析：设备上最后一次云同步在 16:46:44 以 noop 完成（`sync result=noop`），
  之后没有新的同步记录，和“在完成动画里按键取消后卡带不再出现”的现象一致。

## v0.7.23（未发布）

- 真正冲突的导航标题在 v0.7.22 已经关掉，所以把之前撤掉的两处恢复：
  - 介绍页期间**卡槽里的白字铭牌重新显示**（v0.7.19 的隐藏撤销）；
  - 介绍卡片顶部**恢复游戏标题**（深墨色单行 + 发丝分隔线，正文/视频下移），
    v0.7.21 的移除撤销；标题仍是纸上深墨字，不会出现白字看不清的问题。

## v0.7.22（未发布）

- 找到「介绍页上那行白色游戏名」的真正来源：架子顶部的**导航标题**（frontend 在
  `Phase::Shelf` 时把 `rom_title` 画成 664×76 的白字标题，压在纸页上方）。
  - `navigation_visible()` 在 `game_intro` 打开期间返回 false，导航标题不再绘制；
  - 取消/关闭介绍后，标题随架子一起回来；
  - 新增测试：打开预览/正式打开时导航标题都不可见，关闭后恢复。

## v0.7.21（未发布）

- 介绍卡片**不再显示游戏标题**：白色标题贴在纸色页面上看不清，干脆去掉：
  - 移除 v0.7.16 加的卡片标题栏（标题纹理、发丝分隔线），正文从页面顶部开始；
  - 正文开头保留原样——不再为了“避免两个标题”删掉首行；
  - 卡片内容只剩正文 +（有则）演示视频 + 底部 B/Y 提示；
  - 架子上的选中卡带、卡槽铭牌在介绍页期间本来就已经隐藏。

## v0.7.20（未发布）

- 介绍页补上「**抽出纸条 → 打开**」的动画，不再是背标直接放大成卡片：
  - 背标停顿后，一条纸色舌片从背标下缘滑出（160 ms），带描边和横线；
  - 舌片完全滑出后才展开成说明卡片（210 ms），放大起点改为**舌片矩形**而不是整张贴纸；
  - 整段仍是 1 秒：抬起 150 → 翻面 420 → 停顿 60 → 抽纸 160 → 放大 210；
  - 关闭或提前松手时按相反顺序收回：卡片缩回舌片 → 舌片滑回背标 → 翻回正面。

## v0.7.19（未发布）

- 打开游戏介绍时**隐藏卡带架上印的机种标题**：卡槽的铭牌（那张写着 `GBA` 的白字贴纸）
  原本会留在纸页下面，白字和纸色接近，看着像没藏干净的标题；
  现在介绍页期间用没有铭牌的空槽（`draw_empty_slot_with(None)`），
  架子和卡带架世界仍在，但机种铭牌不再出现；
- 关闭/取消介绍后铭牌随正常架子一起回来。

## v0.7.18（未发布）

- 长按 B 改成和长按 Y 一样的节奏：**按下即开始动画，进度条与动画并行，整段 1 秒**：
  - 按下 B 立刻进入预览：卡带抬起 150 ms → 翻面 420 ms → 背标停顿 110 ms →
    纸页抽出并放大 320 ms，合计正好 1000 ms；
  - 进度条不再延迟 120 ms，从按下就开始、1 秒填满，和卡片展开同时结束；
  - 未满 1 秒松手：整段动画反向播放（260 ms）后丢弃预览，不进入介绍页；
  - 满 1 秒：介绍页正式打开（可松手阅读、滚动），按 B 仍反向 420 ms 关闭；
  - 预览期间滚动/Y 删除等操作不响应，避免在动画中途误触。

## v0.7.17（未发布）

- 说明卡片**不再重复卡带上的封面贴纸**：那张贴纸就是架子上的游戏标题画，
  白字标题贴到纸色卡片上会糊在一起，现在直接从介绍页去掉；
  - 卡片只保留深墨标题栏 + 正文（+ 演示视频，如果有），正文宽度从 300 恢复到 576；
  - 封面纹理不再创建，`GameIntroFaces.cover` 保持为空；
  - 架子上选中的卡带在介绍页打开时本来就已经隐藏，这次把卡片里的同一张图也去掉。

## v0.7.16（未发布）

- 说明卡片加**标题栏**，解决白色标题看不清的问题：
  - 卡片顶部用深墨色印出游戏标题（单行、按宽度自动缩字号），下面一条发丝分隔线，
    正文/封面/视频整体下移；标题和正文同色，永远落在纸面上；
  - 封面和视频区加一层浅投影 + 1px 深墨描边，白字盒绘、亮色画面不再和纸面糊在一起；
  - 读介绍时若正文第一行只是重复卡带标题（含 `《》` 等标点差异），自动去掉这一行，
    避免卡片上出现两个标题；
  - 新增测试：标题首行去重后正文仍完整。

## v0.7.15（未发布）

- 卡带背面改用**这张卡带自己的颜色**：`GameIntro` 记录 `slot_ui::shell_for(cart).colour`
  （和正面贴图同一份颜色，包含用户在 Web 端设置的「卡带颜色」和按卡带代码/版本推导的
  默认色），背面外壳、分模线和螺丝印都从它派生明暗，不再用固定的机种颜色；
- 背标、纸边、条码等印刷内容不变；新增测试：同一机种传两种颜色，背面外壳像素必须不同；
- 设计稿与实际渲染图更新为「同一红色外壳的四种卡带」，说明背面颜色跟随卡带颜色。

## v0.7.14（未发布）

- 长按 B 看介绍的两处实机反馈修正：
  - **背标序列号去掉 JPN**：`AGB-CONTRA` / `DMG-CONTRA` / `CGB-CONTRA` / `HVC-CONTRA`；
  - **FC 背标位置修正**：FC 的贴图此前按 85% 显示尺寸（306×254）生成，而背标坐标写在
    360×299 的美术坐标系里，导致背标偏大、偏右；现在 `intro_back_face` 用美术尺寸
    （新增 `slot_ui::cart_art_box`），合成器再整体缩到 85% 显示，背标比例与位置
    和设计稿一致；卡片放大的起点矩形也改用美术尺寸换算；
  - 设计稿与实机渲染图同步重出（`workdoc/note/intro-back-each-platform.png`、
    `intro-back-rendered.png`）。

## v0.7.13（未发布）

- 长按 B 看介绍：背面重做 + 卡片统一纸色（方案 A）：
  - **背面不再是整面正文**：每种卡带（GBA / GB / GBC / FC）用各自外壳颜色和真实比例，
    上面只放一枚小背标——游戏名、条码、`AGB-XXX-JPN` 序列号、区域、一行「内含说明书」，
    背标下缘露出说明纸边；实测背标占背板 5%–45%，其余都是外壳；
  - **说明卡片改成纸色**：背标、纸边、卡片共用同一纸色（`#EAE5D7`），正文/标题/滚动条
    改深墨色，B/Y 键提示改成深色键帽 + 纸色键字；视频仍是深色内嵌小屏；
  - **放大起点改成背标矩形**：卡片从背标处展开，而不是从整张卡带放大，
    看起来是“从卡带里抽出说明书”；
  - 新增单元测试：四种卡带的背标比例、纸色像素、外壳不被整面涂纸，
    并支持 `SLOT_DUMP_INTRO_BACKS=1` 导出实际纹理 PNG 供设计核对。

## v0.7.12（未发布）

- 长按 B 的翻面动画按实机反馈调慢并拆成三段，不再同时进行：
  - **翻面 420 ms**（原来 200 ms），并用 ease 让卡带在侧面附近减速、落位更稳；
  - **停顿 110 ms**：背标完全转向玩家，先让人看清「翻过来的是一张贴纸」；
  - **放大 320 ms**（原来 240 ms，且和翻面重叠）：背标再展开成说明卡片；
  - 合计 850 ms（原来 440 ms），关闭反向 420 ms；三段的进度仍然可以从任意点反向播放；
  - 放大阶段背标继续垫在卡片下面，卡片生长时不会出现一帧“标签消失”的空档。

## v0.7.11（未发布）

- 卡带架「长按 B 看介绍」加了完整的物理反馈，不再是 500 ms 里毫无反应、然后突然弹窗：
  - **按住期间**：选中的卡带立刻抬起 8px、微倾 1.5°，120 ms 后卡带下方浮出一条细进度条
    （和长按 Y 同风格，但更细），进度按 0→500 ms 线性填充；
  - **到达阈值**：卡带绕竖轴翻面（水平挤压，200 ms）——正面压成一条边，背面是一张贴纸：
    当前主题字体栅格化的「游戏介绍 + 摘要」，金色外壳边 + 纸面 + 印刷横线；
  - **展开**：背标从卡带位置放大到中央说明卡片（240 ms），卡带架作为背景被压暗，
    卡片里的正文、封面/演示视频、滚动条都照旧；
  - **关闭**：按 B 反向播放（卡片缩回背标 → 翻回正面 → 卡带落架，200 ms）；
    翻面途中按 B 从当前进度收回，不会先闪一下整张卡片；
  - 没按满就松手：卡带落回，不弹卡片。
- 背标是前端按当前主题字体现栅格化的一张纹理，随卡片一起释放，不需要新美术资源。

## v0.7.10（未发布）

- 开机提速（按 v0.7.4 设备日志的时间线）：
  - **库扫描提前**：确定存储卡根目录后立即在线程里开始 `scan`，与 EGL/compositor
    初始化并行，`App::boot` 到扫描这一步时直接 join 结果。
    日志里扫描占 373–398 ms，正好压在首帧关键路径上，现在被完全移出；
  - **首帧提前**：compositor 就绪（约 +1.0 s）就先画一帧开机 logo（读
    `Config/linkSlot/bootlogo.bmp` 或 `System/assets/bootlogo.bmp`，和固件显示的是同一张图），
    随后才构建书架；`SLOT_BOOT_MARKER` 也在这一帧写下，启动器不用等到书架出来；
  - **启动器轮询 1 s → 0.2 s**（不支持小数 sleep 的 shell 自动退回 1 s），
    首帧标记最多再晚 0.2 s 被发现。
- 顺带修复：日志导出 zip 的中央目录少 2 字节（外部属性）、四段式滤镜 preamble
  未剥离导致滤镜从未生效（见 v0.7.9 条目）。

## v0.7.9（未发布）

- 修复导出的日志 zip **标准工具打不开**的问题：中央目录少了 2 字节
  （外部属性本应 4 字节，写成了 2 字节），后面的条目全部错位；
  新增用 `zip::ZipArchive` 真实解析的回归测试。
- 修复四段式 CRT 滤镜**从未生效**的问题：RetroArch 的 `#pragma parameter "…"`
  被原样喂给 GLSL 编译器，驱动报 `Unknown character '"'(34)` 后回退成无滤镜画面；
  编译前先剥掉 pragma 行（参数本来就走 uniform 传入），并加单元测试。
- 开机日志分析（`Logs/slot.log`，568 个游戏）与优化建议见提交说明。

## v0.7.8（未发布）

- Web 游戏详情页直接展示**游戏介绍正文**：
  - 新增 `GET /api/rom/intro`：按元数据行 / `Labels/<机种>/<名字>.txt`（支持子目录）读取，
    输出 UTF-8 文本 JSON，1MB 上限，非 UTF-8 字节按替换字符显示；
  - 详情弹窗里「游戏介绍」下面多一块可滚动的正文区域；没有介绍时整块隐藏；
  - 上传新的 `.txt` 后预览立刻刷新，不需要重新打开弹窗；
  - 读取失败（比如文件被删）静默隐藏，不影响其它详情内容。

## v0.7.7（未发布）

- 修复 Web 游戏库封面加载慢：
  - 原来**每张封面请求都会整库扫描一遍**（`cover` 调 `find` → `collect` → `scan_quiet`），
    一屏 40 张封面就是 40 次全库扫描；改成直接解析 `Games/<机种>/<路径>`，
    用元数据行 + 常规 `Labels/…` 路径（含子目录）定位封面，不再扫描；
  - 封面响应加 **ETag**，浏览器带 `If-None-Match` 时返回 **304**，不重新读卡上的 PNG；
  - 缓存策略改成 `private, no-cache`：每次都校验但不会重复下载大图
    （封面替换后 URL 不变，不能盲目缓存一天）；
  - `/api/roms` 的游戏列表加 **5 秒缓存 + 变更代次**，页面写入时立即失效，
    避免每次打开/切换都重扫全库。

## v0.7.6（未发布）

- FC 双人补齐手柄：
  - 双人模式下，手柄 1 = 1P、手柄 2 = 2P（EmulatorJS 按连接顺序分配，我们只保证 2P 有完整按键映射）；
  - 单人或没开双人时，第二个手柄不会误控 1P（无第二玩家映射，输入直接丢弃）；
  - 输入面板新增「手柄 1 → 1P，手柄 2 → 2P」状态行，连上手柄才出现，断开时顺带松开所有按键；
  - 实测：双人模式下 2 号手柄按键落到 player 2，1 号手柄落到 player 1；关掉双人后 2 号手柄不再产生输入。

## v0.7.5（未发布）

- FC 支持**双人同屏**：
  - 输入面板里多一个「双人同屏（FC）」开关（只在 FC 游戏里出现），设置会记住；
  - P1 保持默认（方向键 + Z/X + 回车/退格），P2 为 W/A/S/D + J = B、K = A、U = Select、I = Start；
  - 开双人时会临时移除 P1 键盘表里与 P2 冲突的键（a/s 以及 j/k/i 的右摇杆映射），
    避免一次按键同时驱动两个玩家；
  - 手机端虚拟手柄仍只对应 1P；手柄支持取决于 EmulatorJS 的分配。

## v0.7.4（未发布）

- 浏览器游玩加入 **FC（Famicom / NES）**：
  - 内嵌 `fceumm-legacy-wasm.data`（约 1 MB，GPL-2.0，许可证见 `licenses/fceumm-GPL-2.0.txt`）；
  - 按 `Games/FC/` 自动选 FCEUmm（系统名 `nes`）；
  - 存档照旧自动读写到 `Saves/FC/<游戏>.sav`，与掌机上的 FCEUmm 存档同一格式；
  - 游戏详情入口对 GBA / GB / GBC / FC 全部可用。

## v0.7.3（未发布）

- 浏览器游玩扩展到 **GB / GBC**：
  - 按 `Games/<机种>/` 自动选核心：GBA → mGBA，GB/GBC → Gambatte；
  - 内嵌 `gambatte-legacy-wasm.data`（约 950 KB，GPL-2.0，许可证已放 `licenses/gambatte-GPL-2.0.txt`）；
  - 顶栏机种徽标、存档路径（`Saves/GB/<游戏>.sav`、`Saves/GBC/<游戏>.sav`）都跟着机种走；
  - 游戏详情里的「在浏览器游玩」对 GB/GBC 同样可用；FC 仍不可用（返回 400，需要 fceumm 的 wasm 核心）；
  - 电池存档依旧无感读写。

## v0.7.2（未发布）

- 浏览器游玩的电池存档改成**全自动**：
  - 去掉右侧「存档」面板、顶栏常驻状态和暂停菜单里的「写回存档」按钮；
  - 进入自动读取、离开/暂停/切后台自动写回、每 5 分钟兜底写回；
  - 顶栏状态只在读/写的那几秒出现，成功后自动隐藏，只有失败时（比如冲突）才一直显示。
- 修复**写回一定失败**的问题：存档指纹是十六进制字符串，页面里用 `Number()` 解析后变成 `NaN`，
  于是每次都带错指纹、服务端一律 409。现在指纹按原样字符串传递。
- 「注意」里补一句“电池存档自动读取、自动保存，不用手动操作”。

## v0.7.1（未发布）

- 修复浏览器游玩时方向键“按一下就一直跑”的问题：
  - 丢 keyup 的几种情况现在都会兜底：窗口失焦、切到后台、暂停、页面关闭时，把所有手柄按键**全部松开**；
  - 触屏方向键被浏览器取消（滚动/来电等 `pointercancel`、`touchcancel`）也会全部松开；
  - 按键事件落在游戏区域之外（比如刚点过右侧面板按钮）时会**转发给模拟器**，不再需要先点一下画面；
  - 从暂停菜单继续时自动把焦点还给游戏画面。

## v0.7.0（未发布）

- **Web 管理页可以在浏览器里直接游玩 GBA**（`/play?rom=Games/GBA/…`）：
  - 模拟器跑在访问者的浏览器里，设备只当文件服务器，不占设备 CPU；
  - 内嵌 EmulatorJS 4.2.3 + **非线程** mGBA 核心（约 1.5 MB，`play_data/`）：
    局域网是普通 HTTP，`SharedArrayBuffer` 不可用，线程版核心起不来，所以固定非线程版；
  - 页面按设计稿：顶栏（返回 / 游戏名 / 存档状态 / 设备地址）、整数倍放大的画布、
    右侧存档/速度/画面/输入面板、底部键位提示；手机竖屏显示触屏按键；
  - 暂停菜单（P / Esc）：继续、写回存档、重启、退出；
  - 存档进出都走设备自己的 `Saves/<平台>/<游戏>.sav`：
    - 进入时拉取存档，退出/暂停/每 5 分钟写回；
    - 写回前把旧存档备份成 `.sav.bak`；带**内容指纹**冲突检查，
      设备上存档在浏览器打开后被改过就拒绝写回并提示（用指纹而不是时间戳，
      避免同一时间片内的两次写入判不出来）；
  - 新接口 `GET /api/play/rom`、`GET/PUT /api/play/save`：
    只接受 `Games/<机种>/<文件>`，写回需要 `X-Slot-Web` 头且设备可写；
  - 游戏详情里新增「在浏览器游玩」按钮（GBA 可用，设备只读/占用时置灰）；
  - 首次进入需要把 ROM 传到浏览器（局域网 16 MB 约 3–8 秒），核心文件当天内复用缓存。

## v0.6.92（未发布）

- 修复 Web「添加游戏」上传到 100% 后要卡半分钟才结束：
  - 原来是写盘后立刻做「整库查重」+「整库重扫」：查重会把所有**同尺寸**的 ROM 全部读一遍算哈希，GBA 一堆 16/32MB 的镜像加起来就是几十秒；
  - 查重改成先查元数据缓存里的 SHA（一次 SQL 查询），只对「同尺寸且还没算过哈希」的行补算，并限制在 32MB / 4 个候选以内；
  - 写完不再整库重扫，直接用刚写入的文件信息补元数据（SHA、大小、时间戳），其它字段留给设备自己扫描补全；
  - 上传完成后界面立刻继续，不再停在 100%。

## v0.6.91（未发布）

- 修复货架（最近游玩 / 收藏）里当前卡带被右侧卡带压住一角：
  - 不同机种卡带宽度不同，邻居按自己的宽度站位会压到当前卡带（GB 站到 GBA 右边时会重叠约 30px）；
  - 头像原先按从左到右的顺序画，右边的卡带后画就盖住了当前卡带；
  - 现在按「离屏幕中心越远越先画」的顺序绘制，当前卡带永远在最前面。

## v0.6.90（未发布）

- 修复云同步界面里 FC 卡带被横向拉伸：
  - 同步舞台左侧的「源卡带」原来是写死的 188×104（1.81，GBA 的形状），FC 卡带 1.20 放进去就被拉宽；
  - 现在按卡带自己的比例放进这个位置，底部对齐原来的基线，卡带居中；
  - GB/GBC 的竖卡也不再被压扁。

## v0.6.89（未发布）

- Web 封面上传可以整图不裁切：
  - 缩放滑块下限从 100% 放宽到「刚好装下整张图」的比例，也可以直接点新按钮「整图显示」；
  - 选「整图显示」后封面按 contain 输出，图片完整保留，多出来的边用底色填充；
  - 默认行为不变（填满 + 居中裁剪），旧的 100% 仍然是「填满」。
- 背景：FC 封面框 592×404（1.47），玩家手里的盒子+卡带+画面合成图多为 4:3（1.33），以前会被上下裁掉约 9%。

## v0.6.88（未发布）

- 修复云同步结束后，卡带弹出瞬间屏幕闪一下的问题：
  - 结果横幅之前会在弹卡后重新铺一帧全黑再淡出，看起来就是闪一下；现在弹卡后的结果不再铺黑，直接显示在货架上；
  - 弹卡动画自己的 28% 暗幕原来是最后一帧硬切掉，也会造成亮度跳变；现在在弹卡最后 45% 时间里淡出；
  - 错误、取消这类「不弹卡直接出结果」的路径保持原来的淡入。

## v0.6.87（未发布）

- FC 卡带在货架/插卡动画里按 **85% 等比**显示（360×299 → 306×254）：
  - 只影响显示尺寸，卡带美术、贴纸位 296×202、网页封面输出都不变；
  - 缩小后高度仍比 GBA 的 202 高一截，但不会把整屏占满；
  - 坐下尺寸不变（240×199），插进卡槽后的大小和之前一致。

## v0.6.86（未发布）

- FC 卡带按真实卡带贴纸的比例重做：
  - 贴纸位 296×144（2.06）→ **296×202（1.47）**，和玩家手里的卡带贴纸（1.46）一致，导入时不再上下裁掉 29%；
  - 卡带 360×241（1.49）→ **360×299（1.20）**：沿用上游 `cart_fc.png` 的金色外壳，只把贴纸带那一截拉高，其余像素原样保留；
  - 坐下尺寸 240×161 → **240×199**，插卡动画里不会被压扁。
- FC 板图（换核心页）跟着加高：
  - `board_fc.svg` 240×160 → **240×200**，画布 372×248 → **372×310**；
  - PCB 10–230 × 10–172、三个插座 y 34–78、铭牌 92–136、60 针 161–170（贴到底边）、散热孔第二排 y 148；
  - 芯片/插座贴图不变，px/unit 比保持，像素尺寸自动不变；
  - 云存档芯片位置 (182,88) → (182,108)，铭牌文字位置同步。
- 开盖/合盖动画适配新尺寸：盖子静止位置 144×96 → **144×120**，滑出行程按卡带高度算（FC 约 100px，不再用 GBA 的 67px）。

## v0.6.85（未发布）

- 游戏攻略记住阅读位置：
  - 关闭攻略时把页码写进该游戏的卡带元数据（`extra.guide_page`），只在关闭时写一次，翻页不写卡；
  - 下次打开该游戏攻略直接回到上次那一页，静默续读；
  - 攻略页脚新增「Start 从头」，按一下回到第 1 页并保存；
  - 换了更短的攻略文件时页码自动收敛，不会越界。

## v0.6.84（未发布）

- Web 游戏库新增「添加游戏」：选机种 → 选 ROM → 上传 → 直接出现在库里。
  - 新接口 `POST /api/rom/add?platform=&name=`，目录、扩展名与去重都由设备决定；
  - 机种：GBA（.gba）、GB / GBC（.gb、.gbc）、FC（.nes）；
  - 文件落到 `Games/<机种>/`，上传后立即写入卡带元数据并刷新游戏库；
  - 同名文件、相同内容的 ROM、跨目录路径都会被拒绝；
  - 进度显示在新弹窗内部（与详情页上传一致），不是全屏遮罩。

## v0.6.83（未发布）

- 游戏详情「导出游戏包」：
  - 不再包含存档与即时存档（`Saves/`、`States/`），只带 ROM、封面、介绍、视频、攻略、金手指和元数据；
  - 包名改为游戏名，例如 `龙珠大冒险.zip`（原来是 `linkslot-game-gba-...-时间戳.zip`，中文名还会被替换成下划线）；
  - 点一次按钮就下载：打包完成后浏览器直接开始下载，不需要再点「下载合集」；
  - 平台整体导出保持原样（完成后仍显示下载链接）；
  - `Exports/*.zip` 的下载上限放宽到 256MB，ROM 加演示视频不会再被 64MB 上限挡住。

## v0.6.82（未发布）

- Web 游戏详情里的上传进度改成弹窗内进度条：
  - `<dialog>` 属于浏览器 top layer，原来那个全屏进度遮罩永远压在它下面，替换 ROM / 上传介绍 / 视频 / 攻略时看不到进度；
  - 现在进度条画在详情弹窗顶部（滚动时保持可见），显示标题、文件名、百分比与进度；
  - 上传途中关掉弹窗会自动退回全屏遮罩，进度不会消失；
  - 页面级上传（版本包、存档、文件浏览、合集）仍用原来的全屏遮罩。

## v0.6.81（未发布）

- 云同步的开关机动画改成和插卡开游戏同一套曲线：
  - 开头是一条 2px 亮线，宽度在前 12% 内铺满，再从中线向上下撑开；
  - 沿用 `slot-gfx` 的 `screen_width` / `screen_scale` / `screen_brightness`，不再是矩形等比放大；
  - 去掉原来的 1px 青色描边，补上开头的亮度过冲；
  - 关闭动画反向播放同一曲线，且改用游戏熄灭的 0.16s（原来用的是开启的 0.22s）。

## v0.6.80（未发布）

- 联机断开改为顶部通知：不再弹全屏对话框，游戏不被挡住。
  - 新增长提示卡（420×62，状态栏下方居中），标题 + 一行原因，5 秒后自动淡出；
  - 期间按任意键可提前收掉，且该按键照常生效；
  - 加入方掉线 / 对方结束联机 / BIOS 不一致 / 主机的等待提示 / 重新连上都走这张卡；
  - 加入方掉线后保留 5 秒重连窗口，通知消失时仍未重连才真正结束会话。
- 卡带传输失败改用同一张通知卡（原因一行说清），不再是假菜单面板。
- 删除随之无用的代码：`LinkPopup::PeerLost`、`link_lost_face`、`link_dialog::peer_lost()`、`Toast::PeerEnded` / `Toast::BiosMismatch`。

## v0.6.79（未发布）

- 修复 `shelf_sync` 测试套件：长按 Y 加入 PCB 开启动画后，用例仍停在「按下即起任务」的旧流程，57 个用例失败。
  - 按当前流程重写辅助函数：长按 → 开启动画 → 换卡 → 插入 → 起任务；
  - 手动 mod 改为在 PCB 的网络芯片选择器里选取，原「同步方式」对话框的测试改写为对应行为；
  - 提前松手、只读卡拒绝、冲突页等用例补齐新的时序。
- 删除已无人调用的「同步方式」对话框代码：`SyncChooser`、`SyncChooserFaces`、`SyncSlide`、`SyncBump`、`SyncChoiceRow`、对应的输入/绘制/停靠函数，以及前端的贴图构建。
- `manual_sync_rows` 简化为 `cloud_is_the_only_sync` 判定，去掉只服务于对话框的行结构。
- 新增 mod 开发文档（`doc/`）：API 参考、开发手册、AI 提示词。

## v0.6.78（未发布）

- 快捷菜单把「主题」收进「画面」页：
  - 主菜单从 7 行减到 6 行（画面、卡带架、游戏、按键、网络设置、系统）；
  - 「画面」页变为 4 行：屏幕与亮度、画面效果、遮罩、主题；
  - 在主题页按 B 退回「画面」，再按 B 关闭菜单。

## v0.6.77（未发布）

- 长按 Y 的 1.618s 重新分配：联网芯片预览提前 100ms 开始（`SYNC_PREVIEW_MS` 1000 → 1100），PCB 单独停留的时间从 197ms 缩到 98ms。
- 芯片两颗灯改为独立状态：
  - 右侧状态灯在整个长按期间常亮，不再做「灭 → 闪 → 亮」；
  - 左侧状态灯初始熄灭，芯片放大到最前面（约 1343ms）时以 80ms 淡入点亮，并保持到卡带插入；颜色与右侧灯一致；
  - 灯是叠加淡入而不是贴图硬切，所以看不到突然亮起来的跳变；
  - 有 mod 封面时同样生效。

## v0.6.76（未发布）

- 原版联网芯片贴纸加内边留白：
  - 封装内侧 3.2 单位处画一圈细 moulding 线，刻字与图案全部收在圈内；
  - 状态灯从 (9,14) 内移到 (12.6,13.4)，Pin 1 圆点同步内收；
  - 云朵图标与 2D 追溯码随内边重新定位，不再贴边。
- 带 mod 封面的芯片只内移系统绘制的灯与 Pin 1，不画内边线；PCB 小芯片不变。

## v0.6.75（未发布）

- 联网芯片放大态改成真正的封装体：
  - 圆角半径 7 → 11，四个角更圆润；
  - 不再绘制引脚，PCB 上的小芯片保持原样；
  - 顶部加一道很淡的倒角高光。
- 修复放大态右上云朵图标与右下 2D 追溯码越出芯片边缘：
  - 两者沿圆角弧线内收，完全落在封装内；
  - mod 封面也按圆角裁切，不再露出方形四角。

## v0.6.74（未发布）

- 更新 Web 端 API 与 mod 开发文档：
  - `/api/mods` 说明补上 `category` 分类字段；
  - 补充 mod 导入依赖的 `/api/files/upload`、`/api/files/mkdir` 与 `/api/status`；
  - 目录清单增加 `category`、`theme.txt`、`wallpaper.png`、`font.*`、`slot_back_*.png`、`sync-chip.png`；
  - 新增「主题包」章节，说明文件作用、优先级与重启生效；
  - 文档顶部的当前版本号改为 0.6.73。

## v0.6.73（未发布）

- 「主题」从「卡带架 → 外观」移到快捷菜单一级列表，位置在「卡带架」之后；
- 「外观」页不再包含主题入口，只剩游戏标题、回退封面、最近游玩。

## v0.6.72（未发布）

- 新增「主题包」支持：已启用的 mod 可提供
  - `theme.txt`：配色表，键名与 `Config/linkSlot/theme.txt` 相同；
  - `wallpaper.png`：自带壁纸，替代 `Wallpapers/` 的随机壁纸；
  - `font.otf` / `font.ttf` / `font.ttc`：替换界面字体。
- 优先级：主题 mod（`order` 最小且已启用）→ `Config/linkSlot/theme.txt` → 内置预设。
- 全部在启动时读取，关闭/卸载 mod 后重启即回退，不覆盖用户配置。
- Web 导入支持 `theme.txt`、`wallpaper.png`、`font.*`。
- 新增示例主题包 `theme-demo`（晨雾青）。

## v0.6.71（未发布）

- Web mods 列表按用途分组（可折叠）：
  - 云同步 → 游戏资料 → 数据维护 → 外观 → 其他；
  - 优先读 `mod.json` 的 `category`（`sync` / `info` / `tool` / `theme`）；
  - 未声明时自动推断：有 manual 动作 → 云同步，只有图片 → 外观，其余 → 其他；
  - 组内仍按 `order` 升序。
- 现有 mod 补上分类：AI 补全归入云同步，天马归游戏资料，元数据迁移归数据维护，铭牌归外观。
- 铭牌 mod 名称改为「卡槽铭牌 · slot 风格」。

## v0.6.70（未发布）

- 卡槽机种名放大：瞬时机种标签从 16px 加到 26px（纹理 34px，仍在 37px 洞口内）。
- 卡槽铭牌支持 mod：查找顺序改为
  1. `System/assets/carts/slot_back_<machine>.png`（存储卡素材）
  2. `mods/<id>/slot_back_<machine>.png`（`order` 最小的已启用 mod）
  3. 内置刻字铭牌
- 新增示例 mod **卡槽铭牌 · 上游风格**（`slot-plates`），随包分发上游四张铭牌。
- Web 导入支持 `slot_back_*.png`。

## v0.6.69（未发布）

- 默认日志级别改为 **info**（`Config/linkSlot/log_level.txt` 缺失或无效时）：
  - 与 README 中「默认信息」的说明一致；
  - 关于页长按开启调试日志仍然可用。

## v0.6.68（未发布）

- FC 的 PCB 芯片标签从「FC 模拟器」改为核心名 **fceumm**，与 mGBA / gpSP 保持一致。

## v0.6.67（未发布）

- 自动关闭 WiFi 增加 **1 分钟**、**3 分钟** 两档，共 8 档循环：
  1 / 3 / 5 / 10 / 30 分钟、1 小时、2 小时、永不。

## v0.6.66（未发布）

- 调整长按 Y 的节奏：
  - 阈值改为 1.618 秒；
  - 联网芯片预览提前到 618ms 开始，放大在 1368ms 完成，阈值前有约 250ms 的静止展示；
  - PCB 开盖后的空档从 330ms 缩到 198ms。

## v0.6.65（未发布）

- 重做联网芯片的信号波：
  - 三圈信号交替从芯片边缘向外扩散，越往外越亮；
  - 与芯片 LED 点亮同步推进，表达“一直按住 Y 激活了芯片”；
  - 阈值后延续同一相位继续扩散，不重新开始；
  - 移除原来的静态波形贴图。

## v0.6.64（未发布）

- 优化联网芯片选择器的上下切换动画：
  - 旧芯片沿按键方向滑出并淡出，新芯片从反方向滑入；
  - 带轻微缩小/回弹，不再硬切；
  - 只在两个纹理槽之间复用，不额外分配贴图；
  - 重新打开选择器时从静止状态开始。

## v0.6.63（未发布）

- AI Game Info 1.0.5：新增 DeepSeek 风格联网芯片封面（深海蓝渐变 + 抽象鲸鱼）。

## v0.6.62（未发布）

- Mod 联网芯片支持自定义封面：
  - 读取 `mods/<id>/sync-chip.png`，封装、引脚、Pin 1、LED 仍由系统绘制；
  - 无封面或图片无效时回退原版标记并显示 Mod 短名；
  - Web 导入支持 `sync-chip.png`。
- GBAStation 1.3.8、SaveDeck 1.5.8 加入新的芯片封面；
- 移除 mod 旧的联网卡带贴纸 `sticker.png`。

## v0.6.61（未发布）

- 按设计稿实现联网芯片的芯片化标识：
  - Pin 1 圆点、状态灯和四边引脚；
  - LS-SYNC 型号、云同步图标、Mod 激光刻字；
  - REV C / 25A1 批次码、2D 追溯码；
  - 小尺寸 PCB 芯片保持简化，放大后的选择器/高亮芯片显示完整标记。

## v0.6.60（未发布）

- 调整长按 Y 的节奏，缩短 PCB 展示、延长联网芯片展示：
  - 联网芯片预览从阈值前 0.4 秒提前到前 0.75 秒；
  - 阈值后芯片额外停留 0.35 秒再缩小；
  - 总高亮时长增加约 0.5 秒。

## v0.6.59（未发布）

- 去掉长按 Y 预览联网芯片时的那圈蓝绿色细边框；只保留灯、信号波、抬起和阴影。

## v0.6.58（未发布）

- 修复同步动画中按 B 取消后，游戏卡带没有正确弹出、货架卡带不显示的问题：
  - 已插入卡槽的同步卡会先走正常弹卡动画回到原货架位置；
  - 弹卡完成后再显示“已取消”；
  - 关机/休眠等强制取消也会清理插卡状态。

## v0.6.57（未发布）

- 去掉长按 Y 时卡带外围的蓝色边框；PCB 打开动画已经足够表达状态，只保留底部进度条。

## v0.6.56（未发布）

- 长按 Y 的联网芯片高亮效果增强：
  - 芯片放大后轻微抬起并带柔和阴影；
  - 状态灯闪一次并保持点亮；
  - 天线向外扩散一次信号波；
  - 芯片边缘增加一圈细描边，不使用大面积光晕。

## v0.6.55（未发布）

- 修复有时打开 PCB 时底板/上盖没有加载，切换卡带再回来才显示的问题：
  - 核心页贴图被失效后，即使当前卡带没变也会重新请求生成；
  - 打开 PCB 时如果面还没准备好，不再沿用旧的“已生成”缓存。

## v0.6.54（未发布）

- 长按 Y 展示 PCB 时，PCB 上的小联网芯片保持熄灯；
- 只有放大到前景的联网芯片才闪灯/点亮，避免两处同时发光。

## v0.6.53（未发布）

- 长按 Y 阈值从 2 秒缩短回 **1.5 秒**；
- 联网芯片预览提前到阈值前约 **0.4 秒**开始：
  - 一开始 PCB 上的芯片灯是灭的；
  - 预览放大时闪一次灯并保持点亮；
  - 到阈值时芯片已经在前景，随后缩小、合盖、插卡。

## v0.6.52（未发布）

- 修复联网芯片选择器里上下键提示显示为空白白块的问题：
  - 改用明确的 `上/下` 键帽文字；
  - 与 `切换` 提示一起显示。

## v0.6.51（未发布）

- 云同步的插卡/弹卡改为和游戏启动一致：
  - 插卡时隐藏货架原位的卡带，只显示正在插入的卡带；
  - 同步结束时卡带从卡槽回弹到原来的货架位置；
  - 回弹完成后才显示货架卡带，不再覆盖或重复出现。

## v0.6.50（未发布）

- 长按 Y 的触发阈值从 1.5 秒调整为 **2 秒**，让 PCB 打开和高亮动画更从容。

## v0.6.49（未发布）

- 联网芯片状态灯从反复闪烁改为**高亮时只闪一次**，随后保持常亮。

## v0.6.48（未发布）

- 长按 Y 的 PCB 动画增加联网能力高亮：
  - 卡带打开后，联网芯片放大到前景；
  - 左上角状态灯闪烁点亮；
  - 保持片刻后缩小回 PCB；
  - 再按 START 同款曲线合盖、插入卡槽并进入同步。
- 长按阈值仍为 1.5 秒；高亮序列在达到阈值后自动继续，不需要用户一直按着。

## v0.6.47（未发布）

- 修复 Web 导入 mod 时提示 `文件或目录不存在` / `缺少管理页面`：
  - 导入前先创建 `web/` 等文件父目录；
  - 再上传 `web/index.html`、`web/app.js` 等文件；
  - 已有目录返回 409 时视为正常，继续导入。

## v0.6.46（未发布）

- 去掉按 Y 放大联网芯片时周围那圈淡蓝色光晕；芯片直接浮在暗色背景上。

## v0.6.45（未发布）

- 修复 PCB 页按 Y 后联网芯片放大发糊的问题：
  - 选择器改为生成 6 倍分辨率（360×276）的芯片贴图；
  - 不再把小尺寸芯片直接拉伸放大；
  - 前景动画结束后芯片文字和边框保持清晰。

## v0.6.44（未发布）

- 修复 GB / GBC / FC 打开 PCB 时，板子外围的卡带外壳仍为黑色的问题：
  - 板面 SVG 的外壳层改用独立占位色；
  - 外壳、内层和深色边统一按当前卡带 `shell_for(cart).colour` 着色；
  - 与上盖/货架卡带颜色一致，GBA 保持原有行为。

## v0.6.43（未发布）

- 修复 GB / GBC / FC 打开 PCB 时上盖/后背外壳显示为黑色的问题：
  - 参考卡带贴图现在始终按 `shell_for(cart)` 的当前外壳颜色着色；
  - 不再只在用户显式设置外壳时才着色；
  - 打开 PCB 的上盖与货架上的卡带使用同一套外壳颜色。

## v0.6.42（未发布）

- 按 Y 放大联网芯片的动画放慢到 0.40 秒，给前景切换更清晰的过渡。

## v0.6.41（未发布）

- PCB 页常驻显示 `Y 切换联网芯片` 提示；
- 没有任何同步 Mod 时仍可打开联网芯片查看，但上/下没有可切换项；
- 有 Mod 时仍按 Y 放大芯片后上/下切换。

## v0.6.40（未发布）

- 长按 Y 的 PCB 开合动画改为复用 START 核心页的同一套几何与时长：
  - 打开使用 START 的 420 ms 曲线；
  - 合上使用 START 的 320 ms 曲线；
  - 不再使用额外的放大/旋转式自定义动画；
  - 长按阈值仍为 1.5 s。

## v0.6.39（未发布）

- 云同步芯片切换改为 Y 键进入独立选择界面：
  - PCB 页底部提示 `Y 切换`；
  - 按 Y 后联网芯片放大到前景；
  - 上/下切换，A 确认，B 取消；
  - 取消会恢复原来的芯片选择。
- 联网芯片只显示紧凑的 Mod 名称，例如 `GBAStation`、`SaveDeck`，不再显示通用说明文字。

## v0.6.38（未发布）

- 修复 H700 版本包在 Web 上传后，掌机端升级校验失败的问题：
  - ZIP 目录条目改为零字节目录条目，兼容设备端升级解析器；
  - 保留空的 SD 卡目录骨架（Games / Saves / States / BIOS 等）；
  - 版本包仍然只包含系统文件与 `mods/README.txt`。

## v0.6.37（未发布）

- 联网芯片的 Mod 可用性只在打开 PCB 时重新检查：
  - 长按 Y 开始打开 PCB 时刷新；
  - 核心页打开 PCB 时刷新；
  - 如果当前选中的 Mod 被关闭或卸载，自动切回默认 `云存档`；
  - 不打开 PCB 时不会静默改动当前选择。

## v0.6.36（未发布）

- 联网芯片默认显示 `云存档`，代表内置云同步路线：
  - 没有安装云同步 Mod 时只显示 `云存档`，上/下不切换；
  - 安装后，上/下在 `云存档` 和已安装 Mod 之间切换；
  - 默认仍选 `云存档`，长按 Y 直接走内置云同步；
  - 选中某个 Mod 后，长按 Y 使用该 Mod 的同步方式。

## v0.6.35（未发布）

- 长按 Y 时 PCB 从按下开始逐步打开，不再等长按判定后才开始：
  - 提前松手会反向合盖，卡带恢复原位；
  - 达到长按阈值后点亮联网芯片，再合盖、插入卡槽并进入同步动画；
  - 多 Mod 时仍使用当前联网芯片选中的 Mod。

## v0.6.34（未发布）

- 长按 Y 的同步流程改为凸显联网能力：
  - 不再弹出/切换网络卡；
  - 先打开当前卡带的 PCB；
  - 联网芯片亮起；
  - 合上卡带并插入卡槽；
  - 随后进入同步动画。
- 多 Mod 时直接使用卡带联网芯片当前选中的 Mod 作为同步方式；没有选中 Mod 时走内置云同步。

## v0.6.33（未发布）

- GB / GBC / FC 也加入云同步联网芯片：
  - GB 用左上角原 SRAM 小方块的位置；
  - GBC 用左下角原 SRAM 的位置，保留左上角 PWR 区块；
  - FC 用右下角原小控制芯片的位置；
  - 四平台都显示当前云同步 Mod 名称，无可用 Mod 时显示 `NO SYNC`；
  - 上/下键在四个平台的核心页都可切换云同步 Mod。

## v0.6.32（未发布）

- GBA 右上角原有黑色小芯片替换为联网芯片：
  - 芯片直接显示当前云同步 Mod 名称；
  - 没有安装云同步 Mod 时显示 `NO SYNC`；
  - 上/下键在已安装且启用云同步动作的 Mod 之间切换；
  - 只有 0 或 1 个云同步 Mod 时不响应切换；
  - 左侧核心选择仍使用左/右，两套状态互不覆盖。

## v0.6.31（未发布）

- FC 卡带 PCB 改为宽扁横版：
  - 60 指 FC 金手指；
  - 三路 GBA 风格核心插座，当前 fceumm 占用第一路，另外两路预留；
  - 中央游戏名标签区；
  - 右下角小控制芯片，参考 GBA 右上角封装；
  - 顶部定位槽、两侧握持缺口。
- FC 板面和上盖同步改为 372 × 248 / 144 × 96 的宽版比例，打开动画不再拉伸外壳。

## v0.6.30（未发布）

- 区分 GB 与 GBC 的 PCB 视觉：
  - GB 保持方肩、无中央缺口、较宽的游戏名标签，SRAM 在左上；
  - GBC 保持圆肩和中央定位缺口，游戏名标签收窄；
  - GBC 左上增加 PWR 电源块，SRAM 下移，并在总线区域增加过孔；
  - 两者继续共用 GBA 颜色、封装、32 指金手指和固定 mGBA 核心。

## v0.6.29（未发布）

- GBC 卡带 PCB 换成竖版圆肩上设计：
  - 32 指金手指、顶部定位缺口、两侧卡扣；
  - mGBA 核心按 GBA 板上的相对尺寸缩小；
  - 游戏名移到 PCB 中央的黑色标签区。
- GBC 核心页保持固定 mGBA，不提供核心选择。
- 修复 GBC 打开核心页时外壳/PCB 的纵横比拉伸：板面和上盖都按竖版目标比例插值。

## v0.6.28（未发布）

- GB 核心页改为信息展示：
  - 板上显示 mGBA 核心芯片；
  - 游戏名放到 PCB 中央的黑色标签区，位置参考 GBA 的 ROM 标记；
  - GB 只有一个核心，A/B 只关闭页面，不写入核心设置；
  - 单核心页隐藏「A 选择」提示。

## v0.6.27（未发布）

- 修复 GB 核心页打开时的拉伸动画：
  - 旧逻辑从横向 360×202 卡带框直接插值到竖向 300×342 PCB，导致中途比例变化，看起来先变长再变方；
  - 现在起始板面和目标板面都保持 GB 竖版比例，只缩放缓动；
  - GB 卡带上盖也使用竖版落点，不再被拉成横向比例。

## v0.6.26（未发布）

- 核心选择页扩展到 GB / GBC / FC：
  - 四个平台各有自己的卡带 PCB；
  - GBA 保留 mGBA / gpSP 两个芯片；
  - GB / GBC 只显示 mGBA 一个芯片；
  - FC 只显示 fceumm 一个芯片；
  - 单核心平台不再响应左右切换，A 确认、B 取消。
- 新增平台芯片封装：
  - GB：方形 QFP；
  - GBC：横向小 QFP；
  - FC：长条 DIP-40。
- GBA 原有核心页布局与芯片样式保持不变。
- GB PCB 改为竖版卡带布局：窄高比例、32 指金手指、中央单核心插座、两侧卡扣缺口和四角安装孔；颜色、阻焊、金手指和封装语言沿用 GBA。
- 修复单核心平台的芯片没有落进板上的插槽凹槽：
  - 凹槽位置按平台各记一份（GB / GBC / FC 的凹槽大小并不相同）；
  - 插槽与芯片都按凹槽居中，不再悬在槽外；
  - 凹槽位置写进 `CAVITIES` 表，改图时若挪动凹槽，测试会报错。
- 修复 GB / GBC 调色板对核心无效：
  - 菜单仍显示中文名，但传给 mGBA 的是它自己认识的英文名；
  - 存档里的中文名与 mGBA 的英文名都能读回来。
- 修复 Windows 上模拟器只有 30 Hz：
  - Windows 默认 15.6 ms 的定时器粒度比一帧（16.7 ms）还粗，睡眠会睡过头；
  - 模拟器运行期间把定时器分辨率调到 1 ms，退出时还原。
- 修复 `cargo test --workspace` 在 Windows 上无法编译：
  - fbdev 的面板解析与 EGL 报错拆到跨平台模块；
  - vsync 探针、录制器两个示例按平台隔离；
  - `slot-gfx` 的 pipeline 测试补上 macOS 标记。
- 补上早就该更新的测试：
  - 卡带架始终显示平台名（现行设计）；
  - 关于页短按 A 不会打开调试日志；
  - 时钟设置页要先进「系统设置」再进「日期与时间」；
  - 联机中按游戏菜单键开的是「联机管理」页。

## v0.6.25（未发布）

- 无 mod 长按 Y 不再直接进入同步：
  - 启动时生成一张固定的「同步云存档」自动云卡；
  - 按住 Y 约 0.18s，游戏卡后撤变暗，云卡从背后切到前面；
  - 满 1.5s 后云卡自动插入卡槽，再进入同步动画；
  - 1.5s 前松手，云卡切回游戏卡背后，游戏卡回位，不启动同步。
- 有 mod 时，选择页选中某张卡后也先播放同一段「从游戏卡背后切出」，再插入卡槽。
- 云卡插入改为从架面上的当前位置开始，不再从屏幕中央突然跳到卡槽。
- 无 mod 同步结束时，云卡弹出后游戏卡回到架面。

## v0.6.24（未发布）

- 同步画面的打开/收起改为和游戏启动一致的中心窗口：
  - 联网卡带插好后，同步画面从屏幕中央向四周展开；
  - 同步结束时，画面向中央收拢到黑屏；
  - 黑屏后再播放联网卡带从卡槽弹出的动画，最后出现结果横幅。
- 联网卡带弹出使用卡槽背板 / 铭牌 / 前景三明治，卡带从槽口向上拔出；
- 没有联网卡带的选择（例如无 mod 直接云同步）不播放弹出段。

## v0.6.23（未发布）

- 同步动画去掉 `STATE` / `SAV` 两个节点：
  - 保留两条数据弧，但不再写具体存储单元；
  - 中间只保留一个「同步数据」通用标签；
  - 动画对云同步和声明了 ui 的 mod 共用。
- 底部五段轨道改为**进度条**：
  - 云同步按 Net / Connect / Transfer / Verify / Commit 阶段填充；
  - mod 上报 `mods.progress` 时显示真实百分比；
  - 没有上报时显示移动扫光，不伪造百分比。
- mod 选择的联网卡带也先插入卡槽，再启动 mod 动作；
- WiFi 尚未连接时，不再回到卡带架等待：联网卡带插好后直接进入同步动画，在动画里等待连接；
- 进度条右下角恢复 B 取消 提示；
- 同步画面打开/收起改用和普通游戏启动相同的 0.22 秒电源淡入/淡出；结果横幅从黑色中淡入；
- 修复选择云存档卡带后插入时**主机卡槽消失**：
  - 插入动画重新画完整的槽体背板 / 铭牌 / 前景；
  - 联网卡带进入槽口时，卡槽始终可见。

## v0.6.22（未发布）

- 同步流程回退到 **v0.6.11 的联网卡带方案**：
  - 有手动 mod 时，长按 Y 弹出 v0.6.11 风格的联网卡带选择页；
  - 所有选项共用固定 GBA 形状的深枪灰联网卡带壳，壳顶印「联网卡带」；
  - 贴纸写在卡带标签区域：云同步「同步云存档」，mod 用 mod 名称；
  - 选择云同步后，这张联网卡带本身插入主机卡槽，然后进入云同步动画；
  - 动画使用 v0.6.11 的左侧游戏卡、右侧云朵、STATE/SAV 数据弧和底部五段轨道；
  - 手动 mod 动作按 v0.6.11 的方式立即启动；
  - 没有手动 mod 时，长按 Y 直接开始云同步，不弹选择页。
- 移除后续版本的 NET 转接卡槽、顶部夹扣模块、侧插联网卡片及其插入/滑出动画。
- 保留：原生卡槽槽内放大的蚀刻字、主题、开机日志、核心选择页肩键保护。

## v0.6.21（未发布）

- 同步卡片从“顶部夹扣模块”改为**卡带侧面滑入的联网卡片**：
  - 绿色 PCB 薄卡，左侧金手指，右侧红色框贴纸；
  - 云同步贴纸改为「云存档」，mod 贴纸用 mod 名称；
  - 卡片从卡带右侧滑入，只留 6–8px 薄边和青色 LED；
  - 侧边仓不印 `SYNC`；
  - 每次同步都滑入，结果页出现后滑出。
- GBA / GB / GBC / FC 全部使用同一张卡片，按各平台卡带尺寸定位侧边仓；
- 卡带仍然直接插入原生卡槽，插入动画复用开始游戏的 SlotChrome；
- 卡带完全坐好后才开始同步动画；
- mod 的 `sticker.png` 不再用于选择页，mod 身份由红色框贴纸文字表示。

## v0.6.20（未发布）

- 同步动画里的游戏卡改为**真正坐在原生卡槽内**：
  - 卡带顶部落到槽口下方，卡身大部分被槽体吞入；
  - 不再像一张卡浮在槽口上方；
  - 顶部能力附件仍然露在卡槽外。
- 同步插入直接复用开始游戏时的 SlotChrome 动画：
  - 卡带行走的曲线、槽口停一下、塑料前脸吞入效果和普通启动一致；
  - 附件扣好后，卡带才开始按同一套插入动画进入原生槽；
  - 卡带完全坐好之后，才切换到同步动画。
- 去掉同步时卡带右侧的青色边线；能力状态只由顶部附件 LED/边框表示。
- 数据弧起点跟着插好的卡带下移，避免从悬空位置发出。
- 修复核心选择页打开时 L1/R1 仍触发卡带架切换：现在肩键被核心选择器吞掉，
  不会再改变当前卡带。
- 自动测试新增“卡带必须坐在槽内（y > 400）”和“核心选择页肩键不切卡带”的断言。

## v0.6.19（未发布）

- 原生卡槽槽内刻字去掉下面那行很小的全名：
  - 不再刻 `GAME BOY ADVANCE` / `GAME BOY COLOR` 等副字；
  - 只保留大号 `最近游玩` / `收藏` / `GBA` / `GB` / `GBC` / `FC`；
  - 主字在槽内明显放大，避免 37px 高的槽里看不清。
- `System/assets/carts/slot_back_*.png` 六张图和内置回退同步更新。

## v0.6.18（未发布）

- 同步能力方案从“NET 转接卡槽”改为**卡带顶部能力附件**：
  - 不再插入第二个卡槽；
  - 卡带始终直接插入原生卡槽；
  - 附件从上方扣到卡带顶部，四点触点闭合；
  - 云同步附件刻 `NET`，mod 附件刻 mod 短标题；
  - 同步结束、结果页收起后附件自动分离/淡出。
- 长按 Y 选择页从卡槽/卡片改为**能力附件**：
  - 一排可扣的小附件；
  - 不再使用奶油纸贴纸；
  - mod 的 512×145 贴纸不再参与选择页渲染。
- 同步动画改为底部“原生卡槽 + 游戏卡 + 顶部附件”，不再有卡槽叠层；
- 原生卡槽的槽内蚀刻保留：`最近游玩 / 收藏 / GBA / GB / GBC / FC`。

## v0.6.17（未发布）

- 原生卡槽去掉独立铭牌，改成槽内蚀刻：
  - `最近游玩` / `收藏` / `GBA` / `GB` / `GBC` / `FC`；
  - 主字下面刻全名（`GAME BOY ADVANCE` 等）；
  - 无底板、无边框、无贴纸，只有暗/亮凹刻边；
  - 卡带插入后卡带盖住刻字，不再显示机种。
- `System/assets/carts/slot_back_*.png` 六张图全部替换为透明底的槽内蚀刻字标；
- 没有图片时使用同一套内置蚀刻字标；
- 云同步 NET 转接卡槽和 mod 卡槽贴纸保持原样，不在这版改动。

## v0.6.16（未发布）

- 长按 Y 的 mod 选项也统一改成 NET 转接卡槽：
  - 不再显示旧同步卡带；
  - mod 贴纸放进同一张奶油贴纸区域；
  - 顶栏统一 `NET SLOT`，底栏统一「插卡同步」；
  - 有贴纸时把 mod 图缩成左侧图标、右侧显示 mod 标题；
  - 没有贴纸或读取失败时使用同版式文字标题。
- 所有选择项都不再画卡带阴影，避免卡槽看起来仍像卡带。

## v0.6.15（未发布）

- 云同步选择项从「联网卡带」改为 **NET 转接卡槽**：
  - 长按 Y 先弹出一个带贴纸的空卡槽；
  - 卡槽连接舌插入主机原卡槽，形成叠加；
  - 当前游戏卡再插入 NET 卡槽的上层槽口；
  - 贴纸始终朝向玩家，说明「插卡 → 同步」。
- 同步动画改为保留底部叠层：
  - 游戏卡 / NET 卡槽 / 主机原卡槽三层保持；
  - 游戏卡右沿和右上角保留 NET 标记；
  - 进度条移到上方，避免覆盖叠层。
- 无 mod 时，长按预览改为 NET 卡槽预览，不再在卡带角上贴小模块；
- mod 选择项也统一改成 NET 卡槽：
  - mod 贴纸放进同一奶油贴纸区域；
  - 有贴纸时缩成左侧图标、右侧显示 mod 标题；
  - 没有贴纸时使用同一版式的文字标题。

## v0.6.14（未发布）

- 增加开机调试日志，用于定位启动耗时：
  - 启动脚本记录 `Logs/slot-startup-r2.log`，包含 uptime、日志整理、LED/lid、启动前 `sync`、应用启动和首帧标记；
  - 前端日志改用 `slot: boot: ... at ... ms (uptime ...s)`，并补充扫描、卡带封面、壁纸、UI 纹理、字体、标签检查、开机 logo 等阶段；
  - 游戏扫描日志增加 collect/report 分段耗时。
- 主题入口改为二级列表：
  - `外观与显示 → 主题` 按 A 进入三套主题列表；
  - A 选择并保存，B 返回；
  - 当前主题在行尾显示「当前」，其余显示「选择」。
- 本次只增加日志和主题列表交互，不改变启动流程和最终界面。

## v0.6.13（未发布）

- 新增三套内置主题：
  - 默认深色；
  - 网络青（参考内置 Web 管理页的深蓝/青绿配色）；
  - 复古暖色。
- 主题入口：`M → 卡带架 → 外观与显示 → 主题`，左右切换；
- 主题写入 `Config/linkSlot/theme.txt`，重启后生效；
- 主题影响菜单背景、面板、选中卡片、文字、强调色和底部卡槽；
- 仍兼容旧版 `housing/recess/opening/edge` 四色配置；
- 卡带封面和 `Wallpapers/` 壁纸不受主题影响。

## v0.6.12（未发布）

- 同步动画改为“游戏卡附加 NET 联网能力”：
  - 原游戏卡插入，不再插入联网卡；
  - 有 mod 时选择后附着 NET 模块；
  - 没有 mod 时长按过程中预览 NET 模块；
  - 插入后直接进入同步动画，游戏卡从卡槽弹出到左侧同步位；
  - NET 模块随卡带一起插入并保持附着。
- 同步动画中间改为通用「同步数据」标签，去掉 STATE / SAV；
- 底部阶段轨道改为进度条：
  - 云同步按阶段推进；
  - manual mod 新增 `mods.progress`，可显示真实百分比；
  - 没有进度上报时显示不定进度扫光。

## v0.6.11（未发布）

- 长按 Y 的内置同步卡：贴纸文字恢复为「同步云存档」，卡带外壳顶部印字改为「联网卡带」；
- manual mod 运行中的阶段文字统一为「正在同步」，不再写「正在同步电池存档」；
- 云同步流程、mod 同步流程和数据格式均未改变。

## v0.6.10（未发布）

- 卡带传输增加同 ROM 资料补全：
  - 对方已有同一 ROM 时，比较本地封面、介绍、视频；
  - 补齐缺失资料时不重传 ROM、不覆盖已有资料、不传输存档；
  - 接收方确认「补充资料」后，只请求缺失的资源；
  - 传输进度只显示实际补充的资源。
- 修复同 ROM 但资料不完整时直接提示「对方已拥有当前卡带」的问题。

## v0.6.9（未发布）

- 长按 Y 选择器里的内置云同步卡片由「同步云存档」改名为「联网卡带」，避免和 mod 同步卡片混淆。

## v0.6.8（未发布）

- AI 游戏资料补全 mod 增加联网动画：卡带、云朵和一条通用上传数据流；
- manual 动作 `ui.units` 为空时，云同步动画仍绘制一条通用网络数据流，不再只剩静态卡带/云朵。

## v0.6.7（未发布）

- 修复 Web 导入 mod 时升级已存在 mod 失败的问题：
  - 已存在的页面、README、贴纸改用覆盖上传，不再要求 revision；
  - 动作导入保留 `action.json` 中的 `ui` 动画声明；
  - 升级会保留 mod 的启用状态、`config.json` 和动作的 `ui`。
- 这是 GBAStation / SaveDeck 新版 mod 能通过 Web「导入」正常升级的必要修复。

## v0.6.6（未发布）

- manual mod 的 `action.json` 可声明可选的 `ui` 动画：
  ```json
  "ui": {
    "animation": "cloud_sync",
    "title": "同步电池存档",
    "units": ["sav"],
    "show_cloud": true,
    "direction": "upload"
  }
  ```
- 支持自定义标题、STATE/SAV 节点、是否显示云朵和上传/下载方向；
- 没有 `ui` 的 manual mod 继续使用简洁暗幕和阶段文字，不会误用云同步语义；
- manual Lua 新增 `ui.confirm` 和 `ui.message`：
  - `ui.confirm` 返回布尔值，B 等同选择「否」并恢复脚本；
  - `ui.message` 是单按钮文字弹窗，A/B 关闭后返回 true；
  - 二者复用 `mods.choose` 的可恢复检查点；
- Web 动作编辑会保留已有的 `ui` 声明；
- 云同步动画和 mod 动画共用同一套绘制代码，不新增图片资源。

## v0.6.5（未发布）

- 云存档同步新增与传输模式同级的动画：
  - 左侧卡带、右侧云朵、双数据弧；
  - `STATE` / `SAV` 两条存档节点；
  - 网络 / 云端 / 传输 / 校验 / 完成五段状态轨道；
  - 上传与下载方向动画相反；
  - 下载显示方向标签；
  - 完成时短暂显示勾选与云端版本，再进入结果横幅；
  - 无更新播放短脉冲，不伪造百分比；
- manual mod 继续使用原来的简要提示，不套用云同步动画；
- 冲突、错误、选择页保持原有交互。

## v0.6.4（未发布）

- 画面 → 遮罩新增 **GB 遮罩** 和 **GBC 遮罩**，与 FC 遮罩同一套左右选择方式；
- 三个机种分别读取 `Overlay/FC/`、`Overlay/GB/`、`Overlay/GBC/` 下的 PNG；
- 选择分别保存为 `fc_mask`、`gb_mask`、`gbc_mask`，互不影响；
- GB / GBC 游戏运行时会把对应遮罩叠在画面上，菜单与提示仍在最上层；
- 更新卡内 `Overlay/README.txt` 和项目 README 的遮罩说明。

## v0.6.3（未发布）

- 游戏没有攻略时不再只弹一条 toast，而是打开「暂无攻略」弹窗；
- 弹窗说明可在 Web 游戏详情上传 TXT / EPUB，或安装 AI 游戏资料补全 mod 后长按 Y 生成；
- 弹窗默认选中「知道了」，A / B / M 均返回游戏菜单；
- 攻略读取失败、EPUB 解析失败或内容为空时同样打开该弹窗。

## v0.6.2（未发布）

- 游戏菜单的「快捷键一览」改为游戏内专用页，不再显示主界面、云同步等无关说明；
- 该页读取当前 `Config/linkSlot/shortcuts.txt` 映射：用户改过的按键显示新绑定，未绑定显示「无」；
- 只列出即时存读档、倒带、快进、亮度、蓝光、色彩校正、调色板、着色器、联机、退出等游戏中可用的操作；
- 卡带架的「按键 → 快捷键一览」仍是完整静态说明；
- **mod HTTP 支持自定义请求头**：`http.request` 的 `opts.headers` 可发送 `Authorization` 等头；仍只允许访问该 mod `config.json` 的 `base_url` 来源；
- **manual 动作超时放宽**：单脚本 90 秒、HTTP 请求最高 60 秒，仍在设备 120 秒同步任务窗口内；
- **新增 manual `library` API**：`library.exists("intro"|"guide")` 与 `library.write(kind, text)`，只写当前游戏的 `Labels/` 介绍和 `Guides/` 攻略，不能写任意路径；
- manual mod 成功后自动刷新卡带架与封面缓存；
- 新增 `ai-game-info` mod：长按 Y 选择后调用 DeepSeek 补全介绍和攻略，支持 Web 管理页配置 API Key、模型和覆盖策略；mod 自带项目风格的云卡带贴纸；
- 第一版不生成 AI 封面，封面留给后续图像 mod。
- AI 游戏资料补全 mod 的默认模型改为 `deepseek-flash`；旧配置中的 `deepseek-chat` / `deepseek-reasoner` 会自动迁移到 `deepseek-flash`。
- AI mod 1.0.2：提高攻略生成的输出 token 上限，并兼容 `deepseek-flash` 返回纯文本或截断 JSON 的情况，避免「返回的内容不是 JSON 对象」。

## v0.6.1（未发布）

- 游戏菜单固定为七项，并在一页内显示：
  `即时存档相册` / `金手指` / `查看攻略` / `联机` / `快捷键一览` / `重新开始游戏` / `退出游戏`；
- 「查看攻略」固定在第三项，没有攻略时点击提示「没有找到可读取的攻略」；
- 「快捷键一览」移到「联机」和「重新开始游戏」之间；
- 游戏菜单采用紧凑行距，七项不再分页。

## v0.6.0（未发布）

- **ROM 内容身份全面统一为 SHA-256**：数据库、ROM 索引、掌机联机、卡带传输、导入导出都使用完整 SHA-256，不再使用 FNV；
- 联机 HELLO 协议升级到 v2，`Hello` / `GameStart` / 卡带 offer 携带 32 字节 SHA-256；
- ROM 索引改为 `Config/linkSlot/rom_sha256.tsv`，只保存 SHA-256；旧 FNV 索引不再使用，需重新安装/重建；
- 删除数据库中的 FNV `hash_hex` 字段和 `CartMeta.hash`，schema 升到 v4；
- 不兼容旧版本联机与旧 FNV 索引；旧 ROM/存档/攻略文件本身不受影响；
- 导入去重、Web 替换冲突检查和内容 ID 继续使用同一个 SHA-256。

## v0.5.1（未发布）

- **修复 v0.5.0 升级后卡带架/菜单卡顿**：旧 v1 ROM 索引虽然已有有效 FNV，v0.5.0 会为了补 SHA-256 重新读取全部 ROM；现在旧索引保持有效，SHA-256 在导入、导出或 Web 操作需要时按需计算；
- ROM 索引后台任务延迟启动，并在非卡带架页面暂停，避免与首帧、菜单和封面加载争用 SD 卡；
- 索引任务之间的间隔从 5ms 提高到 20ms，并记录本轮更新数量。

## v0.5.0（未发布）

- **ROM 内容 ID 改为 SHA-256**：`carts.sha256` 保存完整 ROM 的 SHA-256，`平台 + SHA-256` 作为逻辑唯一内容 ID；
- 合集与单游戏导入预检实际 ROM 字节，发现相同 SHA-256 时跳过 ROM 及同 stem 的封面/攻略/金手指/存档/即时存档，不再重复生成卡带；
- 导出清单升级到 v2，记录每个 ROM 的 SHA-256；v1 旧包仍可导入并自动计算；
- Web 替换 ROM 会更新 SHA-256；替换成其他现有卡带内容时返回冲突；
- 后台 ROM 索引同时计算 FNV 与 SHA-256，并将 SHA-256 回填数据库；旧 v1 索引兼容；
- 数据库 schema 升到 v3，旧库无损迁移；
- 版本升级到 0.5.0。

## v0.4.14（未发布）

- **攻略支持 EPUB**：读取 ZIP 容器、`container.xml`、OPF manifest/spine，按章节顺序提取段落和图片；图片解码后单独成页、等比缩放到屏幕内，脚本/样式忽略；掌机阅读器直接分页显示。
- Web 攻略上传和路径保存支持 `.epub`，最大 32MB；`Guides/<平台>/<stem>.epub` 可作为默认回退；单游戏导出/导入同步携带 EPUB。

## v0.4.13（未发布）

- **修复 Web 游戏详情不显示已有金手指/攻略路径**：数据库只存自定义覆盖时，回退查找 `Cheats/<平台>/<核心>/<游戏名>.cht` 和 `Guides/<平台>/<游戏名>.txt`；支持大写扩展名和攻略子目录，详情页输入框及 `has_cheat`/`has_guide` 都反映实际文件。设备端查找攻略/金手指也兼容扩展名大小写。

## v0.4.12（未发布）

- **默认时区改为北京时间 `+08:00`**：新状态使用 `utc_offset_min=480`；旧 `slot.state` 没有时区标记且偏移为 0 时，首次读取迁移为 `+08:00`，之后写入 `utc_offset_initialized=1`，用户显式设置的 UTC+0 不会被反复覆盖。

## v0.4.11（未发布）

- **Web 单游戏导出按钮更醒目**：从与「替换 ROM」并排的 ghost 按钮改为独立强调卡片，说明会打包 ROM、封面、介绍、视频、攻略、金手指、存档和元数据；替换 ROM 降为次要操作。

## v0.4.10（未发布）

- **修复「画面」菜单崩溃**：`SplitLink` 是刻意隐藏的菜单变体，但之前放在枚举中间，导致 `Masks` 的枚举索引变成 78，而菜单值表只有 78 项（0..77）；进入「画面」页绘制 `DISPLAY` 时触发 `index out of bounds: len 78 index 78`。把隐藏的 `SplitLink` 移到枚举末尾，并增加索引覆盖测试。

## v0.4.9（未发布）

- **Web 系统升级现在会更新根目录 `version.json`**：升级 helper 在替换 `System/**` 后原子提交新版本清单；此前只更新 `System/slot`，所以二进制已是 0.4.8 但清单仍是 0.1.9。
- **进入「画面」不再扫描 `Overlay/FC`**：FC 遮罩目录只在进入「遮罩」页时读取，避免 M 菜单 → 画面在慢速 SD 卡上同步读目录造成卡顿。

## v0.4.8（未发布）

- **新增 TXT 攻略**：`Guides/<平台>/<游戏名>.txt` 约定路径，`carts` 表新增 `guide` 字段；游戏菜单在有攻略时显示「查看攻略」，支持分页阅读和 B 返回。
- Web 游戏详情可编辑攻略路径、上传 TXT；自动识别 UTF-8/GBK。
- 单游戏导出/导入包含攻略文件与元数据；数据库 schema 升到 v2 并自动迁移。

## v0.4.7（未发布）

- **修复大库启动扫描慢和 `Too many open files`**：`rom_entries` 改为收集 `PathBuf`，不再持有数千个 `DirEntry` 的目录句柄；同一 `Labels/` 子目录只 `read_dir` 一次。
- 4314 ROM 模拟测试：首次建库约 4.8 秒，已有数据库热启动约 0.25 秒（本机；不含实际 SD 卡差异）。

## v0.4.6（未发布）

- **Web 支持导出单个 ROM**：游戏详情页「导出此游戏」打包 ROM、封面/介绍/视频、金手指、电池存档、即时存档、游戏时长和元数据。
- **导入入口整合**：现有「导入游戏/合集」同时接受平台合集和单游戏 ZIP；单个游戏包导入时恢复关联文件并更新元数据。
- 合集 ZIP 的清单新增可选 `metadata` 字段，旧合集包保持兼容。

## v0.4.5（未发布）

- **Mod 支持固定 ID**：`mod.json` 可声明 `id`；Web 导入优先使用声明 id，其次使用包内目录名，同一 ID 原地升级。
- 升级时保留已有 `state/` 和 `config.json`，避免 GBAStation 时长基线、同步配置因重新导入而丢失。
- Web 导出 mod.json 写入当前 id；GBAStation / SaveDeck 示例补齐稳定 id。

## v0.4.4（未发布）

- **Web 游戏库和存档页改为滚动分批加载**：游戏库每批 40 个、存档每批 10 个单元；用 `IntersectionObserver` 接近底部时追加，不支持时保留「加载更多」按钮。
- 搜索、平台筛选和刷新会重置批次；游戏卡片沿用 `loading="lazy"` 封面加载。

## v0.4.3（未发布）

- **热启动跳过已有元数据行**：`ensure_all` 先一次读取现有 ROM 主键，已存在的卡带不再构造元数据、也不再逐卡执行 `INSERT OR IGNORE`。
- 本机 10000 ROM 热启动 `App::boot` 从约 0.70s 降到约 0.16s（不含 UI）；第二次开机不会因元数据表而多出 20 秒级开销。

## v0.4.2（未发布）

- **修复快进后倒带直接跳回起点**：参考上游最新实现，快进期间也记录倒带快照。快进到 B 后按倒带会从 B 附近开始回退；8 倍快进时轨迹较粗，但不会整段丢失。
- 更新回归测试：旧测试原本固定“快进不记录历史”的行为，现在改为验证快进段内存在可回退快照。

## v0.4.1（未发布）

- **Wi-Fi 联网自动校时**：连接 Wi-Fi 后后台执行 SNTP（UDP 123，多个公共服务器），成功后设置系统 UTC 并同步硬件时钟；保留时区偏移。失败每 10 分钟重试，成功 6 小时内不重复。
- 新增 `network_time` 模块和「时间已联网同步」提示；校时线程不影响 UI、联机或 Web 服务。

## v0.4.0（未发布）

- **版本提升到 0.4.0**：SQLite 元数据存储成为正式版本，数据库路径为 `Metadata/library.db`。
- **新增旧版元数据迁移 mod**：`linkslot-mod-metadata-migrate-v1.0.0.zip`，在 mod 的 Web 管理页一键把 `Metadata/**/*.json` 导入 SQLite；不删除旧文件，不自动迁移。
- 新增 `POST /api/library/migrate` 和 mod UI 桥接方法 `library.migrateSidecars`。

## v0.3.27（未发布）

- 元数据数据库从 `Config/linkSlot/library.db` 移到 `Metadata/library.db`，不放在 Config 目录中；同步更新文档和迁移说明。

## v0.3.26（未发布）

- **卡带元数据迁移到 SQLite**：运行时的权威存储改为 `Config/linkSlot/library.db` 的 `carts` 表；每张 ROM 一行，保存封面/介绍/视频/金手指路径、颜色、壳型、核心、哈希和扩展字段。
- 启动时一次 `SELECT` 读取全部元数据；5000 个 ROM 本机实测冷启动约 6.1s、热启动约 0.37s（`App::boot`，不含 UI）。
- 不再读写 `Metadata/*.json`，不再生成 `Config/linkSlot/library.cache.json`；旧 sidecar 不自动迁移，交给独立 mod/工具。
- Web 游戏库的封面上传、介绍/视频、颜色、金手指路径和 ROM 替换全部改为单行数据库更新；传卡接收哈希、删除卡带也改数据库。
- 数据库 schema 与迁移说明见 `workdoc/library-db-v1.md`。

## v0.3.25（未发布）

- **修复哈希索引导致的每次开机全库重写 sidecar**：开机遍历 ROM 哈希索引时，原先对每张已索引卡带都调用 `cart_meta::update`，产生 N 次 atomic_write（含 fsync/syncfs）。现在先读取 sidecar，仅在哈希缺失或不一致时写入。
- 本机基准（500 张 GBA、App::boot，不含 UI）：带索引的第二次启动 **2.57s → 0.10s**；无索引冷启动仍约 5.1s（首次逐卡建 sidecar 的固有成本）。
- 说明：开机时仍会扫描卡带并写一次 library cache；首次启动/大量新增卡带时的 sidecar 创建尚未批量化。

## v0.3.24（未发布）

- **修复传输模式右上角标题使用本机选中卡**：`rom_title()` 在接收方持有 incoming 时改为返回传输游戏名，不再显示本机卡（如「阿拉丁」）。
- **修复自动壳色未随传输发送**：发送方的 `Cart.shell` 为空时，原先只发送 None，接收方预览退回默认壳色；现在发送 `slot_ui::shell_for(cart)` 推导出的有效壳色。

## v0.3.23（未发布）

- **修复 0.3.22 接收方预览仍走本机卡带的问题**：预览条件从容易滞后的 `received` 改为 `incoming.is_some()`；接收方只要持有传输请求，Receiving/Done pending 全程绘制传输方的标题、平台和壳色。
- 接收方左侧小卡带同样强制使用传输方空白预览，不再从本机卡带架按同名 stem 取卡面。
- 接收方预览时不绘制本机卡带架行，彻底去掉背景里本机选中游戏（如「阿拉丁」）的标题和卡面。

## v0.3.22（未发布）

- **修复接收方传输卡带的标题/外壳串成本机卡带**：接收方在 Receiving 阶段始终绘制传输请求里的标题、平台和壳色空白卡，不再因为本机存在同名卡而走 `shelf.find` 绘制本机卡面。
- 接收方预览时隐藏本机卡带架行，避免背景里本机选中的游戏标题（如「阿拉丁」）被误认为传输标题。
- 增加传输 shell 颜色 round-trip 断言，锁定接收端收到的 `offer.shell` 色彩。

## v0.3.21（未发布）

- **接收方传输界面显示正确的空白卡带预览**：接收方在收到封面/实际卡带前，由前端按传输方平台和壳色生成完整卡带面；插槽中的卡带和左侧小卡带不再显示蓝色占位块。标签使用传输中的游戏标题（如「阿拉丁」），但在封面到达前不贴发送方封面。

## v0.3.20（未发布）

- **卡带元数据新增金手指路径**：`CartMeta` 增加可选 `cheat` 字段，记录相对存储卡根目录的 `.cht` 路径；游戏内核金手指菜单优先读该路径，缺失时回退到 `Cheats/<平台>/<核心>/<游戏名>.cht`。
- **Web 游戏详情新增金手指路径设置**：可填写/保存 `.cht` 路径，留空恢复默认；后端校验路径必须在存储卡根目录内、文件存在且扩展名为 `.cht`。

## v0.3.19（未发布）

- **修复「最近游玩」「收藏」卡槽贴纸图标被裁**：这两张贴纸的卡面艺术整体内缩 28px 再适配卡槽，左侧星星/时钟图标不再被圆弧开口遮住；平台 wordmark 贴纸保持原样。

## v0.3.18（未发布）

- **传卡界面恢复 ROM / 封面 / 介绍 / 视频四项资产状态**：四个小标签显示在百分比与卡带之间，并随进度依次点亮。
- 百分比仍按 54px 原生尺寸栅格化，位置保持在卡片上方，不会被卡带标题遮挡。

## v0.3.17（未发布）

- **修复传输百分比模糊**：百分比此前按 16px 标签贴图生成，再被放大 3.2 倍显示；现在使用 `large_word_face` 按实际 54px 字号直接栅格化，原生尺寸贴图 1:1 绘制，不再经过放大。

## v0.3.16（未发布）

- **传卡界面只保留百分比**：去掉资产标签、存档说明和 M 退出提示；百分比下移到卡片上方的安全区域，不会被卡带标题或插槽名条挡住。

## v0.3.15（未发布）

- **传卡界面不再显示游戏名/状态行**：去掉「Emerald · 本机」这类副标题，仅保留百分比、资产状态、发送/接收卡带和传输动画。

## v0.3.14（未发布）

- **传卡界面进一步精简**：去掉「卡带传输 · 点对点」模式标题、`→` 方向箭头和「传输完成前请保持页面开启/请勿关闭设备」提示，只留游戏名/状态、百分比、资产状态和 M 退出。
- 背景保持压暗的清晰卡槽，不再有标题和提示文字干扰。

## v0.3.13（未发布）

- **传卡界面去掉主标题**：只保留「卡带传输 · 点对点」、游戏名/状态、百分比和资产状态，腾出的空间让进度更突出。
- **传卡背景更清晰**：进入传输时压暗卡带架侧边内容，保留清晰的卡槽、卡带和数据流，减少背景干扰。

## v0.3.12（未发布）

- **重做传卡进度界面**：去掉底部进度条，改为大号百分比、模式标识、`ROM/封面/介绍/视频` 资产状态、发送方小卡带、数据流光弧和围绕本机卡带的传输粒子；插卡动画结束后才出现。
- **短传输保底显示 1 秒**：FC 等小 ROM 传得太快时，传输界面仍保持至少 1 秒，避免动画一闪而过；倒计时从卡带插好、进度界面真正可见时开始。
- 设计预览保存在 `workdoc/transfer-mode-design.png`。

## v0.3.11（未发布）

- **接收成功后新卡直接出现在当前页**：接收方完成传输后自动切换到新卡所在平台卡带架、选中新卡，并在该页完成拔卡动画，不再需要自己翻页寻找。

## v0.3.10（未发布）

- **卡带详情页的 Y 删除提示改用独立按键帽**：不再把 Y 当普通文字塞进 B 的提示里，Y 与 B 使用同一套 `hint_face` 样式并排显示。

## v0.3.9（未发布）

- **重复拒绝时先完成插卡动画**：查重响应可能在插卡动画中途到达，现在不会打断动画；卡带坐稳后再保持 1 秒，随后播放拔卡动画。
- **接收方重复判定后立即回到 Shelf**：不再一直停在 Duplicate 状态导致下一次发卡被忽略、发送方一直显示「等待对方确认」。
- 新增回归测试：接收方发完 KIND_DUPLICATE 后立即关闭连接，发送方仍能识别为重复而不是断线。

## v0.3.8（未发布）

- **Web 上传显示进度**：文件浏览器、存档覆盖、ROM 替换、介绍/视频上传使用带进度条的全局上传浮层；上传期间阻止重复上传。
- **卡带详情页提示 Y 删除**：游戏介绍底部提示增加「Y 删除」，与二次确认入口一致。

## v0.3.7（未发布）

- **传卡重复拒绝保留提示时间**：对方已有同一 ROM 时，发送方卡带在槽内保持 1 秒后再播放拔卡动画，避免提示一闪而过。
- **修复重复拒绝帧被断线覆盖**：先排空传输帧再判断连接关闭，确保接收方发送 KIND_DUPLICATE 后立即关闭时，发送方仍能识别「对方已拥有当前卡带」而不是「对方已断开」。

## v0.3.6（未发布）

- **Web 新增「设置」菜单**：可设置单个上传文件上限，默认 32 MB，范围 1–256 MB，保存在 `Config/linkSlot/web.toml`。
- Web 文件、ROM、视频和版本包上传都使用可配置上限；HTTP 读取请求体和各上传接口都会按当前值校验。
- 设置保存后立即更新运行时上限，页面同步刷新提示。

## v0.3.5（未发布）

- **修复传输成功后仍可重复传输同一 ROM**：接收方查重新增 sidecar 哈希来源；传输完成写入的每卡哈希会立即参与下一次查重，不再只依赖启动时建立的内存索引。
- sidecar 哈希带 size/mtime 校验，ROM 被替换后不会误判。

## v0.3.4（未发布）

- **修复传卡模式卡带插入动画不可见**：之前把动画 seat 错误传成了置暗参数，而 `SlotChrome` 实际仍读 `Phase::Shelf` 的 seat=0，同时全屏黑幕被拉到最大；现在发送方和接收方都传入实时 seat，并按开始游戏的进度渐进变暗。

## v0.3.3（未发布）

- **卡带详情页支持按 Y 删除卡带**：先弹出「删除卡带 / 取消」二次确认；确认后删除 ROM、sidecar、封面、介绍和视频，保留 Saves/States 存档与游戏进度。
- 只读存储卡会拒绝删除并提示失败。

## v0.3.2（未发布）

- **传卡模式补上完整插卡/拔卡过程**：按 A 选卡或确认接收时先播放开始游戏的插卡动画，之后卡带保持插入；
- 对方拒绝、对方已有同一 ROM、传输失败或传输完成时，播放游戏退出时的拔卡动画后再恢复卡带架；
- 传输进行中卡带一直插着，进度条叠加在插好的卡带画面上。

## v0.3.1（未发布）

- **修复卡带传输模式不能左右切换卡带**：匹配后左右方向键移动卡带，`L1`/`R1` 切换平台，上下键按首字母跳转。
- **修复插卡显示全白方块**：发送方和接收方都改用开始游戏时同一套卡带插入动画和卡面绘制，不再使用临时白块占位。

## v0.3.0（未发布）

- **每游戏卡带元数据 sidecar**：`Metadata/<平台>/<ROM 相对路径>.json`，记录封面/视频/介绍路径、卡带颜色、壳型、哈希和 ROM 缓存信息。
- **Web 游戏库只改元数据**：颜色、封面、介绍、视频和 ROM 替换都先更新 sidecar，再写对应资源文件，不再把颜色分散写进 `Config/linkSlot/cart_color.txt`。
- **运行时缓存**：`Config/linkSlot/library.cache.json` 是可删除、可重建的扫描快照，用于减少 sidecar 读取；sidecar 变化后自动失效。
- 启动时为已有游戏补齐 sidecar，并从 ROM 哈希索引回填 `hash`；平台级不维护可写 JSON。

## v0.2.19（未发布）

- **查重改用已本地计算好的 ROM 哈希索引**：开机后台填充并持久化到 `Config/linkSlot/rom_hashes.tsv`；传输握手时只查内存/索引，不再现场扫描并哈希整个 ROM 库。
- 发送方只读取当前要传输的一张 ROM 来生成请求哈希；接收方的已有游戏按预计算索引比对。
- 索引条目缺失或过期时不会阻塞传输（查重跳过，后台补算后下一轮生效）。

## v0.2.18（未发布）

- **传输前按 ROM 哈希查重**：接收方已经拥有同一 ROM 时直接拒绝，不再开始传输；
- 发送方卡带立即弹出并提示「对方已拥有当前卡带」，接收方提示「本机已拥有当前卡带」；
- 查重按机种 + ROM 内容哈希，同名但内容不同的卡仍可正常传输。

## v0.2.17（未发布）

- **卡带传输改为「除存档外全传」**：接收方现在获得 ROM、封面、介绍 TXT、演示视频和有效的壳色/壳型；
- 仍不传输电池存档、即时存档、resume 状态、倒带数据和游戏时长，存档继续按设备各自管理；
- 接收方保留原游戏名和封面；同名卡已存在时自动加序号，不覆盖。

## v0.2.16（未发布）

- **网络设置新增「卡带传输模式」**：按联机方式创建/加入匹配，匹配后进入卡带架。
- 初版：选中卡带后由对方确认；接收方得到一张同平台空白卡带，双方显示进度条，完成后一起弹出。
- **v0.2.17 起**：接收方改为获得完整卡带（ROM、封面、介绍、视频、壳色/壳型），只不传存档。
- 传输模式内按 M 会先询问是否退出，避免误退出。

## v0.2.15（未发布）

- **「重新开始游戏」改为原地重启核心**：不再走退卡/插卡动画，也不回卡带架；当前游戏页面保持不动，旧核心被替换为一份不读自动存档的新核心。
- 重启前仍先保存电池存档与 resume 状态；相册里的旧进度可用，重启本身从片头开始。
- 联机中重启会保留房间：主机/副机当前会话不断，核心重开后重新接上。

## v0.2.14（未发布）

- **联机入口只保留在游戏内**：卡带架的「网络设置 → 联机管理」入口已移除，改为 `SELECT+M` / 游戏菜单里的「联机」。
- **主机房间常驻当前游戏**：创建主机后即使副机未到或中途掉线，主机仍保持主机状态并自动重新监听；副机可随时从同一游戏重新加入。
- 退卡、回卡带架、关机等主动离开当前游戏时结束房间；断线只结束当前一局，不再要求主机重建。
- 掉线重连时保留主机的当前游戏、配置与徽标状态，副机旧连接结束后重新加入即可。

## v0.2.13（未发布）

- **Web 游戏详情新增卡带颜色**：取色器 + `#rrggbb` 输入 + 随机按钮，保存后写入 `Config/linkSlot/cart_color.txt`，设备下次启动或 Web 触发刷新时重新着色。
- **首次扫描自动分配颜色**：没有赋过色的 ROM 会得到一个稳定的初始色并立即持久化；已有 `Config/linkSlot/cart_shell.txt` 的壳色不会被覆盖。
- 卡面着色只改变参考项目整卡美术的塑料颜色，保留原有明暗、压模和标签纸面。

## v0.2.12（未发布）

- **补上「最近游玩」「收藏」两块插槽铭牌**：沿用参考项目的 380×44 暗底、左侧导光条和字标风格，最近游玩配青色时钟，收藏配金色星标；发布包统一放在 `System/assets/carts/`。

## v0.2.11（未发布）

- **卡带外观改用参考项目美术**：GBA/GB/GBC/FC 分别使用参考项目的整卡 PNG，内置进 `System/slot`；标签区按各卡面实测（GBA 246×129、GB/GBC 186×166、FC 296×144），封面仍按原比例不裁剪地粘贴。
- 卡带尺寸同步参考图：GBA 360×202，GB/GBC 240×276，FC 360×241（入库 240×135 / 240×276 / 240×161）。
- **补上参考项目的插槽铭牌**：发布包 `System/assets/carts/` 附带 `slot_back_gba.png`、`slot_back_gb.png`、`slot_back_gbc.png`、`slot_back_fc.png`，插卡口直接显示参考项目的字标。

## v0.2.10（未发布）

- **修复游戏介绍视频导致的持续卡顿**：视频帧改为复用单张 GL 纹理，不再每帧新建 300 张纹理；解码线程改为 2 帧有界队列并降低优先级；关闭介绍页会释放视频和介绍页纹理；视频上限降到 180 帧。

## v0.2.9（未发布）

- **云存档插卡改为复刻游戏卡带的分层动画**：卡槽背板 → 云卡 → 卡槽前壳，卡不再插到卡槽背面；动画增加卡口前的减速停顿，卡带坐进卡槽后再停顿约 0.28 秒才启动同步。

## v0.2.8（未发布）

- **云存档卡带插入更有“插卡”感**：动画时长从 0.55 秒对齐游戏卡带的 0.73 秒；卡片按真实卡带座尺寸落入卡槽，插到位时提前播放插入音效，后半段由卡槽前壳吞入。

## v0.2.7（未发布）

- **Web 游戏库支持按平台导入/导出合集**：导出 ZIP 包含 ROM、封面、介绍和视频；导入恢复同名文件，支持大文件分片上传；大合集下载改为服务端流式响应。
- 新增 `Exports/` 合集目录和 `linkSlot-collection.json` 清单；导出/导入都走后台任务，页面显示进度并可取消。

## v0.2.6（未发布）

- **Web 游戏详情页支持上传介绍和演示视频**：`.txt` 写 `Labels/<平台>/<ROM名>.txt`，`.mp4` 写同名 `.mp4`，文件名自动按当前 ROM 绑定；介绍限 UTF-8/256KB，视频限 MP4/32MB。
- 游戏详情接口增加 `has_intro` / `has_video` 状态；上传后立即刷新详情页，设备回到卡带架后重新读取。

## v0.2.5（未发布）

- **游戏介绍支持滚动**：描述超过一屏时，方向键 ↓/↑ 逐行滚动，右侧显示滚动条；文字保持固定字号，不再因为过长被截断或缩小。
- **演示视频边解码边播放**：解码线程每解出一帧就交给前端上传纹理，第一帧到达即开始播放，后续帧继续追加；不再等整段最多 300 帧全部解码完才显示。

## v0.2.4（未发布）

- **修复天马G 导入页面一直停在「准备导入」**：启动任务时状态快照被复制到共享槽，worker 更新的是另一份 Status，页面永远看不到进度；现在共享同一个状态对象，进度/匹配/导入/错误会正常刷新。
- worker 崩溃也会落成「导入失败」并释放 busy，不再卡住后续任务。

## v0.2.3（未发布）

- **游戏介绍改为长按 B**：卡带架提示改为「长按 B 查看游戏介绍」；短按 B 在卡带架不触发介绍，短按 X 仍是检索。
- **介绍弹窗不再显示游戏标题**：卡带本身已经显示游戏名，弹窗去掉重复标题，内容/封面整体上移。

## v0.2.2（未发布）

- **新增「天马G GBA 游戏信息导入」mod**：扫描卡内 `Imports/TianmaG/` 的天马包，解压 ROM zip 计算 FNV-1a hash，和 `Games/GBA` 的未压缩 ROM 精确匹配；只写介绍、视频和缺失的封面，不复制 ROM。
- 导入在主程序后台任务中运行，mod 页面只负责路径、覆盖选项、进度和取消；已有封面跳过，介绍/视频默认跳过并可选择覆盖。

## v0.2.1（未发布）

- **长按 X 查看游戏介绍**：卡带架右侧提示从“长按 A 重新开始游戏”改为“长按查看游戏介绍”；短按 X 仍是检索，按住 X 约 0.5 秒打开介绍弹窗，B 关闭。
- **介绍弹窗**：显示游戏标题、`Labels/<平台>/<游戏名>.txt` 的文字介绍和封面；没有文字文件时显示“暂无游戏介绍”，没有封面时文字占满弹窗。
- **卡带封面不再裁剪**：封面按原图比例放入标签区，1:1 封面保持 1:1，两侧多出的位置留空；不再拉伸或裁切填满。旧封面缓存会因格式版本升级自动重建。
- **演示视频接入 MP4**：介绍弹窗读取 `Labels/<平台>/<游戏名>.mp4`，在后台用内置 OpenH264（BSD）解码第一个 H.264 视频轨，按约 15 fps 缓存为 260px 宽的画面并在弹窗内循环播放；音频忽略，H.265 或解码失败时回退显示封面。
- 视频在后台线程解码，弹窗先显示封面/文字，解码完成后自动换成动态画面，不阻塞卡带架。

## v0.1.42（未发布）

- **选中云同步后的插入动画**：在选择页按 A 选「同步云存档」后，选中的云卡先退回卡带架，再从屏幕中央滑下、缩进底部插卡口；动画结束、卡带被插卡口前沿遮住后才真正启动云同步。mod 的手动同步仍立即启动。
- 动画约 0.55s，期间锁定输入，结束时补一个插卡音效。
- **长按 Y 就预连 Wi-Fi**：选择页一打开就在后台执行 `linkslot net up`，把最耗时的联网提前；如果选完还没连好，卡带架显示「正在连接 Wi-Fi…」，连好后再启动实际同步，避免两个联网脚本抢 wpa_supplicant。

## v0.1.41（未发布）

- **只有两个选项时不再循环**：← / → 只在两张卡之间切换，到最左/最右继续按，不再跳回另一端；整个选择对话框会朝按键方向顶一下再弹回（约 180ms），提示已经到头。三个及以上选项仍保持循环。

## v0.1.40（未发布）

- **同步选择页照货架排成一排**：当前选中卡停在最前面，左右各露出一截相邻卡带；按 ← / → 时整排向前/向后滚一张，下一张从侧面来到最前面，不再只显示单张。
- **去掉选中框和强调线**：卡带在最前面已经能表达选中，不再绘制托盘、选中框或红色下划线；侧卡沿用货架的缩放/压暗曲线（0.78 / 0.55）。
- **Web 导入贴纸改走文件上传通道**：不再依赖 mod 作用域的原始 PNG 请求，直接用 `/api/files/upload` 写 `mods/<id>/sticker.png`（动作级同理），和文件页共用已验证的二进制路径；导入完成提示增加「N 张贴纸」。
- Web 静态资源改为 `no-store`，升级后刷新页面不会继续跑旧 `app.js`。

## v0.1.39（未发布）

- **同步选择页改成一页一张卡**：卡片放在圆角凹槽里，左侧/右侧切换时旧卡向左/右缩小淡出、新卡从对应方向滑入，凹槽前缘像卡带夹一样裁切移动中的卡片；不再显示两张并排。
- 选中卡始终居中，下方保留红色选中线；左右提示不变。

## v0.1.38（未发布）

- **云同步固定卡带改为深枪灰**：替换 0.1.36 的珍珠白外壳；深色卡面更贴合深色 UI 和红色强调，壳顶「云同步」根据外壳明暗自动切换为浅色/深色印刷。
- **内置云贴纸放大**：减少贴纸四周留白，接近标签全幅；图标和标题同步放大，和两个 mod 的贴纸尺寸一致。
- **示例 mod 贴纸重排（1.3.4 / 1.5.4）**：按内置版布局重做，图标放大并垂直居中、标题紧跟图标，去掉多余留白。

## v0.1.37（未发布）

- **修复 Web 导入 mod 时丢贴纸**：网页导入器此前只搬运 web/、README 和 config 文本，sticker.png 既没进文件列表，也没有二进制写入通道；现在导入 ZIP 会保留 mod 级和动作级贴纸，并通过 image/png 原始请求写到 mods/<id>/sticker.png / mods/<id>/actions/<action-id>/sticker.png。
- 贴纸只允许 PNG、最大 4 MiB；其他二进制仍走文本桥的限制不变。

## v0.1.36（未发布）

- **长按 Y 选择页的固定同步外壳**：所有卡片统一为同一张 **GBA 形状珍珠白同步卡**，壳顶印深灰色「云同步」，不再跟随当前高亮卡带的机种/外壳变形；标签区域固定，内置贴纸和 mod 贴纸的排版统一。
- **一页两张卡**：左边是当前选中项，右边是下一项，← / → 循环选择；不再把三张卡挤成一排，卡片更大、贴纸文字更清楚。
- **内置云贴纸加入云图标**：深色玻璃底、珍珠白描边、左侧红导光条、云图标、左对齐白字；mod 无贴纸时使用同版式文字贴纸，但不带云图标，避免把 mod 动作误示为云同步。
- **mod 贴纸统一成「图标 + 标题」**：GBAStation / SaveDeck 去掉副标题和小字，只保留图标与品牌名；示例 mod 更新到 **1.3.3 / 1.5.3**。

## v0.1.35（未发布）

- **撤回「联机跨掌机同步存档」功能，恢复联机稳定性**：
  - 移除 `beam.rs`、BEAM_* 控制帧、会话收发状态机、emu 的 `send_control` 回执通道，以及长按 Y 选择器里的「同步存档到其他掌机」卡片和确认弹窗；
  - 原因：接收方在主线程按 ROM 哈希查找本地同一张卡时会连续读盘/哈希大量 ROM（实测一次约 23 秒），期间联机心跳停发，对端 5 秒判失联并断开；这是联机稳定性的硬伤；
  - 联机中「同步云存档」恢复为直接拒绝（「联机中不可同步」），不再弹出任何跨机同步选项；
  - 卡带集合的插卡位铭牌（v0.1.34）保留。

- **同时移除「从主机下载 ROM」**：
  - 删除 ROM_REQ/OFFER/CHUNK/END/DENY/ABORT 帧、`RomPull` 收发状态机、`.part` 落盘与哈希校验、双方下载/发送/进度面板和取消逻辑；
  - 副机缺卡时不再显示「从主机下载」，只提示本机没有主机那张卡，并回「对方没有这张卡」给主机；
  - 联机会话只保留手柄/进度中继、游戏通告、时钟同步和心跳，减少主线程读盘与写卡。

- **本地 ROM 哈希索引**：
  - 开机后在空闲时后台逐张哈希，存入 `Config/linkSlot/rom_hashes.tsv`；联机匹配只查内存，不再在主线程遍历读卡；
  - 索引按大小 + 修改时间失效；游戏运行或联机中暂停后台索引，避免抢 SD 卡 I/O；
  - 索引尚未覆盖某张卡时，跟随先用文件名兜底，算完哈希后以内容为准。

- **长按 Y 卡片的同步贴纸**：
  - 内置「同步云存档」不再把普通文字印在游戏标签上，改为深色玻璃贴纸：珍珠白描边、左侧红色导光条、左对齐白字；
  - mod 可提供动作级 `mods/<mod-id>/actions/<action-id>/sticker.png` 或 mod 级 `mods/<mod-id>/sticker.png`，动作级优先；
  - 没有贴纸、贴纸过大（>4 MiB/1024px）或解码失败时回退到内置文字贴纸（显示当前选项文字）。
  - 示例 mod 同步更新：GBAStation **1.3.2**、SaveDeck **1.5.2**，各带一张项目风格 `sticker.png`。

## v0.1.34（未发布）

- **卡带集合改用上游式插卡位铭牌区分**：每个集合（最近游玩/收藏/GBA/GB/GBC/FC）在插卡口内显示自己的铭牌，切换货架即换牌，卡带插入时被盖住。
  - 默认内置铭牌（暗底、集合强调色、导光条、机种英文名或中文集合名），不依赖卡上美术；
  - 支持上游命名 `System/assets/carts/slot_back_<机种>.png`（以及 `slot_back_recents.png` / `slot_back_favorites.png`）覆盖；图片按比例放入并按插卡口形状遮罩，不需要自己做镂空；
  - 原先的全屏集合色氛围保留，铭牌增加插卡口内的第二重识别；铭牌存在时不再重复绘制集合文字名。

## v0.1.33（未发布）

- **已撤回：联机跨掌机同步存档**。该功能在 v0.1.35 移除，原因见上（接收方哈希本地 ROM 会阻塞联机心跳）。

## v0.1.32（未发布）

- **FC 卡带比例对齐上游 slot**：卡带盒按上游的基准 **240×157（1.528）** 表达，
  360×236 的架面尺寸由它推出（`FC_BASE_W` / `FC_BASE_H`），入库尺寸就是 240×157。
- **FC 标签盒与上游同比例**：基准上的 90/910 宽、635 高，在 360 宽架面上是 **296×150（1.973）**；
  垂直居中（上下各 18.2% 黄边），比上游原位置（上 22.9% / 下 13.6%）上移 11px——上游位置在黄壳上显得靠下。
- 代价：4:3 封面按标签裁切时，高度裁掉从 28.1% 变成 **约 32.4%**（更接近上游的 32.7%）。
- 黄卡壳形不变（薄壳、细边、金黄渐变），只动标签盒。
## v0.1.31（未发布）

- **FC 卡带改成“薄黄卡”**：不再借用厚壳造型。
  - 尺寸 360×236（真实 FC 1.53 比例，入库 240×157），金色渐变，只保留 1–2px 细边、细侧槽和薄底唇；去掉厚顶条、侧棱、厚底唇。
  - 标签按真实 FC 比例（约 78% 宽 × 64% 高，靠上），`Labels/FC/<游戏名>.png` 封面裁切填满标签区（上下裁约 28%）。
  - 封面直接 alpha 贴到正面：**透明像素显示黄壳颜色**，不再有黑色标签凹槽，只留 2px 压印边。
  - 长按 Y 的同步选择卡片同步使用新造型。
- `slot-ui`：新增 FC 专用顶部高光/底部暗边渐变与压印边；新增透明标签测试（透明处必须露黄壳）。
- 渲染表测试加入可选 `FC_COVER_PNG`（不设则跳过），用于查看真实封面贴进标签的效果。
## v0.1.30（未发布）

- **FC 卡带换成独立的红白机卡带造型**（参考上游 slot 的 FC 美术比例）：
  - 尺寸从借用的 Advance 盒（360×212，1.7）改为 **360×157（1.528）**，入库动画按比例落到 240×105；
  - 新增红白机卡带轮廓 c_cart.svg 与压模细节 c_cart_detail.svg：顶部凸沿、两侧竖棱、底部握槽；
  - 标签按上游 FC 比例放大（x 9%–91%、y 22.8%–86.3%），封面几乎铺满正面，更像红白机卡带；
  - 长按 Y 选择卡片同样跟着换成红白机卡带造型。
- 渲染表测试加入 FC 卡；新增 FC 卡带尺寸/标签占比/顶部凸沿/底边断言。
- 注：上游 slot 的 FC 卡面优先读卡上 System/assets/carts/cart_fc.png 图；linkSlot 仍用内置矢量轮廓（不引入外部贴图依赖）。
## v0.1.29（未发布）

- **美化长按 Y 的选择卡片**：不再画纯色矩形，改为「当前高亮卡带的缩小版」——
  - 圆角深色面板（switch_style 的 16px 圆角 + 描边），标题沿用电源菜单的强调色竖条样式；
  - 每张卡片用真实卡带绘制管线（形状、壳色与货架一致，选项文字印在卡带标签上，自动换行/缩小）；
  - 选中卡片上抬 14px、带投影、全亮，其余卡片 0.55 透明度后退（与货架侧卡一致），选中卡片下方 3px 强调色下划线；
  - 保留 ←→ 选择、A 开始、B 关闭以及所有请求参数不变。
- slot-ui 新增 labelled_cart_face / labelled_cart_shadow，复用既有卡带美术与阴影。
- 测试：迷你卡带的形状/标签/阴影，选择器绘制（选中抬起且更亮、未选中变暗、强调色下划线、面板与标题都在）。
## v0.1.28（未发布）

- **长按 Y 改为「注册 + 选择」**：带 `manual` 动作的 mod 不再直接接管长按 Y，而是出现在长按 Y 弹出的卡片里，与内置的「同步云存档」并列。
  - 没有启用的手动 mod 时行为不变：长按 Y 直接云同步，不弹卡片；
  - 启用 1 个 mod → 2 张卡片，启用 2 个 → 3 张（例如 `同步云存档` / `同步 SaveDeck 电池存档桥` / `同步 GBAStation 电池存档同步`）；
  - ← / → 循环选择，A 开始，B 关闭；同一 mod 的多个手动动作各占一张卡片；
  - 冲突页「重试」仍直接走云同步；云同步选项继续遵循同步方式的 `--only` 限制。
  - 选中 mod 后由 mod 脚本报出的冲突，弹窗标题会带上 mod 名称（`<mod 名称> · <标题>`），确认后用 `--choice` 重跑**同一个** `mods run --id --action`，不会退回云同步。
- **CLI**：`linkSlot mods run` 支持 `--id` / `--action`，只运行选中的那一个手动动作（app 选择卡片时这样调用）。
- 测试：卡片列表与标签、选云 / 选 mod 的请求模式与参数、B 取消、无 mod 时直接云同步；原「接管」测试已按新行为改写。
## v0.1.27（未发布）

- **异常退出留痕**：运行期间在 `Config/linkSlot/last-run.txt` 记下「正在玩的卡 + 是否联机」，正常重启/关机/修复会删除；若上次是崩溃或异常掉电，启动时在 `Logs/linkSlot.log` 写一条 `previous run ended unexpectedly (cart=…, linked=…)`，方便把「联机中途断开」直接归因到主机异常退出。
  - 标记只在游戏运行或联机打开时存在；回到卡带架即清除，不会误报。
  - 正常退出后的一两帧里不会再写回标记（`shutting_down` 守卫生效）。
- 测试：残留标记被识别并写日志后清除、干净启动无提示、重启/关机清理、标记文本规则（无、仅联机、游戏、游戏+联机）。
## v0.1.26（未发布）

- **Web「关于」页新增「一键导出日志」**：把 `Logs/` 下全部日志（含 `crash/` 崩溃记录与 `crash/cores.log`）连同 `version.json` 打成一个 zip 下载，文件名带设备型号与本地时间，例如 `rg34xx_20261029223000_log.zip`。
  - 新增接口 `GET /api/logs/export`，用内置的 stored-zip 写入器（不引入压缩依赖）；单文件上限 8 MB、整包 32 MB，超限文件跳过；不会打包 `Config/`（WebDAV 密码不在里面）。
  - 页面上有「正在打包 / 已导出 xxx / 导出失败」状态提示。
- 测试：导出文件名格式、zip 结构（中央目录条目数）、包含日志与 `version.json`、不泄漏 `Config` 内容；静态资源测试钉住新按钮 id。
## v0.1.25（未发布）

- **升级重启改走干净路径**：升级脚本不再自己 `reboot`，只写 `state=rebooting`；主程序收到后按「重启」菜单同样的流程收尾（停 Web 服务、卸 WiFi、落盘、释放日志）再 `reboot`，失败时依次尝试 `/sbin/reboot -f` 与 `poweroff`。这修掉了升级后偶尔"黑屏不重启、要长按电源才开机"的问题。
- **FC 遮罩改为左右选择**：读取 `Overlay/FC/*.png`（`FC01.png`、`FC02.png`…），菜单行显示「无 / FC01.png / FC02.png …」，左右循环选择；`Config/linkSlot/slot.state` 的 `fc_mask` 改为存文件名（`none` 为无，旧 `1` 自动当作第一个文件）。遮罩值用动态文字渲染，文件名直接显示。
- 升级界面新增「升级完成 · 正在重启」状态与提示。
## v0.1.24（未发布）

- **菜单调整：新增「画面 → 遮罩」二级页**，FC 遮罩移入其中（画面 → 遮罩 → FC 遮罩）；「画面效果」恢复为四个着色器/调色板项。以后其它机种的遮罩（GB/GBC 等）可以直接放进这一页。
## v0.1.23（未发布）

- **Web 端下载日志自动改名**：下载 `Logs/` 下的日志时，文件名变为「日志名_设备型号_日期.log」，例如 `linkSlot.log` → `linkslot_rg34xx_20261029.log`。
  - 设备型号取 `slot-device` 的 slug（RG34XX 上是 `rg34xx`）；日期按 `Config/linkSlot/slot.state` 的时区偏移换成本地日期（`YYYYMMDD`）。
  - 其它目录/文件下载保持原名不变。
- 测试：`log_name` 纯函数（大小写、扩展名）、`Logs/linkSlot.log` 下载带型号与日期、普通文件保持原名。
## v0.1.22（未发布）

- **新增 FC 遮罩（屏幕贴图）**：`画面效果` 多一行「FC 遮罩」，打开后玩 FC 时把卡带根目录 `Overlay/fc.png`（720×480、带 alpha 开孔）叠在游戏画面上，菜单/提示仍在最上层。参考上游 `overlay` 方案，遮罩美术放在卡上，包内只带 `Overlay/README.txt` 说明格式。
  - 开关写入 `Config/linkSlot/slot.state` 的 `fc_mask=`；只对 FC 生效。
  - 前端把 PNG 解码后上传一次并缓存纹理；缺少文件时只提示一次 `slot: no FC mask at …`，不报错。
  - 构建脚本会把 `card/Overlay/` 一起打进发布包。
- 测试：FC 遮罩的开关持久化（`fc_mask` 往返）、`fc_mask_wanted` 的机种/开关门控、画面效果页的列表与循环。

## v0.1.21（未发布）

- **修复：偶发"加入后主机画面卡住、副机约 3 秒掉线"**。日志显示主机 `pair armed` 之后一直 `peer_hello=false`，于是 FC 锁步一帧都不肯跑；副机用完开局种子帧后等不到 frame 4，3 秒判失败并断开会话。根因是 FC 的 hello 只发一次，而它可能在对端仍在"会话窗口"（尚未挂接电缆）时到达，被会话层当成未知帧丢掉。三处修复：
  - **会话层缓存挂接前的电缆帧**：挂接时把缓存帧垫在实时 socket 前面重放（hello / READY / 状态 / 掩码都不会再丢）；
  - **FC hello 自动重发**：还没收到对方 hello 时每 0.5 秒重发一次，丢了也能自愈；
  - **挂接 2 秒仍没有 hello → 主动重新挂接**：不再干等到 3 秒超时才断线。
- 新增 `ReplayLink` 顺序测试（缓存帧先于实时帧）。日志新增 `link: replaying N cable frames…`、`cable: resending our hello…`、`link: attached but the peer's hello never arrived; re-attaching`。

## v0.1.20（未发布）

- **存档设置新增两个全局默认**：「默认插入时加载」「默认退出时保存」，位于存档设置页最上方。
- **每机种开关改为三态**：默认 / 开 / 关（左右任意方向循环 默认 → 开 → 关 → 默认）。显示「默认」时跟随全局默认；显式「开/关」后不再随默认变化。
- **没有单独设置行的机种（FC）跟随默认**，正符合"没单独设置的机种按默认"。
- 旧存档迁移：无新默认键的旧文件里，`1`（旧硬默认）视为跟随默认，`0`（明确关掉过）保留为关 → 升级后行为不变。
- 持久化：`Config/linkSlot/slot.state` 新增 `resume_load_default` / `resume_save_default`；每平台键写 `default` 表示跟随、`1/0` 表示显式。
- 插入加载、退出保存、60 秒自动保存、合盖、关机前 flush 全部走"生效值"（默认 + 覆盖）。

## v0.1.19（未发布）

- **画面效果按机种聚类**：顺序改为「GBA 着色器 → GB / GBC 着色器 → GB / GBC 调色板 → 色彩校正（全机种）」，两台机器的项各自相邻，最后一行是全机种通用的；「GB 调色板」改名为「GB / GBC 调色板」，色彩校正标注「（全机种）」。
- **「连发按键」移到「按键」页**（排在按键映射后面，标签「连发按键（GBA）」）：它本质是按键映射的开关，和按键映射放在一起更直观；游戏页只剩快进、快进声音、倒带、震动、存档设置。
- 说明：这轮**没有**做按当前平台隐藏菜单项——设置菜单是全局的，隐藏会导致"想改 GB 着色器还得先切到 GB 卡带架"，因此只做分组与改名。

## v0.1.18（未发布）

- **设置菜单按 B 方案重排**（一级 6 项，新增二级页）：
  - **画面**：屏幕与亮度（亮度、蓝光）、画面效果（GBA 着色器、GB / GBC 着色器、色彩校正、GB 调色板）
  - **卡带架**（新一级）：外观与显示（游戏标题、无封面用存档图、显示最近游玩）、卡带界面按键
  - **游戏**：快进、快进声音、倒带、连发按键、震动、存档设置（二级）
  - **按键**：快捷键一览、快捷键映射（二级）、按键映射（从游戏设置移入）
  - **网络设置**：不变
  - **系统**：日期与时间、合盖自动关机（从显示设置移入）、mod 管理（原一级）、系统升级、关于 —— 系统升级紧贴关于上方
- **B 键逐级返回**：二级页 → 一级页 → 卡带架，不再一次退回游戏；返回时停在原入口行。
- 修复 `b` 键在旧结构下的行为差异（旧版从子页直接回游戏/卡带架）。

## v0.1.17（未发布）

- **副机新增提示「主机重新开始了游戏」**：主机点「重新开始游戏」后，副机会先看到这一局断开（连接保留），当主机把同一张卡重开并重新挂接时，副机立刻弹出「主机重新开始了游戏」，说明画面"跳回开局"是主机的重启，而不是故障。
  - 判定：副机收到"这一局结束"帧时记下当时的卡带哈希；20 秒内对同一张卡重新挂接即认定为"主机重启"。主机退出到卡带架、或改成别的卡，都不会误报。
  - 主机侧不显示这条提示（它是执行重启的一方）。

## v0.1.16（未发布）

- **快捷键映射改成"按什么设什么"**：在 `M → 按键设置 → 快捷键映射` 里按 A 选中一行 → 弹出「设置「保存状态」」窗口 → **下一个按下的按键就是新绑定**（按住 SELECT 再按 = 组合键，如 `SEL+R1`）；**按 M 结束输入**。
- **冲突不写入**：如果按下的键已被别的快捷键占用，提示「按键重复，请检查」并继续等待输入，不会覆盖。
- **什么都没按就按 M**：弹「设为无？」提示"继续（这个快捷键设为无）/ 取消"——A 继续设为「无」（写入 `=none`），B 取消保持原绑定。
- 原来的左右切换循环仍然可用（兼容旧习惯）。

## v0.1.15（未发布）

- **修复：从 GBA 卡切到 FC 卡时永远配不上**。日志显示副机把 FC 卡**按旧的机种报告**出去了（`platform=0 core=0`，即 GBA/mGBA，而 ROM 是 FC 卡的）——因为切卡后 `app.platform()/core()` 要等新核心打开才更新，中间这段窗口里 `current_game()` 先报了一次"旧机器 + 新卡"。主机比对后认为机种不同（`agrees=false`），于是一直不挂接，副机画面停在插入流程。现在**只有当前运行的核心确实属于这张卡时才会通告**，并且通告里用卡带自己的机种。
- 说明：主机"FC 画面卡住"是上面这条引起的连锁（主机在等一个永远配不上的对端，暂停/恢复来回了多次），不是崩溃；日志里没有任何 panic。

## v0.1.14（未发布）

- **修复：点「加入」后弹窗不消失、像没反应**。接受邀请后 `consider_follow` 会在同一秒里**再问一次**（因为此时本机还没进入那张卡），第二次弹窗就留在了屏幕上，直到连接成功也没人关它。现在接受后记住"切换正在进行"，不再重复发问；挂接成功时也会主动关掉任何残留的加入弹窗。
- **加入后立刻有反馈**：点「加入」的瞬间提示「正在切换到主机游戏」，随后是切卡带架（自动跳到该卡所属的平台架）→ 插入动画 → 进游戏 → 与主机握手，这一串本身就能看出"在动"。
- 上一版已修的"跟随找卡按卡带自己的机种查找"继续生效，所以主机的卡在别的平台架上也能被自动切过去。

## v0.1.13（未发布）

- **修复：副机明明有卡，主机却说「对方没有这个卡带」**。跟随逻辑只在**当前显示的那一层卡带架**上找卡；副机停在别的机种卡带架（或卡带架首页）时就找不到，于是回了「缺卡」。现在改为按**卡带自己所属的机种**查找，并会自动切到对应卡带架、选中并插入这张卡（这就是你要的"自动跳到对应卡带"效果，不再需要额外动画）。
- **锁步的逐包诊断日志**（为排查"加入后双方都卡住"）：一个会话里前 40 个电缆包会打印 `cable: tx mask frame=…` 与 `cable: rx frame=… kind=… len=… accepted=…`，下次日志能直接看出是哪一侧的输入帧没到位。
- 仍待解决：日志显示两边都 `armed` 后**互相卡在 frame 4**（三帧种子之后的第一个真实帧），3 秒后各自断开（会话保留）。这一版先补齐诊断，下一份日志即可定位。

## v0.1.12（未发布）

- **联机成功时副机时间跟随主机**：新增时间同步帧（UTC 秒 + 时区偏移）。主机在**会话建立**时和**每次挂接**时各发一次；副机收到后立即设置内置时钟与偏移、写入存档，并提示「时间已与主机同步」。同步的是设备自己的时钟（日期/时间显示、相册与存档时间戳用它），不会去改 Linux 系统时间。
- 时区偏移也一并对齐，所以两台设备的"本地时间"显示一致（负偏移同样支持）。

## v0.1.11（未发布）

- **修复：跟着主机进去后一秒就掉线**。日志显示副机其实**已经加入成功**（跟随、插卡、通告、锁步 `armed` 只用 56ms），但 1 秒后副机的锁步判定"对方 60 帧没给输入"→ 判对方掉线 → 结束整个会话（主机那边看到的是 "peer ended the link"）。现在：
  - 锁步的耐心从 **60 帧（1 秒）提高到 180 帧（3 秒）**，加载/换卡/短暂停顿不再被误判；
  - 会话模式下锁步超时**只断开这一局、保留连接**（以前是直接结束会话），随后两边重新通告即可自动再接上；真正的掉线交给 5 秒 ping 超时判定。
- **联机调试日志再补一层**（都带 `[link]` / `cable:` 前缀）：
  - 核心暂停/恢复的**原因变化**（inserting/ejecting/polaroids/doze/handshake/menu，附 attached/paired/phase）；
  - 锁步等待：每 30 次等待打一行 `cable: waiting for peer masks frame=N waits=K`，恢复时打 `running again after K waits`，到阈值时 warn `calling the pair lost`；
  - 电缆建立与归还：`cable: begin player=… pairing=…`、`cable: released back to the session`。

## v0.1.10（未发布）

- **修复：联机连不上**。日志里双方都显示"the peer never announced, attaching anyway"和"the pair never armed"：游戏通告帧的**解码偏移错了一位**——`game_start_packet` 把名字长度写在偏移 11、名字从 12 开始，而 `decode_game_start` 从 12/13 读，于是两端都认为对方没发通告，于是各自盲目挂接、锁步永远配不上，3 秒后断开重来，循环。现在按真实布局解码，并补了通告帧的往返测试（含空名字、超长中文名截断）。
- **不再盲目挂接**：只有"对方从来没说过话"（旧版本）才在宽限期后直接交连接；对方只要发过 ping/通告（同版本），就等它的通告比对一致再挂接。宽限期从**这一局开始**算，而不是从 socket 建立时算，避免"先连上、过一会儿再进游戏"时立刻盲挂。
- **联机日志加厚**（调试级别，都带 `[link]` 前缀）：session 建立时的平台/核心/卡带/阶段；收到对方第一帧（判定"对方也是会话"）；通告与收到通告的完整身份（名字/平台/核心/ROM 哈希/是否一致）；拒绝、结束、挂接（电缆或 netpacket、player、ROM）、配对 armed 耗时、静默超时耗时、跟随决策（有卡就提议切换、没卡就问是否下载）、开核心时的 serial/player/clean。

## v0.1.9（未发布）

- **网页版「系统升级」上传加进度条**：上传版本包时显示百分比与「已发送 12.3 MB / 11.1 MB」，字节发完后进度条转为"校验中"的流光动画（设备解包校验阶段），完成或失败后自动收起。改用 `XMLHttpRequest` 的 `upload.onprogress`（`fetch` 拿不到上传进度），错误处理与其它接口一致。
- **「重新开始游戏」改为原地重开**：点一下就从这张卡的开头重来，不再走"退卡 → 回卡带架 → 再插卡"的流程（0.1.7 是退出再进；0.1.8 一度改成需要按住 A，现一并去掉）。重开前仍会像退卡那样写入电池存档与即时存档的 resume 状态，所以相册里那一局还在；核心随之换成全新的一份，游戏从标题/开头开始。
- **快捷键映射可以设成「无」**：在 `M → 按键设置 → 快捷键映射` 里左右切换时，会经过「无」这一档，选中后该快捷键彻底失效（写入 `Config/linkSlot/shortcuts.txt` 的 `=none`，重启后也不会回落到默认键）。这一页的最后新增「**重置快捷键**」一行，按 A 把所有快捷键恢复默认并立即生效。

## v0.1.8（未发布）

- **修复：联机一连上就弹「对方已断开」**。保活计时原本从开机算起，设备在卡带架上放了一会儿再去联机，socket 刚打开就被判成"对方静默"，日志里每帧刷一行 `the peer went quiet`，并立刻弹出断开窗口（rg34xx / rgsp 两端日志都能看到）。现在计时从 **socket 建立的那一刻**开始；没有 socket 时也不再跑保活判断。
- **修复：游戏内「重新开始当前游戏」**改为**按住 A**（约 0.7 秒）才执行，点一下不会立刻重开；菜单里这一行也标成「重新开始当前游戏（按住A）」。
- **调整：联机中按「联机」/`SELECT+M`** 现在三机种统一打开「联机管理」页；要断开得在页里选「断开联机」，再确认一次。以前 GBA 会直接弹"结束联机？"，导致想重连/换卡时被这个窗口挡住。

## v0.1.7（未发布）

> v0.1.35 已移除本节的「从主机下载 ROM」；联机会话只保留手柄/进度中继、游戏通告、时钟同步和心跳。

- **缺卡可以直接从主机获取**（联机中、主机开始游戏时）：副机弹「本机没有「X」」→「从主机下载」/「取消」（10 秒不选算取消）；主机弹「对方想获取「X」（16.0 MB）」→「发送」/「拒绝」（每次传输都要主机确认，2 分钟超时算拒绝）。
- **传输**：走会话已有的 socket，32 KB 一片、每帧最多 128 KB；双方都有进度面板（百分比 + MB）并可「取消传输」。数据先写 `Games/<平台>/<名字>.part`，收完按 ROM 哈希校验、再原子改名；重名自动加 `(2)`，名字做净化（禁止路径分隔符、限长、非法字符替换），单文件上限 64 MB。
- **成功后自动接上**：重扫卡带架、插入刚下载的卡（核心跟随主机），随后按既有流程与主机握手开局。
- **失败有明确文案**：对方没有发送 / 无法保存这张卡 / 游戏太大，无法传输 / 传输未完成，没有保存；半截文件会被删除，不会留在卡带架上。
- 支持 FC、GB、GBC、GBA 四类机种；gpSP/mGBA 的会话都适用（传输只发生在没有电缆挂接的时候，不影响对局同步）。
- 注意：**两端都需要 0.1.7 及以上**才能互相获取游戏；这是设备间的文件传输，请只传输你有权使用的 ROM。

## v0.1.6（未发布）

- **主机侧也有反馈了**：主机开始一局可联机的游戏而对方还没进来时，提示一次「等待对方加入…」；对方接受并接上后提示「对方已加入」（只提示主机——副机刚回答过自己的确认框）。同一条通告被拒绝/缺卡时，主机仍看到原有的「对方没有切换」「对方没有这张卡」。
- **会话里的菜单会暂停游戏（单机时）**：之前会话存在就不暂停，导致"是否加入"的确认框浮在一个继续运行的单机游戏上；现在只有真正接上（电缆连接中）时才不暂停，其余情况菜单照常暂停。
- 两个新提示并入现有 toast 体系（标题/首字面自动生成，不新增资源）。

## v0.1.5（未发布）

- **跟随会一并切换核心**：主机用哪个核心跑主机那张卡，副机在跟随时就采用哪个核心（例如主机切到需要无线适配器的卡、用 gpSP 跑，副机也切到 gpSP）。核心选择写在副机那张卡的 `selected_core.txt` 里，插卡前完成，不再出现"两边都插了同一张卡却各自单机"的情况。
- **不支持联机的卡只跑单机**：会话中插入一张在本机核心上无法联机的卡（例如 mGBA 下的无线适配器专用游戏、gpSP 下的普通卡），本机不再向对方通告这局游戏、也不尝试挂接，并提示一次「不支持联机」。会话保持，换回可联机的卡会自动恢复。
- 会话的传输方式按**当前核心**判定（而不是平台）：同一局在 mGBA 上是锁步电缆、在 gpSP 上是 netpacket，跟随换核心后自动走对的那条。

## v0.1.4（未发布）

- **gpSP 也变成"会话"**：GBA 用无线适配器核心（gpSP）联机时，退卡、换游戏同样不断线；每插入一张卡，会话把 socket 重新交给核心，由 gpSP 自己的联机协议在新游戏里重新配对。
- **跟随的差别写清楚**：gpSP 不能把主机的进度传过去——副机只会被换到同一张卡，然后两边各自进游戏联机一次；「联机管理」页会显示「gpSP 连接：不传进度 / 进游戏后两边各自联机」。
- **兼容旧版本**：如果对方是不发 `GAME_START` 的旧版本，本机会在 1.5 秒宽限期后按老方式直接把连接交给核心（电缆侧仍走 hello/BIOS/状态校验），不会卡住。
- 归还连接时一并停掉 netpacket 状态（`stop_link` + 清空队列），避免换卡后旧游戏的握手残留。
- 边界：gpSP 的进度同步永远做不到（libretro netpacket 没有注入对方状态的接口），这是协议限制，不是实现取舍。

## v0.1.3（未发布）

- **GBA / GB / GBC（mGBA）也变成"会话"**：和 FC 一样，连上一次之后退卡、换游戏不断开；socket 归会话所有，游戏只是借用。同一套锁步电缆、同一套握手门闸（双方就绪前不起跑）。
- **没插卡也能开局**：`网络设置 → 联机管理 → 开始联机` 对 mGBA 机种同样可用；之后插入的第一张卡会以联机模式打开核心。
- **跟随**：主机换卡时副机同样收到确认框；按 ROM 内容哈希在本机找卡（GBA 卡最大 32 MB，哈希只算一次并缓存）。缺卡/拒绝/忙的三种回执与 FC 一致。
- **联机会话里可以自由单机玩**：只有"已接上"（有游戏在跑、电缆真实连接）时才禁用倒带、读档与快进；会话空转、双方各玩各的时候这些功能照常可用。
- 边界：gpSP 的联机走 libretro netpacket（每局一条连接），**暂不适用**会话化，留待下一版；GBA 联机方式（有线/无线适配器）在会话中的协商同样在下一版补齐。

## v0.1.2（未发布）

- **FC 联机变成"会话"**：连上一次之后，退卡、换游戏不再断开连接。以前每条电缆都绑在一张卡上，一退卡就关掉热点和 socket；现在 socket 归会话所有，游戏只是临时借用，退卡只结束这一局。
- **网络设置 → 新增「联机管理」**（`M → 网络设置 → 联机管理`）：显示本机是主机还是副机、对方设备名、两边各自在玩什么；未联机时可以「开始联机」（创建/加入），已联机时可以「断开联机」。没插卡也能从这里开局，不必先启动一个游戏。
- **游戏内「联机」按角色给信息**：FC 会话已连接时，点「联机」不再只能结束联机，而是打开上面这页；`SELECT + M` 同样。
- **自动接上**：两边各自开始同一张 FC 卡后，长按/进入游戏即自动建立锁步（主机传状态+SRAM，副机恢复后双方才起跑）；两边卡不同时只结束这一局并提示「对方的游戏不一致」，会话保留，换到同一张卡会自动再连上。
- **副机跟随（P2）**：主机开始一张新卡时，副机会收到「主机开始「X」」的确认框——A 加入（自动退卡、按 **ROM 内容哈希**找到对应卡并干净插入，然后照常握手），B/10 秒不选就是拒绝。拒绝或缺卡都会回一帧给主机：主机侧显示「对方没有这张卡 / 对方没有切换 / 对方现在无法切换」，主机继续单机玩、会话不变。
- 副机的「联机管理」页多一行「加入主机游戏《X》」（错过确认时的手动入口）；缺卡时副机显示「本机没有主机那张卡」并带游戏名。
- **保活与掉线（P3）**：没有游戏在跑时每秒 PING 一次，5 秒没有任何回音就判定对方断开并弹「对方已断开连接」；游戏中的断线仍由锁步的静默计时负责。只读卡、正在写入的卡、单卡带卡切换失败会回「对方现在无法切换」而不是卡住。
- **设备名**：新增 `Config/linkSlot/device_name.txt`（缺省取系统 hostname，16 字节内），随握手帧交换，「联机管理」里显示为「对方：xxx」。
- 边界：GBA/GB 联机保持原来的"每局一条电缆"逻辑不变；FC 会话在退到卡带架、设置页、联机管理页期间都保持。

## v0.1.1（未发布）

> 版本号从 0.0.47 直接跳到 0.1.1（0.0.48 从未发布，其内容并入本版）。

- **mod 有了优先级**：`mods/<id>/mod.json` 新增可选字段 `order`（`-9999..=9999`，默认 100，**数字越小越优先**）。同一时机的动作按 mod 优先级、动作优先级、名称排序；旧 mod.json 不带这个字段时按默认值处理，不用改任何文件。
- **长按 Y 只有一个赢家**：多个 mod 都声明了 `manual`（手动）动作时，只运行优先级最高的那一个，其余的会在日志里写明「优先级较低，长按 Y 已跳过」。两个存档桥（GBAStation / SaveDeck）不会再对同一个 `.sav` 各跑一次、互相看到对方刚改过的文件。
- 「mod 设置」页按优先级从高到低列出，状态行显示 `优先 N`；选中后 **← / →** 直接把该 mod 上移 / 下移，顺序会写成 0 / 10 / 20… 存回各 mod 的 `mod.json`。排在最上面的就是长按 Y 生效的那个。
- 只探测赢家的联网端点：低优先级 mod 的 `base_url` 即使指向局域网，也不会再为一次不会执行的动作把 WiFi 拉起来。
- 示例 mod（GBAStation 1.3.1 / SaveDeck 1.5.1）的 `mod.json` 显式写上 `order`，README 说明冲突与调整方法。两个都用默认值时按名称排序，GBAStation 在前。
- **SaveDeck mod 1.5.1**：在 linkSlot 里玩过、但 SaveDeck 里还没保存过这个游戏时，长按 Y 会弹窗「SaveDeck 里还没有这个游戏」，提示先到 SaveDeck 打开并保存一次再回来同步；弹窗那次不写任何文件，确认后以 noop + 同一句建议结束（`diagnose` 只给文字、不弹窗）。这条完全在 mod 里实现，linkSlot 本体无改动。

## v0.0.47（未发布）

- **游戏内 M 菜单扩成六项**：`即时存档相册` / `金手指` / `快捷键一览` / **`联机`** / **`重新开始当前游戏`** / **`退出游戏`**，仍然一页放下，不需要左右翻页。
- 排序按「越靠下越会结束当前这一局」来定：三个只读项在前，联机次之，两个会结束的动作压在最后，避免一按 M 就落在危险项上。原来占最后一格的 `返回游戏` 行去掉（B / M 本来就能返回，面板底部也写着）。
- `联机` 等同 SELECT + M：直接进联机画面；联机进行中则先弹「结束联机」确认框，不会静默踢掉对方。
- `重新开始当前游戏`：先正常存盘（电池存档 + 恢复存档），退卡后立刻以「从头启动」的方式把同一张卡插回去，**不读回**刚写的自动存档，所以是从片头开始。
- `退出游戏`：先存盘再退卡回卡带架；长按 M 一秒仍是同一个动作，现在还能看见进度。
- 两个会结束的动作都会先存一份，所以误按之后仍能从「即时存档相册」读回刚才的进度；单卡带的卡也能「重新开始」（普通退卡仍按原规则拒绝）。
- **修复 M 键「不灵敏」并改成按下即响应**：原先只把「按住 < 250 ms」的松手当作短按，250 ms–1 秒之间的按压既不打开菜单也不触发长按退出，等于被丢掉（卡带界面和游戏内都是）。现在 **M 一按下菜单就出来**，不用等松手。
- **长按 M 退出变成可见、可取消的握手**：游戏内按住 M 约 0.3 秒后，底部浮出「退出游戏 / 继续按住 · 松开取消」卡片和进度条，按满 1 秒存盘退卡，中途松手即取消（卡片消失、菜单留着）。普通点按完全看不到这张卡；单卡带的卡不会出现进度条（那种情况退卡本来就会被拒绝）。

## v0.0.46（未发布）

- **FC 支持联机**：两台 H700 走同一个 WiFi 热点直连（沿用 GBA 联机那套 `slotlink.sh`），各插同一张 `.nes` 卡，一台「创建联机」、一台「加入联机」，就能一起玩 2P 游戏（主机 = 1P，加入方 = 2P）。联机界面完全复用 GBA 那套（连接动画、寻找玩家、已连接、失败提示）。
- 锁步方式：主机先把当前存档状态与电池存档发给加入方，两边从同一个起点开始，之后每帧交换输入（3 帧延迟）。因此双方**显示同一画面**，是「同一台 Famicom 接两个手柄」的语义。
- **身份校验**：连接开始时双方各自报出「协议版本 / 机种 / 核心 / ROM 内容哈希」，不一致直接提示「对方的游戏不一致」，绝不会把 A 游戏的存档灌进 B 游戏。该握手对 GBA 联机是可选（与 0.0.45 双向兼容），对 FC 是必需。
- FC 联机不重载核心、不写 `selected_core`、不做 BIOS 校验（FC 没有 BIOS），也不显示「SELECT 模式 / 无线适配器」这类 FC 不具备的联机方式。
- 联机中照旧禁止金手指、快进、倒带、云同步与改 mod。

## v0.0.45（未发布）

- 修复 FC 卡带在「显示设置 → 无封面用存档图」开启时**拿不到回退封面**的问题：找出最新存档截图的代码写死了 `mgba/gpsp` 两个核心目录，FC 的 `States/FC/fceumm/<游戏名>/` 永远扫不到，于是卡带只能显示程序生成的文字标签。现在按 `Core::EVERY` 遍历全部核心，退出游戏回到卡带架时 FC 与其它机种一样用最新存档截图当封面（开关默认仍关闭）。
- 顺带把「同一游戏名在不同机种」的隔离钉进测试：`States/GBA/mgba/Emerald` 不会被 `States/FC` 的 Emerald 卡带借用。

## v0.0.44（未发布）

- **新增 FC（Famicom / NES）机种**：`Games/FC/` 下的 `.nes` 卡带，由 fceumm 核心运行；封面走 `Labels/FC/<游戏名>.png`。
- 画面管线从「固定 240×160 画布 + 3 倍缩放」泛化为「按机种画布 + 居中整数缩放」：GBA/GB/GBC 仍是 240×160 @3×（逐像素不变），FC 是 256×224 @2×（512×448 居中）。启动选项裁掉 fceumm 的上下各 8 行 overscan，帧高从 240 落到 224。
- 帧尺寸随帧走：`Frames`/`FrameRef` 携带宽高，缩略图按帧自己的尺寸编码（以前写死 240×160）。
- FC 的即时存档、电池存档、快进、倒带与金手指走与其它机种相同的路径：`States/FC/fceumm/<游戏名>/`、`Saves/FC/<游戏名>.sav`。
- FC 复用 Game Boy 的着色器档位与十键手柄表（方向 + A/B + 选择/开始 + 连发 A/B）；`fceumm_turbo_enable` 默认开启，否则 X/Y 连发无效。
- 构建链加入第三个核心：新增 `cores/fceumm/build.sh`（自编译，pin commit）、`licenses/fceumm-GPL-2.0.txt`、`taskfile.yml` 的 `core:fceumm`、`build/aarch64-linux.sh` 的核心获取/组装/校验，以及发布前检查。
- 云同步 CLI 接纳 FC：`linkSlot sync/push/pull/status --platform FC --emulator fceumm`，`.nes` 自动发现；`--emulator` 增加平台配对校验（`fceumm⇒FC`、`gpsp⇒GBA`，mGBA 不能用于 FC），未知平台的扩展名不再借用 GB 的。
- **本版不支持**：FC 联机（FC 真机无联机线，fceumm 无 libretro 联机接口）、`.fds`（需 `BIOS/disksys.rom` 与换面键）、FC 4 人/光枪外设。

## v0.0.40

- 「无封面用存档图」回退封面改为游戏退出时实时重建：退出动画结束回到卡带架后，重新读取该游戏最新的 `States/.../*.png` 并替换卡带封面，无需重启。
- 只在退出时卡带仍没有真实 `Labels` 封面时刷新；已有封面的卡带不处理。回退封面只存在于渲染/缓存层，不写入 `Labels`，因此重启后仍能继续区分“原本无封面”的卡带。

## v0.0.39

- 系统升级改为掌机弹窗确认；升级写入期间显示全屏“正在升级”提示并屏蔽所有按键，避免误操作。
- 「显示设置」新增「无封面用存档图」开关，默认关闭：没有 `Labels/<平台>/<游戏名>.png` 的卡带可回退使用该游戏最新的即时存档截图（`States/.../*.png`）作为封面；已有封面的卡带不处理。
- 切换该开关会重建卡带封面；封面来源和普通封面共享现有缓存/编码流程。

## v0.0.38

- 所有卡上日志统一写入 `Logs/`：`linkSlot.log`（含 CLI、云同步和 mod 日志）、`slot-library.log`、`input-trace.log`、`slot-startup-r2.log` 等。
- Web「云同步」和「mods」页改为读取 `Logs/linkSlot.log`；旧 `Config/linkSlot/linkSlot.log` 在启动时自动迁移/合并。
- mod 的执行日志继续带 `[mods:<mod>/<action>]` 前缀写入 `Logs/linkSlot.log`。
- mod 详情不再渲染目录树，只读取 README；文件浏览统一使用「文件」页，减少打开详情时的目录扫描和 DOM 渲染。
- GBAStation 示例 mod 1.3.0：同步成功后合并本机 `playtime.json` 与 GBAStation `playTime`；首次两边相加，之后按新增时长累加，并允许 mod 写入 `States/.../playtime.json`。

## v0.0.37

- 修复 Web「云同步」页选择「使用此方式」后只改了页面状态、没有立即保存的问题：选中其他同步方式现在会自动调用 `/api/sync/config` 保存 active。
- 掌机「云同步方式」页面每秒检查一次 `storages.toml`，Web 端切换后已打开的掌机页面也会更新，不再继续显示旧的第一个同步方式。
- 保存失败时 Web 会恢复原来的 active 状态并提示错误。
- 修复 Web 导入 mod ZIP 时带 `action_id` 的新动作被当成“必须已存在”而拒绝的问题：现在保留 `actions/<id>` 导入，GBAStation mod 的 `actions/sync` 能正确创建。

## v0.0.36

- 新增掌机「系统设置 → 系统升级」：Web「关于」页上传带 `version.json` 的新版本包后，用户在掌机确认即可替换 `System/` 并自动重启。
- 升级包校验：版本必须更高，只允许 `System/**` 和 `version.json`，逐文件 SHA-256 校验，限制 ZIP 大小/解压量，拒绝路径穿越。
- 升级安装使用独立 helper：备份旧 `System`、逐文件临时名替换、保留 `slot.original`、校验新 `linkSlot` 可运行，成功后自动重启；失败自动恢复旧系统。
- Web「关于」页只负责上传和状态展示，不提供网页端执行升级/重启按钮；安装必须由掌机物理确认。
- 新增 `version.json` 构建清单；v0.0.35 及更早版本没有升级入口，需要先手动安装 v0.0.36。

## v0.0.35

- 修复 Web 导入 mod ZIP 时动作目录 id 被重新生成的问题：导入现在保留 `actions/<id>` 的 id，并保留 `boot_delay_minutes`。
- Web 导入支持 `after_boot` 动作；旧 mod 页面编辑动作未提交 `boot_delay_minutes` 时保留原延迟，不重置为 0。
- GBAStation 示例 mod 1.2.0：
  - 管理页「游戏映射」改为逐行填写「linkSlot 游戏名 → GBAStation id / 标题 / ROM 文件名」，不再要求用户手写 JSON；保存时仍写入 `config.json` 的 `games` 对象。
  - 兼容旧导入生成的 `a-...` 动作 id：优先找 `sync`，找不到时回退到 manual 动作，不再误报「没有找到 sync 动作」。
- 长按 Y 的执行行为不变；此前的红字只是管理页找不到硬编码 id，实际 manual 动作一直正常。

## v0.0.34

- 新增 mod 执行时机 `after_boot`：设备启动后按动作的 `boot_delay_minutes`（0–1440 分钟）自动执行。
- 设备端由 `slot` 按系统 uptime 调度，每个 after_boot 动作独立执行；同一系统启动内通过 `Config/linkSlot/boot-mods.json` 记录，避免 app 重启后重复。
- 新增 CLI `linkSlot mods boot --id <mod> --action <action>`，动作运行时 `ctx.unit == "boot"`，无游戏/单元上下文。
- Web mod API、mod bridge、文档与 AI 提示词支持 `boot_delay_minutes`；`mods list` 显示延迟。
- after_boot 不参与云同步或 manual；设备游戏/同步中会延后，失败最多重试 3 次（60 秒间隔）。

## v0.0.33

- Web 管理页新增「文件」页：浏览存储卡目录，支持下载、上传（单文件 32MB）、新建文件夹、改名、移动、删除、图片预览与文本预览。
- 文件接口带路径穿越、符号链接逃逸和写保护校验；`Config/` 目录含凭据，不列出、不可读；`System/` 可读但不可写。
- 文件操作沿用 `X-Slot-Web: 1` 与设备可写状态检查；读写失败返回明确错误。
- 文件页沿用现有单页样式，新增面包屑导航、文件表格和预览弹窗。

## v0.0.32

- 移除已废弃的 linkSave 公共备份设计：CLI `linkSlot linkSave put|get|diff`、独立 `[link_save]` 配置、按 core 的远程备份布局、Web `/api/linkSave/*`、Web 管理页 linkSave 卡片及相关测试/文档全部删除。
- 保留 `linkSlot` 主同步、云端冲突处理，以及现有 `mods` 通用兼容方式；第三方前端应通过 linkSlot + mod 接入，不再使用 linkSave。
- 清理 linkSave 的测试 harness、SLOT 日志文案和项目书/README 当前说明。

## v0.0.31

- 一级菜单重组为 6 项：显示设置、游戏设置、按键设置、网络设置、mod 设置、系统设置。
- 「按键设置」收纳快捷键一览、快捷键映射、卡带界面按键；「系统设置」收纳日期与时间、关于。
- 新增「mod 设置」：列出已安装 mod，A 启用/停用，右侧为 WiFi 同款红色/灰色滑动开关；总开关写回 `mod.json`。
- 菜单页面标题和圆点索引扩展到按键设置、系统设置等子页；B 逐级返回。
- 包含 v0.0.30 的 SaveDeck 1.5.0 manual 冲突选择与 WebDAV MOVE 安全回退。
- 已构建 `linkslot-v0.0.31-h700.zip`（SHA-256 `147B20C3EABC932F63AA0EBFA8B1BED90DBC97CFD72E871D67BB8CB116399911`）、`linkslot-mod-gbastation-battery-sync-v1.1.0.zip`（`02F53F2B4C49AC0ED0EE149A7EE9243E88EB0633205EFD15A0DDA66A73DDE7A9`）和 `linkslot-mod-savedeck-battery-bridge-v1.5.0.zip`（`68AB8B35BAA309ECBE27BF63DEFBF47BC68A1FB0149AB717D79175423890BDA1`）；版本包只含原版内容，mod 包独立，历史包保留。

## v0.0.30

- SaveDeck 示例 mod 升级 1.5.0：动作改为 manual（长按 Y），只同步当前卡带；`on_conflict=ask` 默认在冲突/首次同步时用 `mods.choose` 弹窗选择本地或 SaveDeck，B 取消不写文件。
- SaveDeck 管理页增加 `ask` 冲突策略和 manual 动作时机；README/配置示例更新为手动工作流，并保留 1.4.0 的平台映射。
- WebDAV mod 写入的 `put_atomic` 在 MOVE 失败（含 409）时增加安全回退：备份原 archive、校验、直接 PUT、校验失败恢复；清理临时文件并报告备份路径。
- `slot-ui` 项目版本号同步为 0.0.30。
- 已构建 `linkslot-v0.0.30-h700.zip` 和 `linkslot-mod-savedeck-battery-bridge-v1.5.0.zip`；版本包只含原版内容，mod 包独立；历史包保留。

## v0.0.29

- 新增通用 mod 选择弹窗 API `mods.choose{...}`：manual 动作可请求用户在 2–4 个选项中选一个，设备端用通用 modal 显示，A 确认 / B 取消。
- CLI `linkSlot mods run` 新增 `--choice key=option`；首次需要选择时输出 `LINKSLOT_RESULT=choice` 与 `LINKSLOT_CHOICE=<json>`，设备用已选值重新运行同一动作。
- 新增 `ctx.choices`；`mods.choose` 写成可恢复检查点，发出选择后宿主拒绝后续文件/HTTP 写操作，避免脚本在弹窗等待期间写坏数据。
- 卡带界面新增选择 modal（↑/↓ 选择、A 确认、B 取消），选择过程不计入 120 秒同步超时；取消不写任何文件。
- GBAStation mod 1.1.0：`first_sync=ask` / `on_conflict=ask` 改为设备弹窗选择，不再要求到管理页改配置；旧版 linkSlot 自动回退为提示。
- 已构建 `linkslot-v0.0.29-h700.zip` 和 `linkslot-mod-gbastation-battery-sync-v1.1.0.zip`；版本包只含原版内容。

## v0.0.28

- mods 新增第六个动作时机 `manual`：卡带界面长按 Y 时，存在启用的 manual 动作就执行 `linkSlot mods run`，不再执行云同步；停用 mod/动作即恢复。
- 新增 CLI `linkSlot mods run`，可脱离 WebDAV 配置为当前卡带运行 manual 动作；联网检查改为探测该 mod `config.json` 里的 `base_url` 同伴设备。
- Lua 新增受控 `http` API：只能访问当前 mod `config.json` 的 `base_url` 来源，支持 GET/POST/PUT、路径段与 query 编码，16 次/64 MiB，不跟随重定向。
- Lua 新增 `ctx.mod.config`、`ctx.mod.config_error` 与 `mods.report`；manual 动作可用单行中文结果驱动卡带界面横幅。
- Web 导入/API 速查、`card/mods/README.txt`、用户文档和 mod API 文档同步更新。
- 新增 GBAStation 电池存档同步示例 mod `workdoc/examples/gbastation-battery-sync/`（1.0.0）：通过 GBAStation Web 服务双向同步 `.sav`/`.srm`，支持首次方向、冲突策略、覆盖前备份和上传后校验。
- 已构建 v0.0.28 和 GBAStation mod 1.0.0：`linkslot-v0.0.28-h700.zip`、`linkslot-mod-gbastation-battery-sync-v1.0.0.zip`；版本包只含原版内容，mod 包独立。

## v0.0.27

- mod.json 新增可选 `author` 字段；Web 列表和详情展示作者，未填写时显示「无作者信息」。
- 导入/导出和 CLI `mods list` 保留并展示作者。
- SaveDeck 示例 mod 升级 1.3.2，作者标记为 linkSlot。
- 已构建 v0.0.27 和 mod 1.3.2。

## v0.0.26

- 修复 sandbox iframe 未允许表单提交，导致 mod 管理页「保存配置」「保存动作」按钮点击无反应的问题。
- iframe sandbox 增加 `allow-forms`；SaveDeck 页面同时改为按钮直接点击保存，不依赖表单 submit。
- SaveDeck mod 升级 1.3.1。
- 已构建 v0.0.26 和 mod 1.3.1。

## v0.0.25

- mod 的 WebDAV 访问改为直接使用用户「云同步」里已配置的同步方式：所选方式的 `remote_root` 就是 mod 可访问的远程根。
- **移除兼容存档目录 / `mods.toml` / `/api/mods/compat`**；不再要求为每个同步方式另填路径。
- mod 页面只列出真实的 WebDAV 同步方式，不再生成 `savedeck` 之类不存在的默认 profile。
- `ctx.webdav.profiles` 的字段由 `compat_root` 改为 `remote_root`。
- SaveDeck mod 升级 1.3.0，`config.json` 默认 profile 为空，需在管理页选择实际同步方式。
- 已构建 `linkslot-v0.0.25-h700.zip` 和 `linkslot-mod-savedeck-battery-bridge-v1.3.0.zip`；旧包保留。

## v0.0.24

- 修复 Web「导入」无法识别独立 mod 包的问题：没有 `manifest.json` 的 ZIP 现在会扫描 `mods/<id>/mod.json`，并自动发现 actions/web/README/config。
- 保持要求 `web/index.html`；导入后作为新 mod 添加。
- 使用现有 mod 1.2.0 包即可；本次不重新打包 mod。

## v0.0.23

- mod 管理改为 **mod 自带 Web UI**：每个 mod 必须有 `web/index.html`；linkSlot 只托管页面、执行五个固定时机和提供受限 bridge。
- 内置 mod 详情只展示 README、只读目录树、打开管理页和卸载；移除内置动作列表/动作编辑器。
- 新增 sandbox iframe + `LinkSlotWeb` 受限 API：当前 mod 的文件/动作，以及只读本地存档、同步方式和兼容根；不能访问其它管理 API。
- 新增 mod 文件 API、`/mod-ui/<id>/web/*` 静态托管和 SDK；文件严格限制在 mod 目录内。
- 新 mod 只能通过完整 ZIP 安装；导入要求 `web/index.html`，ZIP 保留 web/README/config。
- SaveDeck 示例 mod 升级为 1.2.0，使用自带页面管理映射和动作；映射移入 `config.json`。
- 未打包；现有 v0.0.22 版本包和 mod 1.0.0 包保留。

## v0.0.22

- mod 增加版本号 `version`（默认 `1.0.0`，仅允许字母、数字、`.`、`_`、`+`、`-`，最长 32 字符），写入 `mod.json`、Web 列表/详情、ZIP 清单和 CLI 列表。
- Web 新建/编辑 mod 时可填写版本；版本同时参与 ZIP 备份和 mod 独立包命名。
- 独立 mod 包命名改为 `linkslot-mod-<mod名称>-v<mod版本>.zip`，ZIP 内仍以 `mods/<id>/` 为根，可直接解压到存储卡根目录。
- SaveDeck 示例 mod 后续升级至 `1.1.0`（支持 `game.name` 回退匹配和只读 `diagnose` 模式）；已构建的 `v1.0.0` 包保留。

## v0.0.21

- mods 改为 **mod 容器 + 动作** 两级结构：列表只显示 mod 名称和总开关；点击 mod 后在动作列表管理具体执行。
- 每个动作有独立的执行时机、Lua 脚本、启用状态和执行顺序；mod 停用后其动作全部不执行。
- 新增 mod 详情、动作编辑、动作启停/删除、mod 卸载；动作删除进入 mod 的 `.trash/actions/`，卸载 mod 永久删除整个 mod 目录。
- 导入/导出 ZIP 改为新版动作结构；旧版 schema 1 单脚本 mod、旧 JSON/旧单脚本 ZIP 不再支持。
- SaveDeck 示例 mod 转换为 mod + `actions/sync/` 结构；具体 SaveDeck 逻辑仍在 mod 内。

## v0.0.20

- Web「存档」页的每个即时存档/电池存档增加「删除」按钮；删除前确认，只删除本机文件，不删除云同步、linkSave 或远端备份。删除即时存档时同时删除同名缩略图。
- 设备只读（游戏/同步中）时删除按钮禁用，服务端同样用 `X-Slot-Web` + writable 守卫；删除接口只接受 `States/`/`Saves/` 下的 `.state`、`.sav`、`.srm`。

## v0.0.19

- 新增通用 `after_sync` 时机和 `zip` Lua API（list/read/build，支持 store/deflate，带安全限额）；`after_sync` 使用 64 次请求/128 MiB 的同步级远程额度。
- Web「mods」导入/导出改为 ZIP 备份包（`manifest.json` + 每个 mod 的 `mod.json`/`main.lua`），旧 JSON 备份仍可导入；ZIP 额外文件当前提示跳过，留给后续扩展。
- 新增 SaveDeck 电池存档桥示例 mod（`workdoc/examples/savedeck-battery-bridge/`），全部 SaveDeck 格式/冲突逻辑在 mod 中，linkSlot 不含 SaveDeck 专用代码。

## v0.0.18

- Web「mods」页详情改为弹窗，列表每行增加「编辑」按钮。
- 新增 mods JSON 导入/导出：可备份全部 mod，导入时校验字段；同名或同 id 会询问是否覆盖，取消则作为新 mod 导入。

## v0.0.17

- 新增 mods（Lua 脚本）：通用适配框架，在同步的四个时机（上传前/上传后/下载前/下载后）调用卡上 mod。不内置 SaveDeck 专用适配，不承诺 SaveDeck 原生兼容。
- 新增 `mods/` 目录（`<id>/mod.json` + `main.lua`）与 `Config/linkSlot/mods.toml`（按同步方式配置兼容根目录，不保存凭证）。
- Web 新增「mods」页：mods 列表、编辑、语法检查、删除、兼容目录配置、API 速查与最近日志。
- CLI 新增 `mods list|check|test`；启用 mods 的构建 `linkSlot version` 输出 `mods=1`。
- 设备构建启用 `tls-rustls,mods`；新增 `test:mods` 在容器内跑 `cargo test -p linkslot --features mods`。
- 安全说明：mod 可读写 `States/`、`Saves/`、自身目录及兼容根；只启用可信 mod。

## [1.6.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.6.0)

- Runs on the RG28XX: its panel is mounted portrait, so slot turns the picture onto it. (#35)
- Pokémon Pinball: Ruby & Sapphire rumble. mGBA now sees the game's Game Boy Player check. You still need to turn rumble on in game settings. (#25)
- A red alarm shows when the SD card turns read-only or a save fails to write.
- A new shortcut for mute: SELECT + VOL+ / VOL-. The 34XX has a fake volume wheel so VOL+ + VOL- isn't possible. (#39)
- Game Boy cartridge clocks are kept in the .sav. (#22)
- The GBA cartridge clock keeps running on gpSP while the game is off.
- Large libraries now should boot faster, and the first frame shows sooner.
- Games start faster: resting on a cart reads its ROM ahead, so big ROMs no longer wait on the SD card when you insert them.
- Wallpapers are dealt from a shuffled deck, so none repeats until all have shown.
- PNG art is turned the way its EXIF orientation tag says.
- When slot crashes it logs where, and keeps that run's log in `crash/` to attach to a bug report.
- The BaseOS startup sound no longer leaves slot silent. (#20)
- A user defined `Config/linkSlot/bootlogo.bmp` will take precedence over the shipped one. (#30)
- Cart shell, core and video mode files are now `.txt` instead of `.ini`, so Chrome on Windows opens them. slot renames them on first boot. (#15)
- The grid shader's lines stay even on the RG34XX and at fractional scales, and the dot shader no longer darkens a white screen as much. (#26, #36)

## [1.5.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.5.0)

- Rumble regression fixed.
- The boot logo is built to the size of the one BaseOS installed, so it fits every panel instead of only 720x480.
- Runs on the RG35XXSP: the picture fills the 4:3 screen's width and a GBA SP bezel sits underneath while a game plays.
- Screen shaders chosen per platform: Off, LCD3x, Grid or Dot for GBA, and Off, Grid or Simpletex for Game Boy and Game Boy Color.
- SELECT + B / A in game steps back and forth through the screen shaders. A game's own soft reset that holds SELECT with A or B no longer reaches it; hold A on the carousel to start a game fresh instead.
- New settings: auto save on eject, turbo buttons and rewind can each be switched off.
- Settings are grouped into Screen and Gameplay pages, and every value wraps from the last choice to the first.
- Label art is cached on the card, so the shelf no longer stutters building cart faces. New labels are cached once at boot behind a Caching New Labels screen.
- Named palettes for Game Boy games: turn on GB Palettes in the Screen settings, then SELECT + L2 / R2 in game steps back and forth through mGBA's 48 palettes.
- The speaker no longer buzzes while nothing is playing. slot lets go of the audio device after 3 seconds of silence and takes it back when sound starts. Thanks to flo333 for finding it.

## [1.4.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.4.0)

- The volume bar shows a headphones icon while they are plugged in.
- Speaker and headphones keep their own volume and mute, and switch the moment you plug / unplug.
- Settings moved from `System/` to a new `Config/` folder, so replacing `System/` on update no longer resets them. slot moves them on first boot.
- The quick menu and power menu wrap from the last item to the first, and back.

## [1.3.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.3.0)

- The SP boots to a slot logo instead of BaseOS's. slot installs `System/assets/bootlogo.bmp` on first run and keeps the original as `bootlogo.baseos.bmp`.

## [1.2.2](https://github.com/BrandonKowalski/slot/releases/tag/v1.2.2)

- Fix for hitch in games caused by autosave. The autosave now writes to the card in the background.

## [1.2.1](https://github.com/BrandonKowalski/slot/releases/tag/v1.2.1)

- Shell colors from Cart Studio now apply to games with accented names.
- Clear GBA carts no longer show their circuit board above the label.

## [1.2.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.2.0)

- Hold X for turbo A and Y for turbo B.
- Carts on the shelf are larger, and shrink into the slot as they go in.
- Carts are drawn at their real proportions, so full label scans fit without cropping.
- Jumping a letter with Up or Down shows the letter in the slot.
- Saves now stick for games whose save is smaller than the core first reports, such as Golden Sun on mGBA.
- The seated cart no longer shows through the slot as a game starts.
- SELECT reaches the game as soon as it can no longer be the start of a shortcut.

## [1.1.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.1.0)

- Fast-forward runs several game frames per refresh, so it is properly fast, and rewind no longer records while fast forwarding.
- The About label credits BaseOS.

## [1.0.0](https://github.com/BrandonKowalski/slot/releases/tag/v1.0.0)

- Game Boy and Game Boy Color, each on its own shelf. L1 and R1 switch shelves, and carts are drawn at their own size in their own plastics.
- Two cores, mGBA and gpSP. Press START on a cart to open it and swap the chip.
- Link play between two RG SPs over WiFi: the link cable and the Wireless Adapter for Pokémon trades and Advance Wars, mGBA's link mode for Mario Kart, and Game Boy link for Tetris.
- A quick menu on the shelf for fast forward speed and sound, rumble, color correction, the date and time, and About.
- Game Boy games stretch to fill the screen with L1 and go back with R1.
- The real BIOS boot animation plays when the card has one.
- Per-cart shell colors, set in `cart_shell.ini`.
- Up and Down jump through the shelf a letter at a time.
- Your own folder layout on the card is kept, and slot runs on upstream BaseOS.

## [0.1.1](https://github.com/BrandonKowalski/slot/releases/tag/v0.1.1)

- The game holds still behind the power menu.
- Rewind records at every speed and replays exactly what happened.

## [0.1.0](https://github.com/BrandonKowalski/slot/releases/tag/v0.1.0)

- First release: a GBA-only shelf of cartridges with an insert scrape and clunk.
- The game in the slot resumes on the next boot. Closing the lid sleeps and saves.
- Save states with a switcher, rewind, fast-forward, brightness, blue light and volume.
- A power menu on a held POWER, and an About label.
