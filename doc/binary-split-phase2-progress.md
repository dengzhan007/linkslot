# linkSlot 主二进制第二阶段拆分实施记录

> 基线：DEV `cd4425a`（设计交接提交，基于 `40f5460` / 1.4.7）。
> 本文件记录各工作包的实际改动、测量证据、测试结果、未验证项与回滚方式；不改变设计文档本身。

## W1：外置 host 专属宽字体（已完成）

**目标**：设备手持主 ELF 不再内嵌 `slot-host` 的 2,126,260 B 宽字体；host 模式仍使用同一份宽字体的字节、FontSettings、字号度量与抗锯齿。

### 实现

- `crates/slot-host/Cargo.toml`：新增 `default = ["embedded-font"]`、`embedded-font = []`。
- `crates/slot/Cargo.toml`：`slot-host` 改为 `default-features = false`；仅桌面 `host` feature 启用 `slot-host/embedded-font`，`device` 不启用。
  - 应急回退：设备依赖临时加 `features = ["embedded-font"]` 即回到内嵌形态，不改业务代码。
- `crates/slot-host/src/ui/text.rs`：
  - `HOST_UI_FONT_REL = "System/linkSlot/assets/fonts/SlotHost-UI.ttf"`；
  - `TextRenderer::new()` 仅在 `embedded-font` 下编译（保持原 `FontSettings { load_substitutions: false, .. }`）；
  - 新增 `from_bytes(&[u8])`、`from_file(&Path)`（错误包含路径，解析失败也保留路径）；
  - `EMBEDDED_FONT` 仅在 `embedded-font` 下 `include_bytes!`。
- `crates/slot-host/src/ui/mod.rs`：
  - 新增核心 `HostSession::load_with_resolution_and_text(root, resolution, text)`；
  - 新增设备入口 `HostSession::load_with_card_font(root, resolution)`（从卡上固定路径读取，绝不回退窄字体）；
  - `load/load_with_resolution` 保留：默认 feature 用内嵌字体；`--no-default-features` 走卡上字体；
  - 测试为 no-default 根目录注入宽字体副本，现有会话测试同时覆盖外部字体加载路径；新增缺失字体带路径报错测试。
- `crates/slot/src/host_dock.rs`：
  - `run_host` 在 `begin_host_app` 触碰显示/音频/背光**之前**预检并解析 `SlotHost-UI.ttf`，缺失/损坏打印期望路径与原因并返回 `EXIT_PRECONDITION`（2），不切换 HDMI、不留黑屏；
  - 首个 `HostSession` 复用预检得到的 `TextRenderer`，避免首次进入重复读卡/解析；后续游戏返回/分辨率切换重建走 `load_with_card_font`；
  - `--host-restore` 路径不加载字体。`testcard` 不渲染 host 文本，不强制读取字体。
- 打包/校验：
  - `build/assets.py` 清单新增独立 `fonts/SlotHost-UI.ttf`（`kind=host-font`，不进入 `optional-ui.pak`），固定校验 size=2,126,260 / SHA-256=`17364dd3…d5cef51`；`version.json` 若存在则校验其 `files` 条目；`verify --binary` 将宽字体纳入反内嵌扫描；
  - `build/dist.sh` 安装 `crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf` → `System/linkSlot/assets/fonts/SlotHost-UI.ttf`；
  - `build/verify.sh` 增加 host 字体大小/SHA-256 与 `version.json` 条目检查，并对 `linkslot` 传 `--binary` 做反内嵌校验；
  - 源仍是 `crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf`，未替换成 `slot-ui` 窄字体。

### 静态测量（本机 arm64 容器 1.96.1，`cargo build --release -p slot --no-default-features --features device`，未出包）

| 指标 | 基线（W1 前） | W1 后 | 变化 |
|---|---:|---:|---:|
| 未剥离 ELF | 25,656,400 B | 23,547,264 B | **-2,109,136 B** |
| `strip --strip-unneeded` 交付 ELF | 21,299,256 B | 19,189,816 B | **-2,109,440 B（-2.012 MiB / -2.109 MB）** |
| SHA-256（stripped） | `24df37cb…40ea08`（基线备份） | `a0b14f52d6ca5b5256f718c3cb57e9cc644a4960977f22bbbf5e6fba5e8a5c38` | — |
| `.rodata` | 5,923,184 B | 3,796,976 B | -2,126,208 B（≈宽字体 2,126,260 B） |
| `.text` | 12,019,424 B | 12,035,904 B | +16,480 B（预检/外部入口等） |
| `.eh_frame` | 1,315,360 B | 1,315,464 B | +104 B |
| `.gcc_except_table` | 458,360 B | 458,524 B | +164 B |
| `.data` / `.data.rel.ro` | 595,760 / 316,224 B | 595,760 / 316,112 B | -112 B |

- 2.126 MB 宽字体完整字节不再出现在 stripped/unstripped 主 ELF（基线两者均为 True，W1 两者均为 False）；narrow `slot-ui` 字体 369,812 B 仍按预期内嵌。
- `readelf -d` NEEDED 完全一致；`readelf --dyn-syms -W` 名称/类型集合 254 项完全一致（仅地址变化）。
- 预读理论收益（按主 ELF 减少字节）：正常 23.8 MB/s ≈ **89 ms**；历史慢卡 13 MB/s ≈ **162 ms**；未真机实测。
- 整包磁盘预计基本不变：ELF -2.11 MB，外置字体 +2.13 MB。

### 测试

- `cargo test -p slot-host`：157 passed（默认 embedded 模式）。
- `cargo test -p slot-host --no-default-features`：156 passed（`from_file` 正常/缺失/空/损坏、路径报错、CJK 度量、现有会话测试经卡上字体路径）。
- `cargo check -q --workspace --all-targets`：通过。
- arm64 device `cargo check -p slot --no-default-features --features device`：通过（仅既有 `host_dock.rs` unused assignment 告警）。
- `python3 build/assets.py install/verify` + `version_json.py` 临时目录验证：78 逻辑资源；host 字体大小/SHA/version 条目通过；对 W1 stripped ELF `verify --binary` 通过（78 项均不残留 ELF）。
- `build/verify.sh` / `build/dist.sh` 语法检查通过。

### 未验证 / 风险

- 未真机验证：TV host 首页/详情长标题/设置/搜索/BGM 路径中文无豆腐块；首次进入 host 额外耗时预算 ≤200 ms；退出 host 恢复 LCD/音频/背光；缺失/损坏字体注入时硬件保持原状；手持普通启动/Fast-Resume 预读与首帧实测。
- 未实现/未执行正式整包 `build/dist.sh`（用户未说「构建」）。
- 回滚：`git revert` 本 W1 提交，或设备依赖临时启用 `slot-host/embedded-font` 生成应急版本。

## W3a：OpenH264/MP4 视频 helper（已完成；Symphonia 仍留主程序，待 W3b）

**实现**
- 新 crate `crates/linkslot-media`（默认 feature `codec` = `openh264` + `mp4`），输出独立二进制 `linkslot-media` 到 `System/linkSlot/bin/linkslot-media`；主 `slot` 以 `default-features=false` 只引用其零 codec 依赖的 `proto` 模块。
- `crates/slot/Cargo.toml`：`openh264`/`mp4` 改 optional；`default = ["host","media-inprocess"]`；`media-inprocess = ["dep:openh264","dep:mp4"]`；`media-helper = []`；`device` 启用 `media-helper` 不启用 `media-inprocess`。
- `crates/linkslot-media/src/proto.rs`：版本化 LSMV 小端协议（28 字节头：magic/version/kind/flags/seq/pts_ms/duration_ms/width/height/payload_len），max payload 921,600 B；校验 magic/version/flags/长度/frame RGBA 尺寸；kind 1 frame / 2 done / 3 error / 4 probe_info / 5 PCM / 6 SFX PCM。
- `crates/linkslot-media/src/video.rs` + `main.rs`：`video` 复刻原 `intro_video` 的 15fps/180 帧弹窗与 30fps timed 流逻辑、PTS/duration/缩放/flush；stdin EOF watcher 取消；`probe-video --stdin` 复刻 Web 上传 MP4 校验（含 H.265/AV1/VP9 命名）。
- `crates/slot/src/media_helper.rs`：轻量客户端（无 codec 依赖）；spawn/argv（不经 shell）、有界 2 消息同步通道背压、10 s idle 超时、畸形头/长度拒绝、callback 取消/断开时关闭 stdin→等待 150 ms→kill/wait→回收线程，防僵尸；helper 路径 `$SLOT_MEDIA_HELPER` 或当前可执行文件同目录 `linkslot-media`。
- `crates/slot/src/intro_video.rs`：`media-inprocess` 保留桌面默认进程内 OpenH264/MP4；仅 `media-helper` 时走向 helper 客户端，缺失/失败记录一次并返回 `None/false`；`duration_ms` 改为无 mp4 依赖的只读 `moov/mvhd` 盒解析；`validate_video_bytes` 双后端接 Web 上传。
- `crates/slot/src/web/roms.rs`：视频上传校验改调用 `intro_video::validate_video_bytes`。
- `build/dist.sh` 构建/安装/strip `linkslot-media`（不加入 `launch.sh` 预读）；`build/verify.sh` 将 `linkslot-media` 纳入必需文件与架构/GLIBC 校验。

**等价/行为测试**
- `linkslot-media` 采样片输出与旧进程内基线哈希逐值一致：弹窗 177 帧 `(260×173)` RGBA FNV `3c1536c83d6d405c`、duration FNV `fe0c933e1307cb57`；timed 351 帧 RGBA `29011df287c7ce18`、meta `74569ffa53fdb992`；`decode_video_frames` 单元测试同样断言这些哈希；`carousel.mp4` duration_ms 自写解析为 `11634`（测试通过）。
- 手工/临时测试通过真实 `linkslot-media.exe` 协议输出复核两组哈希；`slot` helper 后端经客户端跑同一采样得到相同哈希，取消后 2 帧即停并回收，缺失 helper 返回 false 并单次日志。
- Web helper 模式上传校验测试 `a_video_the_handheld_cannot_play_is_rejected` 通过（真实 helper 进程；缺失时返回“媒体解码组件缺失”）。
- `cargo test -q -p linkslot-media`：协议 2 + 视频 2 + 校验 1（共 4+ 测试，通过）；`cargo test -q -p slot --lib intro_video` 4 passed；`web` 视频上传默认/helper 模式通过；`cargo check -q --workspace --all-targets` 通过。

**arm64 device 静态测量（release，未出包）**
| 指标 | W1 后 | W3a 后 | 变化 |
|---|---:|---:|---:|
| slot 未剥离 | 23,547,264 B | 22,576,496 B | -970,768 B |
| slot `strip --strip-unneeded` | 19,189,816 B | 18,387,000 B | **-802,816 B（-0.766 MiB）** |
| stripped SHA-256 | `a0b14f52…e5b319` | `9cfe7f86d181f2232626e98bba4fe4042d57238c7f2a03fd32fbb7aa610602d2` | — |
| `linkslot-media` 未剥离 / stripped | — | 1,530,240 / **1,209,144 B** | 新增 card-only |
- `.text` 12,035,904 → 11,353,392 B（-682,512）；`.rodata` 3,796,976 → 3,758,672 B（-38,304）；`.eh_frame` 1,315,464 → 1,264,720 B；`.gcc_except_table` 458,524 → 458,568 B；`.data` 595,760 不变；`.data.rel.ro` 316,112 → 313,088 B。
- 主 ELF 符号/字节：`nm -C` 中 `Wels`/`openh264`/`mp4::` 匹配 **0**（helper stripped 分别 545/18/182）；主 ELF `NEEDED` 去掉 `libstdc++.so.6`（helper 保留 `libstdc++.so.6`）。Symphonia 仍 482 处匹配，属 W3b 范围。
- `cargo tree -e features -p slot --no-default-features --features device` 不再出现 openh264/mp4；Symphonia 仍在，W3b 移除。
- 预读理论节省：主 ELF -802,816 B，正常 23.8 MB/s ≈ 34 ms，慢卡 13 MB/s ≈ 62 ms；整包总量增加 helper 1.21 MB，不在启动预读。
- 回退：切回 `media-inprocess`（设备临时启用）即恢复进程内视频解码，不改业务逻辑。

**未验证 / 风险**
- 未真机测 helper 冷启动/首帧额外延迟（预算 ≤300 ms）、取消后无僵尸、丢失/崩溃 fallback 观感、持续播放帧率节奏；未真机测 Web 上传交互。helper 缺失时视频封面降级与上传明确错误已由自动/临时测试覆盖。

## W3b：Symphonia BGM helper + probe（已完成代码与静态测量；真机音频预算待验证）

**实现**
- `crates/linkslot-media/src/audio.rs`（新）：从原 `slot/src/audio/bgm.rs` / `switch_sfx.rs` 原样迁出 `TrackDecoder`（symphonia 解码 + 48 kHz 立体声重采样分块）与 `decode_custom_audio`（自定义音效剪裁），附 4 个独立单测。
- `crates/linkslot-media/src/main.rs`：新增 `bgm --path --out-rate --channels --packet-frames`（默认 48k/2/512，输出 `KIND_PCM` f32 LE 分块，EOF 后 `DONE`，stdin EOF 取消，≤512 MiB 普通文件限制）、`probe-bgm --path`（真实解码首个立体声块并返回 `KIND_PROBE_INFO` JSON `source_rate/channels` + `DONE`）、`decode-sfx --stdin [--hint EXT]`（≤1 MiB，输出 `KIND_SFX_PCM` i16 LE + `DONE`）。
- `crates/slot/Cargo.toml`：`symphonia` 改 optional 并只在 `media-inprocess` 启用；`device` 不含 codec 依赖；`crates/linkslot-media` 的 `codec` feature 启用 symphonia。
- `crates/slot/src/media_helper.rs`：新增 `run_helper_with_io_cancel` / `run_helper_cancellable`，外部 `AtomicBool` 取消在 ≤50 ms 粒度检查，idle 计时按真实进展更新；保留原无 cancel 接口。
- `crates/slot/src/audio/bgm.rs`：原进程内 `TrackDecoder`/解码实现 feature-gate 到 `media-inprocess`；仅 `media-helper` 时新增 `MediaTrack`（每轨单 helper，读取线程→有界 `sync_channel`，支持首块预读、`recv_chunk`、`shutdown`/Drop 取消并回收）与 `probe_bgm_file`（走 `probe-bgm`，helper 缺失明确报“BGM 解码组件缺失（linkslot-media）”）；worker 统一经 `DecodeSource` 打开。
- `crates/slot/src/audio/switch_sfx.rs`：原 `decode_custom_audio` feature-gate 到 `media-inprocess`；`media-helper` 时走 `decode-sfx --stdin`，helper 缺失明确报“音效解码组件缺失”，保持原仅支持格式与错误语义。
- 回退：设备构建临时启用 `media-inprocess`（或直接 revert 本 W3b 提交回到 W3a `60030ff`）即恢复主进程内 Symphonia，不影响视频 helper 与 Web 协议。

**测试**
- `cargo test -p linkslot-media`：6 passed（协议 + 视频 + 校验 + WAV/流式 BGM/自定义 SFX 解码）。
- `cargo test -p slot --lib audio::bgm::tests`：7 passed（默认进程内）；`--no-default-features --features host,media-helper` 同 7 passed（含 `bgm_worker_streams_decoded_chunks_in_both_backends`，真实 debug helper 进程）。
- `cargo test -p slot --lib audio::switch_sfx::tests`：7 passed（两种后端）。
- 此前 Web 上传 `background_music_probe_accepts_playable_wav_and_rejects_junk`、`custom_profile_and_wav_upload_roundtrip` 在 helper 模式通过。
- 本机 debug helper 实测（非真机）：`bgm` 启动到首包 PCM 中位 **6.0 ms**（7 次：24.4/7.1/6.0/5.6/5.9/5.8/6.5 ms）；`probe-bgm` 8.9 ms；远低于 300 ms 预算，但 arm64 真机冷启动/连续播放 underrun/爆音未测。

**arm64 device 静态测量（release，未出包）**
| 指标 | W3a 后 | W3b 后 | 变化 |
|---|---:|---:|---:|
| slot 未剥离 | 22,576,496 B | 21,409,024 B | -1,167,472 B |
| slot `strip --strip-unneeded` | 18,387,000 B | 17,377,080 B | **-1,009,920 B（-0.963 MiB）** |
| stripped SHA-256 | `9cfe7f86…610602d2` | `a2167424e00870c24b66e78bb193eb37fe6caf5fbe06b399b1a84cb5cf231537` | — |
| `linkslot-media` 未剥离 / stripped | 1,530,240 / 1,209,144 B | 2,993,544 / **2,464,832 B** | 未剥离 +1,463,304 / stripped +1,255,688 B |
| helper stripped SHA-256 | `5b470a31…` | `8174d4e4cf661dc44100deb47f0c036b6685970ad716b03fe93eb662a6c3f711` | — |
- 段变化：`.text` 11,353,392 → 11,058,416 B（-294,976）；`.rodata` 3,758,672 → 3,682,944 B（-75,728）；`.eh_frame` 1,264,720 → 1,219,496 B（-45,224）；`.gcc_except_table` 458,568 → 451,740 B（-6,828）；`.data.rel.ro` 313,088 → 297,392 B（-15,696）。
- `nm -C`：主 ELF 中 `symphonia` 匹配 **0**（W3a 为 482），helper 中 **482**；`Wels/openh264/mp4::` 仍为 0。主 ELF `NEEDED` 无 `libstdc++.so.6`，helper 保留（symphonia/openh264 的 C++ 依赖只在 helper）。
- `cargo tree -e features -p slot --no-default-features --features device` 不再出现 openh264/mp4/symphonia。
- 预读理论节省：主 ELF -1,009,920 B，正常 23.8 MB/s ≈ 42 ms，慢卡 13 MB/s ≈ 78 ms；helper 增大 1.26 MB 但仅卡上按需启动、不进 `launch.sh` 预读。W1→W3b 累计可信主 ELF：21,299,256 → 17,377,080 B（-3,922,176 B，-3.74 MiB）。
- 回退：见上（`media-inprocess` 或 revert）。

**未验证 / 风险**
- 未真机验证 BGM 首播/切歌从请求到首包 PCM ≤300 ms、连续播放零新增 underrun/爆音；仅主机 debug helper 启动延迟与时延结构验证。按设计“预算不满足则不保留”的门槛，本项需真机验收；当前保留代码但可通过 feature 一键回退到 W3a。
- 未真机验证 helper 缺失时书架静默降级、Web 上传返回明确“BGM 解码组件缺失”错误、切歌取消无残留 helper 进程。
- 未执行整包 `build/dist.sh`（用户未说「构建」）；版本号未改。

## W4：运行时 SVG 栈消除（盘点后按停止条件停止，未改运行时路径）

- 完成只读盘点与像素基线：
  - 新测试 `crates/slot-ui/tests/svg_inventory.rs` + `crates/slot-ui/tests/golden/svg_faces.txt`（252 条确定性指纹，覆盖 27 个运行时 SVG 模板及 9 机种/任意壳色/3 画布/2 语言/选择器几何等变体轴）；`cargo test -p slot-ui --test svg_inventory` 通过。
  - 详细模板清单、调用点、特征与决策见 `doc/w4-svg-inventory.md`。
- 停止依据：
  1. 依赖全有或全无（`resvg→usvg→tiny-skia`）；只要 `board_face`/生成式 picker SVG 任一保留，删依赖收益为 0。
  2. `board_face` 有任意 RGB `ShellChoice.colour` × 5 个含 pattern/gradient/feGaussianBlur/clipPath 的板图，颜色在解析前替换；运行时几何 `format!` 生成 picker 路径；无法合理枚举，完整替代等于重写渲染/染色器，违反"不要为 0.48MiB 大面积重写渲染代码"。
  3. 命名可删符号（`resvg` 50,880 + `usvg` 155,324 + `tiny_skia` 117,680）= **323,884 B（0.309 MiB）** 已低于 0.4 MiB 门槛；`fontdue` 21,880 B 因运行时文字/图标必须保留，设计 4.5 "fontdue 符号全部消失" 与现状冲突；预栅格原始位图为数 MiB，塞回 ELF 或走外置资产都会进一步侵蚀收益/引入首用 I/O。
- 未执行：未删依赖、未改 `slot-ui` 运行时代码、未做 stub 构建实验（盘点已触发停止条件）；未升版本、未出包。未来若重启应作为独立项目并先实测整栈移除上限。
- 回滚/影响：仅新增测试与文档，无运行时行为变化。

## W2：独立 linkslot-host（评估后停止，未拆代码）

- 当前 W3b device 未剥离 ELF 命名符号：`slot_host::` 324 项 **237,816 B**，`slot::host_dock::` 64 项 **75,300 B**，合计 **313,116 B（0.299 MiB）**；`winit/`、`cpal/`、`gilrs/` 在 device 构建中均为 0（host 专属依赖已被 feature gate）。
- 停止依据：
  1. 仅命名代码 0.299 MiB 已低于设计停止线（W1 后实测收益 <0.3 MiB；另含匿名/泛型部分的真实上限未验证）。
  2. TV/恢复矩阵（掌机普通启动无 host 进程、host 退出/异常 kill/断电恢复、HDMI/音频/背光/触控恢复、旧参数/旧版本不兼容）在无真机/ADB 环境下无法验证；按"TV/恢复风险无法验证则停止并数据化上报"停止。
  3. 本项是可选 TV 独立安装/更新的产品决策，当前没有该产品需求；拆 crate 会改动 launcher 协议、`/run/linkdock` 恢复和 version/manifest 同源约束，风险/维护成本高于约 0.3 MiB 命名收益。
- 未执行：未新建 `linkslot-host` crate、未改 `launch.sh`/`build/dist.sh`/`verify.sh`/`version.json` 协议；未升版本、未出包、未 push。
