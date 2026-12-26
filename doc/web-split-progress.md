# linkSlot Web 端按需进程拆分实施记录

> 基线：DEV `d5d1421`（W1/W3 已落盘；主 ELF stripped **17,377,080 B**，版本 1.4.7）。
> 本文记录 S0～S4 的实现、静态测量、测试、未验证项与回退；未升版本、未构建整包、未推送。

## 结论

- 设备手持主程序已不再链接旧 HTTP server/路由；Web 改由按需启动的独立 `linkslot-web` 进程提供，主程序保留轻量 `WebSupervisor + IPC client`。
- 主 ELF stripped：**17,377,080 → 15,869,576 B（-1,507,504 B ≈ -1.438 MiB）**，超过 0.3～0.4 MB 门禁；预读理论省 **约 63 ms（23.8 MB/s）** / **约 116 ms（13 MB/s）**，未真机实测。
- `linkslot-web` stripped **8,532,880 B**（GLIBC ≤ 2.30，卡上按需启动，不进入 `launch.sh` 预读；整包磁盘约 +7.02 MB）。
- 新 daemon 不依赖 `slot` rlib / `slot-ui` / `slot-host` / resvg/usvg/tiny-skia/fontdue / openh264 / symphonia；只依赖无头 `slot-card-ops`、`slot-web-proto` 及 headless 库（含 `slot-store`/SQLite、`ureq`、`zip`、`slot-retro`（仅 boot-intro BIOS bake）、`linkplay`）。
- 回退：设备构建加 `web-inprocess`（`cargo build -p slot --no-default-features --features device,web-inprocess` 或恢复到 W3b）即回到旧同进程 WebServer；桌面默认仍保留 `web-inprocess` 对照。

## 架构与改动

| crate | 职责 |
|---|---|
| `slot-web-proto`（新） | 版本化 IPC 帧（4B LE 长度 + UTF-8 JSON：`v/id/reply_to/kind/payload`，上限 256 KiB）、未知版本/kind 拒绝；`Init/Policy/Ready/Reply/StateRequest/LibraryChanged/JobAcquire/JobRelease/JobProgress/JobGrant/Fatal` 等消息与 `BgmRequest/WallpaperEffects` DTO |
| `slot-card-ops`（新） | 从 `slot` 抽出的无头业务：`linkcfg/root/rom_id/collection/sync_job/sync_engine/upgrade/packs/led/tianma/gbastation/boot_intro/media_probe/switch_sfx/...`、`paths::checked_target`、超时 `util`、`settings`、`image`/`geometry` 无 UI 副本；主程序与 daemon 共用 |
| `linkslot-web`（新 lib+bin） | 原 `crates/slot/src/web/**`（HTTP server/全部路由/静态资源/缓存/任务线程）+ `main.rs` 独立 daemon；feature `cart-render`（desktop 默认，用 `slot-ui` 渲染前盖）/`external-assets`/`device`/`media-inprocess`/`media-helper`；设备构建关闭 `cart-render`/`media-inprocess`，前盖渲染经 IPC 由主程序完成，媒体 probe 走 `linkslot-media` |
| `slot-web-client`（新） | 轻量 `Supervisor`：spawn helper、stdio 管道 IPC、握手/版本校验、reader/logger 线程、非阻塞 `drain_host_events`、policy 推送、graceful shutdown（policy writable=false → shutdown → 3 s 后 kill/wait）与异常 EOF 通知 |
| `slot`（主） | 删除 `pub mod web` 实体，设备/helper 后端用 `web_supervisor.rs` facade（同名 `WebServer` API）；`web-inprocess` feature 时重导出 `linkslot_web::web`；`App` 新增 `poll_web_ipc` 处理实时请求/任务租约/前盖渲染/崩溃恢复；其余无法迁移的共享模块全部改依赖 `slot-card-ops` |

### IPC 生命周期（§4/§5）

- 主程序 `open_web` 仍后台线程启动（原 `WebPopup::Starting`/取消语义）；`WebServer::start_with` 定位同目录 `linkslot-web`（debug 允许 `SLOT_WEB_HELPER`），spawn `--ipc-stdio --root --canvas WxH --port-start 8080 --port-end 8089`，stdio 走 IPC（stdout 只走帧、stderr 前缀日志 `slot: web:`），8 s 握手超时；daemon 绑定 8080～8089 首可用端口、发送 `ready{proto,build_id,pid,port,url}`，父校验 proto/build_id 后显示 URL；失败/超时/缺件/崩溃/端口耗尽均返回中文错误并回收子进程，不显示假 URL。
- 双向帧 `v=1`；读端校验长度、UTF-8、JSON、未知 version/kind、截断/半包/EOF，均不 panic；`Remote` 请求有 id + 5 s 超时，重复 id 在 pending 表拒绝。
- daemon 在 `--ipc-stdio` 外拒绝启动；启动后先读 `init`，校验协议/版本/root/画布；默认 `writable=false`，仅接受主程序 `policy`。
- 停止：`WebServer::stop` 发 `policy writable=false` → `shutdown` → 3 s 内 `try_wait` 回收，超时 kill+wait；daemon stdin EOF 或收到 shutdown 设 stop、取消任务标志、loopback 唤醒 accept 后退出并释放端口；`App::stop_web` 先 `poll_web_ipc` 处理完最后收到的 clock/BGM/effects 请求。反复 stop 幂等，无僵尸/端口残留（集成测试覆盖）。

### 实时状态（B 类，主进程唯一权威）

| 能力 | daemon → main | main 动作 | 一致性测试 |
|---|---|---|---|
| clock | `state_request:clock_set{utc,offset_min}` | 原 `apply_web_clock`（Power.set_clock/时区/persist）后 `reply` | `realtime_state_*` 测试 |
| BGM 设置 | `state_request:bgm_settings{BgmRequest}` | `apply_web_bgm_request`（`SlotState`+persist）后 `reply` | 同上，断言 `slot.state` 落盘 |
| LED 保存/模式/预览 | `led_changed` / `led_preview{request}` | 主程序 bump generation 触发 `poll_led_controller` 重载；预览入队由既有帧循环应用 | 设备路径编译；daemon 403/409 inprocess 测试（测试机无 baseos-led） |
| SFX 保存/上传 | `sfx_changed{generation}` 通知 | supervisor 更新 generation，`Session` 下一帧重载 | `realtime_state_*` 测试 |
| wallpaper effects | `state_request:wallpaper_effects{parallax,vignette}` | 主程序更新实时字段并回写 supervisor cache → policy | 同上 |
| developer_mode/writable | main `policy{seq单调,...}` | 初值/切换/每帧 `web_writable()` 变化时才发送；daemon 丢弃旧 seq | 拒绝写/文件未变测试 + `/api/status` 测试 |
| library_changed | `library_changed{generation}` | supervisor 置位，`take_library_changed` 触发书架刷新 | 上传/视频后断言收到 |
| 前盖模板/默认图 | `state_request:render_cart{cart,template}` | 主程序用 `slot_ui::cart_face*` 渲染 PNG+base64 回 `reply`（仅无 `cart-render` 的 daemon 使用） | 设备构建无 `slot-ui`；desktop/inprocess 仍本地渲染 |
| writable 提交复查 | — | `guard_write` 在入口与上传最终写入前再次检查；短写路由在 daemon 内串行化（长任务/取消路径除外）；上传先写临时文件再原子 rename | `helper_backend_enforces_*` 测试 |

### 长任务（C 类）

- `Shared::try_begin_busy()` 改为返回 `BusyLease`：本地后端 CAS `busy`，daemon 后端向 main 发 `job_acquire{job_id,kind}` 等 `job_grant`；授权后 `busy=true`（App 拒绝开游戏/同步），Drop 时本地清 busy 并 `job_release`；父/daemon 崩溃时 supervisor 清 busy 且子进程退出。
- 使用租约的入口：`sync_test`、`sync_run`、`sync_migrate`、合集 export/import、`tianma/start`、`gbastation/start`；一次仅一个全局任务。内部状态/进度/取消仍由 daemon 内存维护（Web 页面轮询原接口语义不变），主 UI 通过 `web.busy()` 感知。
- daemon 写路由中短写操作在 `api::route` 加串行锁；同步/合集/tianma/gbastation/升级/扩展包等长任务路径不入锁，保证 cancel 可达。

### 媒体 probe 与静态资源

- `media_probe::probe_bgm_file` / `validate_video_bytes` 双后端：desktop `media-inprocess` 进程内 symphonia/mp4；设备 `media-helper` 通过 `linkslot-media` probe；helper 缺失分别返回“BGM 解码组件缺失（linkslot-media）”/“媒体解码组件缺失（linkslot-media）”，单测覆盖错误契约。
- Web 静态页/Play/WASM 仍走卡上 `System/linkSlot/assets/web/`；`build/assets.py` 源路径更新到 `crates/linkslot-web/src/web/`；设备 daemon `external-assets` 不内嵌 78 项外置资源（反内嵌扫描通过）。

## 静态测量（arm64 device release，未出包）

命令（容器 `rust:1.96-bullseye`，`CARGO_TARGET_DIR=/src/target/dist-build`）：
`cargo build --release -p linkslot-web --no-default-features --features device,external-assets,media-helper && cargo build --release -p slot --no-default-features --features device`

| 指标 | 基线 W3b `ba96db0` | 本次 | 变化 |
|---|---:|---:|---:|
| 主 slot 未剥离 | 21,409,024 B | 19,703,160 B | -1,705,864 B |
| 主 slot `strip --strip-unneeded` | 17,377,080 B | **15,869,576 B** | **-1,507,504 B（-1.438 MiB）** |
| 主 stripped SHA-256 | `a2167424…231537` | `6956801b454dfa8ca7310e1bb3f1327ce4307ab5118cf42ab23afb4ab56761c0` | — |
| `linkslot-web` 未剥离 / stripped | — | 10,769,936 / **8,532,880 B** | 新增（按需，不进预读） |
| `linkslot-web` stripped SHA-256 | — | `2640147b9e29f68cd4b13cfc3af7f8260f42a03bdea06556cc84e27193b6092f` | — |
| `linkslot-web` 最高 GLIBC | — | **2.30**（≤2.31） | 通过 |

主 slot 段变化：`.text` 11,058,416 → 9,919,104 B（-1,139,312）；`.rodata` 3,682,944 → 3,499,232 B（-183,712）；`.eh_frame` 1,219,496 → 1,161,624 B（-57,872）；`.gcc_except_table` 451,740 → 391,956 B（-59,784）；`.data.rel.ro` 297,392 → 273,848 B（-23,544）。

- 主 ELF 符号：`slot::web::api/http/roms/assets` **0**；`linkslot_web::` **0**；旧路由实现全部消失。仅保留 `slot::web::WebServer` supervisor facade 12 个符号 5,228 B，加 `slot_web_client::` 18,020 B、`slot_web_proto::` 25,912 B；`slot::app`（675,164 B）与 `slot_ui`（542,540 B）等原功能仍在。
- 主 ELF `NEEDED` 仍为 libdl/libgcc_s/libpthread/libm/libc，无 `libstdc++.so.6`。
- `cargo tree -e features -p slot --no-default-features --features device` 无 `linkslot-web`/`openh264`/`symphonia`/`mp4`；`linkslot-web` device 树无 `slot-ui`/`slot_host`/resvg/usvg/tiny-skia/fontdue/openh264/symphonia/winit/glutin；daemon 符号中这些均为 0（`slot_retro` 40 个符号仅来自 boot-intro BIOS bake）。
- `linkslot-web` 段：`.text` 5,985,360 B、`.rodata` 1,014,960 B、`.eh_frame` 710,240 B、`.gcc_except_table` 223,472 B、`.data.rel.ro` 195,896 B、`.data` 19,080 B。
- 反内嵌：`build/assets.py verify --binary` 对主 slot 和 `linkslot-web` stripped 均通过（78 项外置资源未残留；host 字体哈希通过）。
- 预读理论节省：主 ELF -1,507,504 B ≈ **63 ms**（23.8 MB/s）/ **116 ms**（13 MB/s）；未真机实测。整包磁盘约 +7.02 MB（main -1.44 MiB，web helper +8.14 MiB）。

## 测试结果

- `cargo check --workspace --all-targets`：通过（含 `slot --all-targets --no-default-features --features host,media-helper`）。
- `cargo test -p slot-web-proto`：5 passed（帧 round-trip、截断/半包/超大/非法 UTF-8、未知版本/kind、全部消息 round-trip）。
- `cargo test -p linkslot-web --lib`：**258 passed**（原 `slot::web` 完整 HTTP/路由/上传/合集/mods/日志/开发者模式测试迁移后全通过，inprocess 后端）。
- `cargo test -p linkslot-web --test daemon_ipc`：**9 passed**（真实 daemon 二进制 + Supervisor）：
  - 启动/静态/app.js/i18n、优雅停止与端口释放；
  - helper 缺失、端口耗尽、handshake 超时 kill、stdin EOF 子进程自退并释放端口；
  - 运行中 kill → `Disconnected` + 端口释放；
  - clock/BGM/wallpaper/SFX/developer_mode/writable policy 拒绝写且文件未变；
  - job_acquire 拒绝(409)/授权→释放 busy；
  - `/api/file` 存档上传读取与路径越界拒绝、ROM 视频/坏视频 probe、BGM 上传/坏音频 probe、library_changed 通知；
  - 上传上限、developer_mode 保护路径（`Config/` 默认 403、开启后 200）、mods/collection 只读接口。
- `cargo test -p slot-card-ops`：282 passed / 2 ignored（原业务模块测试，默认 media-inprocess）；`--no-default-features --features media-helper`：283 passed（含新增媒体缺失错误契约）。
- `cargo test -p slot --lib`：594 passed；`cargo test -p slot --test web_endpoints`：8 passed。
- `sh -n build/dist.sh`、`sh -n build/verify.sh`、`python3 -m py_compile build/assets.py`、`python3 build/assets.py install/verify`（临时目录）通过。
- `python3 tools/web_route_inventory.py` 可重新列出 155 条 `/api/**` 路由；分类见 `doc/web-route-inventory.md`。

## 未验证 / 风险

- 本环境无 ADB/真机/完整卡镜像：未实测 `linkslot-web` 首次打开延迟（目标 p95≤500 ms）、helper 冷启动、正常开机/Fast-Resume 无 daemon 进程、launcher 预读改善、TV host 模式回归、Web 全流程浏览器回归与取消/崩溃 UI。
- 设备 `linkslot-web` 设备构建的 no-cart front render 路径（`StateRequest::RenderCart`）只做了 arm64 编译与主程序编码路径检查，未在真机或完整的 helper daemon+Rust App 交互测试中端到端验证（daemon desktop 测试使用 `cart-render` 默认直接渲染）。
- LED 成功保存/模式/预览的 IPC 成功路径在测试机因 `baseos-led` 不存在走 403/409 分支，未在真机验证；`led_changed`/`led_preview` 主循环应用逻辑仅编译与代码审查。
- daemon 运行中的外部子进程（linksave/sync 等）在父进程被 kill -9 时的孤儿进程回收未做压力测试；单实例/端口回收、EOF 已测。
- 首次真实卡片文件系统（exFAT/FAT）上 helper 路径与 `external-assets` 静态文件读取未实测；`SLOT_WEB_HELPER` 仅在 debug 构建生效，release 只接受同目录 `linkslot-web`。
- `linkslot-web` 8.53 MB 偏大（含共享无头业务/SQLite/网络栈及 `slot-retro` 仅 boot-intro bake）；若后续要缩小可把 boot-intro/升级等拆成 feature 或懒加载，当前满足“不得链入 UI/模拟器/数十 MB”的约束但列为后续优化项。

## 回退

- 设备一键回退：`--features device,web-inprocess`（或临时改 `device` feature 加入 `web-inprocess`、重新构建）即使用原进程内 WebServer，不改业务代码；桌面默认 `web-inprocess` 始终保留。
- 单阶段回滚：S0（文档/工具）独立提交；S1–S3 共享库/daemon/supervisor 为一个代码提交；S4 打包/文档单独提交；`git revert` 对应提交即可，数据格式/版本号未改。
- 未执行整包 `build/dist.sh`；未改版本号（仍 1.4.7）；未打标签、未 push。
