# H700 更新日志（累积式）

**适用平台**：Allwinner H700 掌机系列（RG34XX / RG35XX 系列等）  
**维护说明**：本日志按时间倒序累积记录面向 H700 平台的各项功能与性能优化，每次更新追加至顶部，保留完整历史。

---

## 2026-12-14（基于 v1.3.7：合并 test 上游更新 + 平台切换音效引擎、按游戏记忆同步卡与分平台 BGM）

**同步自 `test`（v1.3.7，`b3bf37f`）**：
* 蓝牙 Switch Pro 手柄玩家指示灯常亮支持、Web 端方形盒面（`BoxFronts/`）展示与导入/导出资源包携带（详见 `CHANGELOG.md`）。

**本轮新增功能与调整（已同步至 `dev-water-h700` 与 `test`）**：
* **平台切换音效引擎与 Web / 掌机双端管理（`audio/switch_sfx.rs` / `web/sfx.rs` / `quick_menu.rs` / `app.rs` / `session.rs` / `frontend.rs`）**
  * 新增 48 kHz 纯 Rust 程序化合成的平台切换音效引擎，走 `Ring::mix` 混音叠加（不打断货架 BGM），配置持久化于 `linkSlot/Config/switch_sfx.json`，通过文件修改时间与大小自动检测热重载，关闭 Web 页后首次切平台即刻生效无需重启。
  * **掌机端快捷切换（设置 → 主界面 → 平台切换音效）**：位于「背景音乐」下方，按左右键或 A 键在「关闭」与所有内置/自定义音效方案间循环切换，切到开启项时即时试播一声并落盘生效。
  * **内置两套方案（默认启用方案 2）**：
    * **方案 1 · 实体卡槽双段咔哒**：约 68 ms 双段 1.8–6.5 kHz ABS 塑料/微动瞬态咔哒声（2 ms 咔 + 23 ms 哒），与原版插拔卡音效风格对齐。
    * **方案 2 · 机种特征复古音（默认）**：按各主机音源与听感特征独立重制——FC（12.5% 鼻音方波极速四连跳音）、GB（DMG 经典方波短音+长八度延音叮咚）、GBC（460→1580 Hz 气泡上扬滑音+高音闪点）、GBA（5 音失谐合唱晶莹竖琴流光）、SFC（SPC700 慢起音温暖弦乐柔铺和弦）、MD（YM2612 低中频金属 FM Slap 重音）、街机（微动开关+非谐波金属硬币落槽双撞声）、Neo Geo（ADPCM 鼓点下潜+铜管五度力量和弦）、最近游玩（轻质翻卡双点）、收藏（八音盒星铃）。
  * **Web 端管理（设置 → 通用 → 平台切换音效）**：支持总开关、独立音量（10%–100%）、一键切换方案、浏览器实时试听（`GET /api/sfx/preview` 返回 48 kHz WAV），以及新建/复制/改名/删除自定义方案——可为每个平台混搭内置音效、静音或上传自定义短音频（WAV / OGG / MP3，≤ 1 MB，自动裁剪至 2 秒内，保存于 `linkSlot/Config/switch_sfx/`）。
* **云存档同步卡按游戏独立持久化（`sync_mod.rs` / `slot_state.rs` / `app.rs`）**
  * 新增 `linkSlot/Config/sync_mod.txt`，以 `<平台>/<游戏名>` 为粒度独立记录每款游戏选中的同步卡（内置云存档或任意已安装同步 Mod），切卡即时显示对应同步卡且重启后自动保持；未单独设置过的游戏回退 `slot.state` 默认项。
* **分平台独立 BGM 文件夹支持（`audio/bgm.rs` / `audio/mod.rs` / `app.rs` / `session.rs` / `root.rs`）**
  * 开机自动在 `BGM/` 下创建 `GBA / GB / GBC / FC / SFC / MD` 子目录（同时支持手动新建 `ARCADE / NEOGEO`，不区分大小写）；切换平台时优先播放专属目录，目录为空自动平滑回退公共 `BGM/` 根目录（排除已知平台子目录，共用公共 BGM 的平台间切换不断歌），BGM 列表同步展示当前平台生效歌单。
* **界面与默认值细节调整（`slot_state.rs` / `quick_menu.rs`）**
  * 货架背景音乐（BGM）默认改为**关闭**（`bgm_enabled: false`），需要时在「设置 → 主界面 → 背景音乐」开启。
  * 移除桌面设置菜单右上角的 `xx / 20` 页码显示，顶栏更清爽。

---

## 2026-12-14（基于 v1.3.6：合并 test 上游更新 + 货架 BGM 播放器、实时律动呼吸灯与十字键软件防串键）

**同步自 `test`（v1.3.3–v1.3.6，`6decb754`）**：
* 整屏截图（`SELECT+X`）与 Web 截图管理页、内置模拟摇杆节点识别、P1–P4 独立手柄映射与真模拟摇杆输出、快捷键一览实时生成、内置展柜壁纸按画幅自适应重排、Fast-Resume 进游戏 HUD 恢复与蓝牙扫描稳定性修复（详见 `CHANGELOG.md`）。

**本轮新增功能（合并进 `test`）**：
* **货架背景音乐（BGM）播放器**
  * SD 卡根目录自动创建 **`BGM/`** 文件夹，纯 Rust `symphonia` 后台解码 **WAV / OGG (Vorbis) / MP3** 并线性重采样至 48 kHz 立体声输出（无 C 依赖、惰性线程、Fast-Resume 直进游戏不启动、空目录零耗电）。
  * **平滑音效衔接**：进游戏插卡时 **150 ms 快速淡出**且不干扰插卡音，核心出帧前硬停；退回货架等待**拔卡音播完后 500 ms 平滑淡入**。
  * **设置菜单（设置 → 货架 → 背景音乐）**：提供开关、播放模式（**文件夹循环 / 单曲循环 / 随机播放**）、背景音量（**跟随系统**或 **`1`–`10` 独立绝对音量**，`10` = 100%，移除 `0`），以及**切换曲目**（右侧实时显示曲目名、超长文件名平滑横向滚动、左右切歌、按 **A** 打开支持左右整屏翻页的完整 BGM 列表）。
* **BGM 律动呼吸灯（Web LED 设置 → 场景规则 → 高级）**
  * 新增 **关闭 / 绿灯呼吸 / 红灯呼吸 / 红绿交替呼吸** 四种模式（按 LED 方案独立保存）。
  * 在 BGM 解码流上通过 **180 Hz 一阶低通滤波 + 自适应 AGC + 音频缓冲延迟对齐**实时提取低频鼓点包络，并由 `slot-led-bgm` 线程直接通过 H700 `/dev/mem` GPIO 以 **100 Hz + 2.2 伽马曲线**平滑驱动占空比（彻底消除 `baseos-led` 重启断层；红绿交替按重拍 280 ms 平滑交叉淡入淡出）；低电量告警、进游戏、休眠与事件脉冲自动让位（充电橙灯不受影响）。
* **十字键软件防串键（RG34XX 等短支点十字键优化）**
  * 支持**全局默认**（**设置 → 按键与控制器 → 十字键防串键**，默认关闭）与**游戏内单游戏独立覆盖**（游戏内 M 菜单新增「十字键防串键」行，持久化至 `linkSlot/Config/dpad_guard.txt`，实时生效）。
  * 提供 5 档模式：**关闭**（0 延迟原生 8 向）/ **去抖·轻**（25 ms）/ **去抖·强**（45 ms，覆盖 0–40 ms 左右快切空档串键）/ **4向·先按** / **4向·后按**，已无缝适配 P1–P4 多手柄端口路由。

---

## 2026-12-13（基于 v1.3.2：BaseOS 三色指示灯控制、默认展柜壁纸与冷启动/Fast-Resume 无黑屏极速启动）

**相对当前 `origin/test`（`831843e`，v1.3.2）的新增改动汇总**（`831843e..3f24646`）：

> **⚠️ 依赖说明**：指示灯（LED）控制需配合 **`BaseOS-MultiFrontend v1.6.0.2+`**（提供 `/usr/sbin/baseos-led`）；GBA BIOS 开机动画需 **`BaseOS-MultiFrontend v1.6.0.1+`**（提供 `/usr/sbin/baseos-boot-anim`）。在原版或旧版 BaseOS 上，Web 设置页对应卡片会自动显示升级提示并灰置禁用交互控件，掌机端静默空转，无性能开销或报错。

* **BaseOS 三色指示灯（绿 / 红 / 橙）场景控制引擎与 Web 管理页（`led.rs` / `web/led.rs` / `web/api.rs` / `web/mod.rs` / `app.rs` / `web/static/`）**
  * **非阻塞后台驱动与零帧率影响**：新增 `crates/slot/src/led.rs` 独立控制模块，配置原子落盘于 `linkSlot/Config/led.json`；默认**关闭接管**（`enabled: false`），开启后以 1 秒节拍 + 状态切换即时触发纯整数仲裁，去重后由独立后台线程异步调用 `/usr/sbin/baseos-led`，关机/退出时同步恢复三灯 `auto`，不影响 60fps 渲染与冷启动速度。
  * **预设策略与可调频率**：内置「日常模式 / 夜间静音 / 系统原生」三套预设，支持复制、改名、删除与一键热切换；日常模式默认货架绿灯常亮、进入游戏灭绿灯、充电橙灯硬件呼吸、20%/10%/5% 低电量红灯慢呼吸/快呼吸/快闪，支持「充电时抑制低电量红灯」「游戏中熄灭橙灯」以及绿/红呼吸与闪烁周期自定义（`ms` 单位）。
  * **常规 / 高级双视图与自定义场景**：
    * **常规视图**：按绿灯（界面/游玩/事件）、红灯（低电量三档）、橙灯（充电/充满）分栏设置，互不冲突。
    * **高级视图**：按从上到下的真实优先级列出全部场景（`#1`–`#N`），支持 `↑` `↓` 手动调整优先级；支持点击「+ 自定义场景」自由组合**画面状态 + 电源状态 + 电量区间 + 跨午夜时段**条件并置顶参与仲裁。
  * **实时试灯预览、每日定时切换与功耗说明**：Web **设置 → 通用** 新增与「开机画面」等宽并排的「指示灯（LED）控制」卡片，分为「试灯与定时」（三灯分行 5 秒实时试灯 + 按本地时间自动切换模式）与「场景规则」两页；卡片顶部明确标注绿/红软件呼吸（约 0.2%–0.5% 单核 CPU）、闪烁（<0.05%）与常亮/熄灭/橙灯全模式（0%）的资源占用；新增 `GET/POST /api/led`、`POST /api/led/mode`、`POST /api/led/preview` 接口并统一使用 `X-Slot-Web: 1` 写保护。

* **开机画面底座兼容性检测与灰置提示（`boot_intro.rs` / `web/boot_intro.rs` / `web/static/`）**
  * `boot_intro::baseos_boot_anim_available()` 检测 `/usr/sbin/baseos-boot-anim` 可执行状态并通过 `/api/boot-intro` 返回 `available` 字段。
  * 未检测到受支持底座时，Web「开机画面」卡片顶部弹出升级至 `BaseOS-MultiFrontend v1.6.0.1+` 提示条，并灰置禁用 BIOS/遮罩上传、模式切换与保存按钮。

* **货架背景音乐（BGM）播放器（`audio/bgm.rs` / `slot_state.rs` / `session.rs` / `quick_menu.rs` / `app.rs` / `root.rs` / `layout.rs` / `build/skeleton.txt`）**
  * 新增 SD 卡根目录 **`BGM/`** 文件夹（开机及刷卡骨架自动创建），纯 Rust `symphonia` 后台解码 **WAV / OGG (Vorbis) / MP3** 并线性重采样至 48 kHz 立体声输出，无 C 依赖；采用惰性启动线程（Fast-Resume 直进游戏不启动、空目录零耗电），自动监听 `BGM/` 目录变更。
  * **平滑淡入淡出与音效衔接**：进游戏插卡时 **150 ms 快速淡出**且不干扰插卡音（`Sfx::Insert` 通过 `Ring::mix` 叠加播放），核心出帧前硬停；退回货架时等待**拔卡音（`Sfx::Eject`）播放完毕后 500 ms 平滑淡入**。
  * **设置菜单与持久化**：在 **设置 → 货架 → 背景音乐** 提供四项控制并持久化至 `slot.state`（`bgm_enabled` / `bgm_mode` / `bgm_volume`）：
    * **背景音乐开关**（默认开，空目录静默不耗电）。
    * **播放模式**：**文件夹循环** / **单曲循环** / **随机播放**（不重复洗牌）。
    * **背景音量**：支持 **跟随系统**（默认）与 **`1`–`10` 独立音量**（`1` = 10% … `10` = 100%，不随系统音量缩放；移除 `0`，静音/关闭 BGM 开关即静音）。
    * **BGM 律动呼吸灯（Web LED 设置 → 场景规则 → 高级）**：支持设为 **关闭 / 绿灯呼吸 / 红灯呼吸 / 红绿交替呼吸**；采用低频鼓点包络 + 自适应 AGC + 音频缓冲延迟对齐，通过 H700 `/dev/mem` GPIO 100 Hz 伽马平滑软件 PWM 实时驱动（无重启断层、红绿交替支持节拍平滑交叉淡入淡出），低电量告警/进游戏/休眠自动让位。
    * **切换曲目**：右侧实时显示当前曲目文件名（超长文件名自动横向滚动）；左右键直接切上下一首，按 **A** 打开完整 BGM 曲目列表（上下逐条选择、左右整屏翻页、按 A 即时播放）。

* **十字键软件防串键（`dpad_guard.rs` / `slot_state.rs` / `session.rs` / `quick_menu.rs` / `app.rs` / `translations/`）**
  * 针对 RG34XX 等短支点十字键掌机新增「**十字键防串键**」，支持**全局默认**（**设置 → 按键设置**，写入 `slot.state` 的 `dpad_guard`，默认关闭）与**游戏内单游戏独立覆盖**（游戏内 M 菜单新增「**十字键防串键**」行，左右切换并持久化至 `linkSlot/Config/dpad_guard.txt`，实时生效无需退出）：
    * **关闭（`off`）**：原生 8 向 0 延迟透传（默认，适合格斗游戏搓招）。
    * **去抖·轻（`debounce_light`，25 ms）**：约 1.5 帧确认窗，同时覆盖斜向蹭键与左右快切 0~40 ms 空档内的 1 周期（20 ms）纯正交毛刺；静止按键 0 延迟。
    * **去抖·强（`debounce_strong`，45 ms）**：约 2.7 帧确认窗，覆盖 1~2 周期（20~40 ms）快切空档与斜向毛刺（适合《魂斗罗》等怕误趴/误抬头的横版动作游戏）。
    * **4向·先按（`4way_first`）**：严格 4 向、先按主轴优先，0 额外延迟，按住主轴期间屏蔽正交串键直至松手（适合《俄罗斯方块》《宝可梦》）。
    * **4向·后按（`4way_last`）**：严格 4 向、后按方向优先，0 额外延迟，禁止斜向同时支持不松手顺滑拐弯。

* **内置默认展柜货架壁纸（`card/Wallpapers/default-cabinet.png` / `build/dist.sh`）**
  * 随卡内置 720×480 无缝拼接暖灰展柜货架默认壁纸 `Wallpapers/default-cabinet.png`（配合货架视差滚动与居中光晕效果），`build/dist.sh` 改为整目录打包 `card/Wallpapers/`；未启用带壁纸的主题包时开机自动作为默认壁纸生效，用户可随时在 `Wallpapers/` 增删替换。

* **冷启动与开机动画并行初始化及贴图 CPU 预烘焙（`device_app.rs` / `frontend.rs` / `fbdev.rs`）**
  * 将不依赖 `/dev/fb0` 与 OpenGL 的 `DevicePlatform::new`、`Frontend::boot_with`（Session/App 初始化与贴图工作线程）及 `DeviceInput::open` 提前至 `wait_video_done()` / `open_surface()` 之前，与 EGL `dlopen` 及 GBA BIOS 开机动画并发执行，缩短动画结束或静态开机后的进货架/Fast-Resume 等待。
  * 新增只读面板分辨率探测 `FbdevSurface::probe_panel_size()` 与纯 CPU 贴图预烘焙 `Frontend::prebake_boot_faces()`：在非 Fast-Resume 路径等待开机动画期间提前完成纸纹解码、HUD 图标与各平台卡带阴影光栅化、书架底纹/暗角生成以及壁纸选图与 PNG 解码，`open_surface()` 建好 GL 后 `upload_boot_faces()` 直接复用已烘焙 RGBA 缓冲区上传纹理（若实际画布尺寸不一致则自动回退现烤）。
  * 新增 Fast-Resume 动画期并发预热 `Frontend::prestart_fast_resume()` / `Session::prestart_fast_resume()`：在 `wait_video_done()` 前开启 `driven` 模式并提前拉起核心加载、ROM 解压与 `resume.state` 恢复（加载完成后停在 0 帧等待主循环步进，不抢声音不丢帧）；同时将 Fast-Resume 的延迟后台任务（字体/bootlogo/logsync）严格延后至 `first game frame` 真正出图后触发，避免与 ROM 解压争抢 I/O 与 CPU。
  * 消除 Fast-Resume 开机动画尾帧到游戏画面之间的黑屏闪烁：在 `prestart_fast_resume()` 前提前拉满 CPU（`Max`）加速 ROM 解压，并在 `fast_resume && boot_intro_active` 尚未吐出首帧游戏画面前暂缓 `surface.swap()`（带 3 秒兜底超时），让屏幕停留在白色 BIOS 尾帧直到游戏首帧直接上屏。
  * Fast-Resume 跳过全盘扫描（`scan_fast_resume` / `prefetch_scan_fast_resume_async`）：在未请求强制重扫时直接读取 `library.cache` 并校验目标恢复 ROM 为非空文件（< 30 ms，跳过全盘目录签名、400+ 游戏元数据刷新与库报告写入），让核心加载与 ROM 解压提前 ~1 秒启动并在 BIOS 动画结束前就绪；若目标 ROM 缺失/0 字节自动回退完整扫描，若 ROM 损坏导致核心加载失败则自动退出加载态、补齐书架贴图并安全退回货架。
  * **RG34XX 实测效果（401 个游戏，16.5 MB GBA 压缩包，开启 GBA BIOS 开机动画）**：普通冷启进书架动画结束到首帧从 **546 ms 降至 256 ms**（-53%）；Fast-Resume 动画结束到游戏首帧从 **2170 ms 降至 95 ms**，首帧上屏 **311 ms** 且彻底消除黑屏闪烁（白色 BIOS 尾帧直切游戏画面），整机冷启到进游戏从 **7.64 s 压至 5.80 s**（-1.84 s）。

---

## 2026-12-12（增量更新：66SLOT 卡带外壳、货架壁纸视差与光晕开关、Web 文件批量操作）

**相对当前 `origin/test`（`80b3b34`）的新增改动汇总**（`ecd2eba..832671c`，与下方历史记录一并构成本分支相对 `test` 的完整增量）：

* **66SLOT 卡带视觉升级、SFC/SNES 切换与自定义前盖修边（`slot-ui` / `cart.rs` / `shelf.rs` / `app.rs` / `frontend.rs`）**
  * 全平台 8 款卡带外壳升级为 66SLOT 新版精绘卡壳，加入贴纸槽内凹阴影与 720×480 适配遮罩，并新增 SFC / SNES 卡壳样式切换。
  * 修复新版卡带边缘暗色光晕与黑边：对 8 款卡壳纹理做边缘杂色清理与 8 px RGB alpha 溢色处理，`tint_reference_shell` 同步着色溢色区，并按平台生成内缩 1 px 的卡带背影轮廓（`cart_shadow_for`）。
  * 修复自定义整卡前盖叠加时露出底层彩色边框的问题：`overlay_front` 检测到自定义前盖覆盖底壳不透明区域 `>= 75%` 时按前盖轮廓裁剪底壳 alpha，彻底消除旧版较窄前盖两侧漏边（局部贴纸叠加仍保持原逻辑）。

* **货架壁纸视差滚动、固定居中光晕与 Web 端实时开关（`backdrop.rs` / `app.rs` / `frontend.rs` / `web/settings.rs` / `web/api.rs` / `web/mod.rs` / `web/static/`）**
  * 新增 `draw_backdrop_parallax`：左右翻卡带时货架壁纸按卡带位移的 **15%**（54 px/卡）跟随货架弹簧动画无缝循环平铺，进出游戏（插卡/退卡）时锁定当前偏移不跳帧。
  * 新增启动预生成的平滑二维椭圆柔暗角纹理 `wallpaper_vignette_face`（4×4 有序抖动、单次纹理贴图渲染，无竖纹或色阶断层，开机开销 < 10 ms），让横向无缝壁纸滑动时视觉重心始终稳在正中央当前卡带。
  * Web **设置 → 游戏平台设置 → 机种背景图** 新增「**壁纸视差滚动**」与「**壁纸居中光晕**」两个开关（默认均开启，保存至 `linkSlot/Config/web.toml`），通过 `WebServer` 共享原子状态每帧同步，保存后掌机端**实时生效，无需重启**。

* **Web 文件管理批量操作与 Mod 前盖删除桥接（`web/static/` / `translations/`）**
  * Web 端文件管理新增行多选框、Shift 区间连选、表头全选/半选状态与顶部批量操作栏（下载、复制路径、移动到…、删除、取消选择，补齐中/英文翻译）。
  * Web Mod SDK 桥接为 `gba-cover-fronts` 开放 `fronts.delete`（`POST /api/rom/fronts/delete`），支持前盖生成器 Mod 的导入自动替换与批量清理旧前盖。

---

## 2026-12-12（基于 v1.2.17：首次插卡深度提速、货架 ROM 防抖预热与 GBA BIOS 体验完善）

**相对当前 `test`（v1.2.17）分支完整增量说明**：本分支在 `test` 基线上汇总包含本次更新以及下方 `2026-12-11` 的「GBA BIOS 开机动画与 Web 设置管理」「街机界面 LRU 纹理缓存与 Balanced 调频」全部改动，已无冲突合并 `origin/test`（`2aff7ab`）并对齐文件换行符。

> **⚠️ 依赖说明（必读）**：**GBA BIOS 开机动画必须配合 `BaseOS-MultiFrontend` 底座才能使用。** 动画由底座侧的 `/usr/sbin/baseos-boot-anim` 播放器解码上屏，前端只负责烘焙资源、写配置，并通过 `/run/boot-anim.running` 与 `/run/boot-anim.video-done` 两个标记文件与底座交接。**只升级 `linkslot` 前端、没有升级 BaseOS 底座的设备，GBA BIOS 动画不会播放**，开机会照旧走原有静态 `bootlogo`——Web 设置页里相关开关可以保存，但不会生效。升级前端时请一并升级 BaseOS 底座。

**实测数据（RG34XX / 干净冷启动）**：
* 首次插卡主线程卡顿（`insert → load rom`）：由 **`1,456 ms` → `44–58 ms`**（插卡动画彻底流畅）。
* 开机首卡冷启动总耗时（`insert → first frame`）：由 **`2,436 ms` → `1,724 ms`**（提速 **`0.71 s`**）。
* 货架翻到未打开过的新游戏首次启动总耗时：**`922 ms`**（与热态二次启动的 `846 ms` 基本持平，无冷读等待感）。

* **消除首次插卡 SD 卡 I/O 竞争与主线程阻塞（`app.rs` / `session.rs` / `cheevos.rs` / `state_writer.rs` / `device_app.rs` / `frontend.rs`）**
  * 无成就定义文件时跳过主线程整盘 ROM SHA-256 哈希计算；仅对 `GB/GBC` 平台执行 `dmg_only(&rom)` 卡带头读取，避免 GBA/街机/家用机启动时额外打开 ROM。
  * 将 `remember_shelf()` 与 `remember_played()` 由同步 `persist()` 改为异步 `persist_soon()`，并在 `StateWriter` 中引入 **2.5 秒防抖合并**（`nice(10)` 后台写入，关机/退出经 `flush()`/`Drop` 仍立即落盘），消除插卡瞬间触发全卡 `syncfs(/mnt/sdcard)` 导致的 1.39 s 主线程冷读卡顿。
  * `slot-logsync` 同步周期由 `1 s` 调整为 `5 s`，并将全文件系统 `libc::syncfs(2)` 改为仅同步日志文件本身的 `libc::fsync(2)`。
  * `Phase::Inserting` 期间延后非必要 UI 贴图上传；7.4 MB 完整中文字体（`FullFace::spawn`）推迟至开机 3 秒满频保护结束且当前不在插卡时再加载（开机期间使用内置 2.1 MB 常用字子集，无闪烁且不抢占首卡启动带宽）。

* **货架停留防抖 ROM 页缓存预热 & 开机/插卡临时升频（`rom_warm.rs` / `core.rs` / `device_app.rs` / `app.rs`）**
  * 新增 `crates/slot/src/rom_warm.rs`：货架焦点在同一张卡带静止 **500 ms** 后，低优先级线程（`nice(10)`）按 **256 KB** 分块将 ROM 顺序预读入 Linux 页缓存；翻页或按 A 插卡立即在当前分块结束后中断让出 SD 带宽，超过 **32 MB** 的大镜像自动跳过，同一张卡本轮开机仅预热一次，保证快速翻货架期间 SD 卡零额外负载。
  * 开机后台预热默认核心 `.so` 进页缓存；开机首帧上屏后保持 CPU **满血（Max）** 最多 3 秒以加速后台收尾与首键响应；插卡期间（`Phase::Inserting`）自动临时拉满 CPU，进游戏首帧后恢复目标性能档位；Fast-Resume 直入游戏时延后 UI 贴图与字体重建至打开菜单或退回书架时执行。

* **GBA BIOS 开机动画与设备端设置完善（`boot_intro.rs` / `bootlogo.rs` / `slot_state.rs` / `quick_menu.rs` / `translations/`）**
  * **视音分离无缝交接**：烘焙时自动检测 BIOS 结尾淡出至纯白帧（替代固定 166 帧截断），视频结束即发出 `/run/boot-anim.video-done` 让 `linkslot` 立即上屏，后台同步播完完整 255 帧叮咚尾音。
  * 修复 `mgba_color_correction` 选项值未正确生效的问题，以及 `fast_resume_only=1` 模式下 Fast-Resume 关机时自动将 U-Boot `bootlogo.bmp` 切为纯黑过渡、正常开机仍保留静态 Logo。
  * 设备端 **设置 → 游戏** 新增 **`GBA BIOS 动画`** 开关（中/英文同步），支持在掌机内直接开关启动 GBA 卡带时的 BIOS 动画；新增 `gba_boot.mask.stamp` 快路径跳过无变化遮罩重编。

* **上游同步与提交整理**
  * 合并 `origin/test`（`2aff7ab`，版本号递增至 `v1.2.17`，同步前 Wi-Fi 预热回退已保存网络并输出日志），还原 `crates/slot/src/app.rs` CRLF 换行符以保持上游合入 diff 整洁。

---

## 2026-12-11（基于 v1.2.15：GBA BIOS 开机动画、Web 设置页管理与街机界面流畅度优化）

* **优化街机货架与 X 筛选弹窗流畅度（`frontend.rs` / `device_app.rs` / `app.rs`）**
  * 为街机封面网格（最多 48 张）、CRT 预览大图（最多 24 张）、街机页文字贴图（最多 96 张）和筛选弹窗底图加入 LRU 纹理缓存，并保留投币特效纹理不随按键反复销毁重建；离开街机相位或切换字体时自动释放。
  * 街机界面及筛选弹窗打开期间 CPU 调频上限由 `Eco`（`480~792 MHz`）切换为 `Balanced`（`600~1008 MHz`），其余主界面仍维持 `Eco` 省电。

* **新增 GBA BIOS 开机动画 + 音效（与静态开机 Logo 共存，零版权资源入库）**
  * **⚠️ 前提：需要配合 `BaseOS-MultiFrontend` 底座使用。** 前端只负责烘焙动画/音频、写配置与交接标记；真正的解码上屏由底座侧的 `/usr/sbin/baseos-boot-anim` 完成，两侧通过 `/run/boot-anim.running`、`/run/boot-anim.video-done` 握手。**底座未升级（还是旧 BaseOS）时动画不会播放**，设置照旧保存但不生效，开机仍走静态 `bootlogo`。
  * 新增 `crates/slot/src/boot_intro.rs` 与 Web API（`GET/POST /api/boot-intro`、`PUT /api/boot-intro/bios`、`PUT /api/boot-intro/mask`），在 Web 设置页「通用」中新增 **开机画面** 卡片：
    * **GBA BIOS 状态与上传**：自动检测 `BIOS/gba_bios.bin`（16 KB），未放置时明确提示并支持直接在页面内上传。
    * **开机画面模式**：支持在「静态 Logo（默认）」与「GBA BIOS 开机动画」间自由切换；启用 GBA BIOS 模式时自动调用本机 `mGBA` 核心离线烘焙 255 帧（~4.25 s，完整保留叮咚音效自然渐弱至静音的尾音与 ALSA 排空缓冲）RLE RGB565 动画（`linkSlot/Metadata/gba_boot.anim`）与 48 kHz 16-bit 立体声 PCM 音频（`linkSlot/Metadata/gba_boot.wav`）。
    * **仅在 Fast-Resume 续玩时启用开关**：开启后仅在休眠/关机续玩游戏时播放 GBA BIOS 开机动画，正常开机仍保留原有静态 `bootlogo`。
    * **Nintendo 字样开关**：支持「带 Nintendo 字样（插卡效果，默认）」与「不带 Nintendo 字样（空槽效果）」。
    * **开机音效音量**：支持「跟随上次关机前系统音量（默认，读取 `slot.state` 中的 `volume`/`muted`）」或「手动固定音量（0–100% 滑块，默认 50%）」。
    * **内置液晶滤镜与 GBA 色彩校正**：支持在 Web 设置页选择 `LCD3x 经典液晶网格`、`像素网格（Grid）`、`横向扫描线` 或无滤镜（由 BaseOS 播放器通过预计算 LUT 实时零开销渲染，可与遮罩叠加共存），并支持开关 mGBA `color_correction` 还原真机偏暖 LCD 色彩。
    * **实时屏幕原生遮罩**：支持「无遮罩（默认）」、「跟随当前 GBA 遮罩」、直接复用 `Overlay/GBA/*.png` 现有遮罩，或单独上传自定义 PNG 遮罩（`linkSlot/Config/boot_intro_mask.png`）；保存或上传时按设备屏幕原生分辨率预编译为 `linkSlot/Metadata/gba_boot.mask`（`SBMK` v1），由 BaseOS 播放器逐像素实时合成，像素网格与边框保持锐利。
  * **纯黑 U-Boot 过渡与无缝交接（`bootlogo.rs` / `device_app.rs` / `audio/alsa.rs`）**
    * 开启 GBA BIOS 模式时自动将 `boot-resource` 分区 `bootlogo.bmp` 切为纯黑画面（贴近 GBA 真机上电黑屏后亮起白底动画的表现），切回静态 Logo 时自动恢复原有开机图。
    * 配合 BaseOS `/usr/sbin/baseos-boot-anim` 与 `/run/boot-anim.running` 锁文件，动画播放期间 `linkslot` 后台并行初始化并在等待前记录动画状态，彻底跳过旧静态 `bootlogo` Splash 避免结尾闪屏，待动画与音效完整结束后直接上屏主界面或 Fast-Resume 游戏；同时修复开启网络服务器弹出 IP 窗口后长按电源键时电源菜单被遮挡的问题（电源菜单与关机界面始终置于最顶层）。

---

## 2026-12-11（基于 v1.2.15：H700 冷启动深度优化）

**实测数据（RG34XX / 642 款游戏 / 干净冷启动）**：开机到主界面首帧（`first ui frame`）由 **`5.93 s` → `4.28 s`**（`-1.65 s`），Splash 首帧由 **`4.81 s` → `3.80 s`**（`-1.01 s`），应用内 `first ui frame` 由 **`2,214 ms` → `1,138 ms`**（提速约 2×）。

* **修复 GL 着色器二进制缓存枚举错误（`crates/slot-gfx/src/program_cache.rs`）**
  * 修正 `GL_PROGRAM_BINARY_LENGTH_OES` 常量由错误的 `0x87E1`（`GL_FULL_RANGE_EXT`）改为标准值 **`0x8741`**，解决 Mali 驱动持续报 `no binary`、缓存从未生效的问题。
  * 二次开机起着色器二进制缓存 3/3 命中，`surface → compositor` 耗时由 `146.7 ms` 降至 **`13.9 ms`**（节省约 `133 ms`）。
* **调整游戏库扫描线程启动顺序，避开 glibc `_dl_load_lock` 阻塞（`device_app.rs` / `app.rs`）**
  * 将 `App::prefetch_scan_async` 提前至 `slot-egl-libs`（`dlopen` 加载 Mali 用户态库）之前启动，并取消扫描线程的 `nice 10` 降权；通过短超时确认扫描线程跨过 TLS 初始化后再开始 `dlopen`。
  * 扫描线程启动时间由 `411.0 ms` 提前至 **`3.7 ms`**，`App::boot` 等待扫描时间由 `398.6 ms` 降至 **`113–130 ms`**（节省约 `268 ms`）。
* **消除首帧前 SD 卡 `syncfs` 阻塞与后台 I/O 抢占（`wallpaper.rs` / `achievements.rs` / `app.rs` / `device_app.rs`）**
  * 壁纸选图落盘改用无 `syncfs` 的原子写（`write_deck_nosync`），`wallpaper start → picked` 由 `1,451–2,144 ms` 降至 **`2.0–3.1 ms`**。
  * 成就统计 `refresh_totals()` 改为仅当统计结果相对磁盘缓存有变化时才写盘；`App::update()` 首帧跳过 `achievement_tick()`（延后 1 帧初始化），消除首帧 `1,716 ms` 同步阻塞。
  * 将 `slot-bootlogo` 与 `slot-logsync` 线程推迟至 `first ui frame` 上屏后再启动。
* **消除 `platform` 阶段偶发 491 ms 卡顿与 `scan` 缓存逐文件 `stat` 开销（`slot-power/device.rs` / `slot-store/scan.rs`）**
  * `DevicePlatform::trace_boot()` 写入启动诊断日志时不再同步调用 `f.sync_all()`（关机/重启路径仍保留 `sync_all()`），避免并发扫卡时 `fsync` 偶发阻塞 `compositor → platform` 长达 491 ms。
  * `library_signature()` 遍历 `Games/` 时改为仅校验目录项名称与类型（`with_stats = false`，同步升级 `CACHE_VERSION = 2`），去掉对数百个 ROM 的逐文件冷 `lstat()`，让缓存校验在后台彻底隐藏在 `EGL + Splash` 耗时之内。
* **保持开机全速至首帧上屏 & 启动器顺序预读二进制（`device_app.rs` / `launch.sh`）**
  * 移除主循环前的 `set_cpu_performance(Eco)`，改为 `first ui frame` 上屏后再切入省电档，避免主界面构建阶段提前降频。
  * `card/System/linkSlot/shell/launch.sh` 去掉开机前的异步 `sync &`，改为顺序 `dd` 预读 `linkslot` 二进制进页缓存，缩短冷启 ELF 装载耗时。

---

## v1.2.14-water-0.0.3-h700（相对 v1.2.14 dev 基线）

**分支 / 版本**：`dev-1.2.14-water-0.0.3-h700`（基于上游 `v1.2.14`）

### 一、CPU 性能模式与调频管理

* **四档性能模式与动态调频（`slot-power` / `cpufreq`）**
  * 新增 4 个 CPU 性能档位，自动对齐设备可用频点并按升降频安全顺序写入 sysfs（先读取当前 `scaling_max_freq` 决定写入顺序，避免首次降频触发 `EINVAL`）：
    * **省电（Eco）**：`480 ~ 792 MHz`（`ondemand` / `schedutil`），主界面待机与轻量平台使用
    * **均衡（Balanced）**：`600 ~ 1008 MHz`（`ondemand` / `schedutil`）
    * **性能（Performance）**：`1008 ~ 1200 MHz`（`ondemand` / `schedutil`）
    * **满血（Max）**：`1512 MHz` 定频（`performance`），快进（Fast-Forward）期间自动拉满，结束快进后恢复原档位
* **核心绑定默认档位**
  * 各平台未手动指定档位时，自动跟随当前默认核心对应的内置性能档位（如 `GB / GBC / FC` 默认省电；`GBA` 下 `mGBA` 默认性能、`gpSP / armGBA` 默认均衡；`MD / SFC / NeoGeo` 默认均衡；`街机` 默认性能）。
* **三级优先级生效规则**
  * **单游戏覆盖 > 平台默认 > 核心内置默认**；单游戏覆盖保存在 `linkSlot/Config/performance.txt`，平台覆盖保存在 `slot.state` 的 `perf_platform` 字段。
  * 单游戏覆盖采用内存缓存，彻底避免游戏运行中每帧读卡；游戏内打开菜单时保持当前游戏性能档位，不再误降频至省电。
* **平台性能模式子页（系统 → 性能模式）**
  * 入口位于「系统设置」中「休眠后关机时间」下方，按 `A` 进入平台列表。
  * 直接以平台名展示（`GBA / GB / GBC / FC / SFC / MD / 街机 / NeoGeo`），右侧直接显示当前生效档位名（`省电 / 均衡 / 性能 / 满血`）。
  * 支持左右方向键首尾循环切换（`满血` → `省电`，`省电` → `满血`），无需按 `A` 进入。
  * 新增快捷恢复默认：按 **`X`** 恢复当前平台为默认档位，按 **`Y`** 全部平台恢复默认，底部同步显示对应操作提示。
* **游戏内 M 菜单性能调节**
  * 在游戏内 `M` 菜单的「快捷键一览」与「重新开始游戏」之间新增 **`性能模式`**（左右两端对齐显示）。
  * 支持 **`默认 / 省电 / 均衡 / 性能 / 满血`** 5 档左右键首尾循环切换并即时热生效；切回 `默认` 自动删除该游戏的单游戏覆盖记录。

---

### 二、快速恢复（Fast-Resume）与游戏内长按电源关机

* **游戏内长按电源关机**
  * 在「系统设置」中新增 **`游戏内长按电源关机`**（默认关闭，位于「性能模式」与「导入整合包」之间）。
  * 开启后，在游戏内长按电源键不再弹出电源菜单，直接于帧边界保存即时存档（`resume.state`）与电池存档并关机，配合开机自动加载可实现一键即存即关、开机直入游戏。
* **开机 Fast-Resume 启动优化与动画跳过**
  * 当检测到已插卡且对应平台启用「插入时加载」时，开机跳过插卡动画与屏幕展开动画，直接显示游戏画面。
  * 延后非关键后台任务（字体预热、开机 Logo 刷新、日志同步、菜单纹理上传）至游戏首几帧渲染完成后执行；同时保留启动异步库预扫描与边框预上传，避免主线程同步阻塞与前几帧缺边框问题。
  * 完善 `slot: boot:` 启动阶段耗时打点（`load resume.state` → `load core` → `load rom` → `first game frame`），便于开机性能剖析。

---

### 三、亮度调节与快捷键增强

* **最低亮度下限保护**
  * 亮度调节下限限制为 **`1`**，防止误操作调至 `0` 导致黑屏；读取旧版配置文件中的 `brightness=0` 时自动钳位至 `1`。
* **新增亮度快捷键与长按连续调节**
  * 在保留 `SELECT + 上/下` 调节亮度的基础上，新增 **`SELECT + 音量+ / 音量-`** 调节亮度（按住 `SELECT` 期间屏蔽音量变化与音量连发）。
  * 支持按住 `SELECT` 同时长按方向键（上/下）或音量键（+/-）进行连续平滑调节亮度。

---

### 四、ROM 格式支持扩展

* **启用主机平台 `.zip` ROM 读取**
  * 为 `GBA / GB / GBC / FC / SFC / MD` 启用 `.zip` 压缩包扫描与自动内存解压加载（街机与 NeoGeo 保持原生 `.zip` 路径交由 FBNeo 加载）。
  * 同步适配 DMG/GBC 卡带头检测，压缩包内的纯 GB 游戏仍可正确识别并启用 DMG 调色板。

---

### 五、界面与交互细节优化

* **系统设置菜单重排与命名优化**
  * 将「合盖自动关机」更名为 **`休眠后关机时间`**（英文 `Sleep Auto-Off`），适配无翻盖结构的 H700 机型。
  * 系统设置按使用频率调整为：`日期与时间` → `语言` → `休眠后关机时间` → `性能模式` → `游戏内长按电源关机` → `导入整合包` → `重新扫描游戏库` → `mod 管理` → `安装更新` → `关于`。
* **底部操作提示栏动态联动**
  * 快捷菜单与游戏内 `M` 菜单均根据当前高亮行自动切换底部按键提示：
    * 可按 `A` 打开/确认的行显示 `[A] 打开 / 确认`
    * 仅支持左右调节的行显示 `[◀▶] 调整`
    * 平台性能模式子页额外显示 `[X] 恢复默认` 与 `[Y] 全部默认`
* **游戏内菜单视觉对齐**
  * 游戏内 `M` 菜单支持左标签 + 右数值两端对齐排版，提升信息可读性。

---

### 六、CI 与发布构建适配

* 适配 Debian Bullseye 归档源与构建依赖（`pkg-config`、`libasound2-dev`、`libudev-dev`、`zlib1g-dev`）。
* CI 增加设备端特性硬检查门禁（`cargo check -p slot --no-default-features --features device`）。
* Release 流程集成 `LinkSave v0.0.6` 检出与 `genesis_plus_gx` 核心容器内源码编译及校验清单自更新，兼容 H700 设备端 GLIBC 2.31 环境。