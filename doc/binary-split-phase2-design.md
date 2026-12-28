# linkSlot 主二进制第二阶段拆分详细设计（交接版）

> 状态：**设计文档，仅评估与交接；本文不授权实施、不授权构建或发布。**
> 编写基线：2026-12-25，`DEV` 分支提交 `40f5460`（本地，含此前的资源外置、剥离、字体缩小和启动优化）。
> 关联：[原拆分计划](binary-split-plan.md)、[开机观测](boot-observability.md)。

## 0. 给执行人的一句话

第一阶段已经把主程序从 45.6 MB 降到约 21.3 MB；第二阶段不要再尝试“拆 Rust 核心/SQLite/LinkPlay”，按下列顺序做：

1. **先把 TV host 模式独占的 2.126 MB 宽中文字体移出主 ELF**；这是当前最大、边界最清楚、预计 1～2 人日可交付的项。
2. 只有产品仍要求进一步缩主程序时，再做**媒体解码 helper**（OpenH264 + Symphonia，符号下限约 1.18 MiB）。
3. **构建期消除运行时 SVG 栈**收益约 0.5 MiB，但重写/像素风险最高，先做原型和清单，不达标就止步。
4. **独立 `linkslot-host` 可执行**是产品/更新单元选择，不是主要开机加速项；在第 1 步移走字体后，它单独带来的主 ELF 收益只剩约 0.3～1 MiB 量级，必须实测后再决定是否投入。

任何一项开始前都要向用户说明：预计改哪个启动阶段、收益多少、首次使用代价、回退方法。**在用户明确确认前不要写实施代码；没有用户明说“构建”不要打包或改版本号。**

---

## 1. 当前基线（必须先看懂）

### 1.1 交付二进制

最近一次可用的设备交付产物：`artifacts/linkslot/System/linkSlot/bin/linkslot`。

| 项目 | 字节 | 说明 |
|---|---:|---|
| 剥离后的交付主 ELF | **21,299,256** | `strip --strip-unneeded`，内部符号几乎为 0 |
| 未剥离构建产物 | 25,656,400 | 仅用于 `nm/readelf` 分析，不随卡交付 |
| `.text` | 12,019,424 | 约 56.4% |
| `.rodata` | 5,923,184 | 约 27.8% |
| `.data` | 595,760 | |
| `.eh_frame` | 1,315,360 | 展开元数据 |
| `.gcc_except_table` | 458,360 | 异常处理表 |
| `.data.rel.ro` | 316,224 | |

原基线 45,605,464 B；第一阶段已删去约 24.3 MB，其中最大两项是内部符号（运行不需要）和 18.37 MB 逻辑外置素材。

### 1.2 当前符号归属量级

`nm -S --size-sort -C target/dist-build/release/slot` 的人工归类；**是排查线索，不是可节省字节承诺**，因为符号可被内联/合并为匿名段，泛型 std 代码也会随调用方归属变化。

| 类别 | 符号大小量级 | 结论 |
|---|---:|---|
| Rust std/core/alloc/unwind | 3.34 MiB | 公共运行底座，不能靠拆库变小 |
| slot 自身 crates | 2.88 MiB | 启动/模拟器/会话/UI，继续拆进程风险高 |
| 匿名/本地编译数据 | 2.32 MiB | **其中含 slot-host 的 2.126 MB 宽字体**，见下 |
| Symphonia | 0.78 MiB | BGM 解码，冷功能，可搬 helper |
| SQLite | 0.62 MiB | 启动数据面，必须留主程序 |
| resvg/usvg/tiny-skia/fontdue | 0.48 MiB | 运行时 SVG 栈；另有匿名代码/数据未计全 |
| OpenH264/Wels | 0.40 MiB | 开场视频预览，冷功能，可搬 helper |
| slot-host + host_dock 可归属代码 | 约 0.32 MiB | 另有泛型/匿名代码未计全 |
| 其他第三方（图片、serde、TLS、MP4等） | 分散且较小 | 单项收益低，不优先拆 |

### 1.3 为什么优先 host 字体

- `crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf`：**2,126,260 B**，SHA-256 `17364DD335F23C61B79A92FBF0EB679CAE47D1BCACDED8F56654F3969D5CEF51`。
- 它被 `crates/slot-host/src/ui/text.rs` 的 `EMBEDDED_FONT = include_bytes!(...)` 直接嵌入，`TextRenderer::new()` 传给 `fontdue::Font::from_bytes`。
- 该字体是 host 原生 TV UI 用的**宽 Noto Sans SC/GB2312 子集**，为动态游戏名和页面保留大量字形。**不要拿 `slot-ui` 已缩到 369,812 B 的窄字体替换 host 字体**，否则 TV 上动态标题/设置页会永久缺字。
- 当前 `crates/slot/Cargo.toml` 无条件依赖 `slot-host`；设备主 bin `slot` 同时包含 `device_app`、`host_dock` 和 host UI 字体。最近字体瘦身只缩了 `slot-ui` 的副本，因此主 ELF 里仍保留这整块 2.126 MB 的 host 副本。
- 它只服务 `--host` / `--host-restore` TV 路径，**普通手持开机和 Fast-Resume 不需要**。

### 1.4 开机预读成本

`card/System/linkSlot/shell/launch.sh` 在 exec 主程序前顺序执行整文件 `dd`（约 line 142–147）。历史上正常卡速约 23～24 MB/s：

- 每减少 1 MB，约省 **42 ms** 预读；
- 异常慢卡约 13 MB/s 时约 77 ms/MB，但不能用异常样本宣传收益；
- 当前 21.3 MB 正常约 0.89～0.97 s。移走 host 字体理论省约 85～95 ms，叠加对齐/动态装载可能略多，必须真机测量。
- 只有**主程序交付 ELF**会走这段 `dd`；独立 helper 或大资源只要不被预读、不在首帧前同步加载，就不会增加手持开机读取量。

### 1.5 不可违背的约束

1. 辅助可执行、媒体库、host 字体绝不能被 `launch.sh` 的预读 `dd` 读到。
2. 手持普通启动、Fast-Resume、强制弹卡/恢复不能启动媒体 helper，不能解析 host 字体。
3. 不打开 fat LTO。`Cargo.toml` 已注明 aarch64 fat-LTO 曾导致启动/菜单代码缺失并卡屏。
4. 不引入压缩壳/自解压（UPX 等）。
5. 不改存档、ROM、云同步协议、既有设置格式；不升版本号、不 build 包、不 tag、不 push。
6. 新交付路径必须同时更新 `build/dist.sh`、`build/verify.sh`、资产生成/校验、`version.json` 来源和回退开关；缺件必须可诊断，不能黑屏或崩溃。

---

## 2. 工作包 W1：外置 host 专属宽字体（第一优先）

### 2.1 目标与非目标

- **目标**：设备手持主二进制不再包含 `slot-host/assets/SlotSimplifiedChinese-ui.ttf` 的 2,126,260 字节；host 模式仍使用同一份宽字体、同样字形/字号/advance/抗锯齿。
- **非目标**：本步不把整个 host 代码拆出去，不缩 host 字体内容，不改 `slot-ui` 的窄字体和全量字体两级加载链。
- 预计主 ELF 减少 **≥2.10 MB**（字体2.126 MB及可能的段对齐），预读理论省约 **85～95 ms**；这是预读字节收益，不等于测得首帧收益。

### 2.2 Feature 设计

`crates/slot-host/Cargo.toml` 建议：

```toml
[features]
default = ["embedded-font"]
embedded-font = []
```

- 桌面默认、`slot-host` 单测/渲染测试继续启用 `embedded-font`，行为完全不变。
- `crates/slot/Cargo.toml` 改为关闭依赖的默认 features，并让桌面 `host` feature显式带回内嵌字体，设备 `device` 不带：

```toml
slot-host = { path = "../slot-host", default-features = false }

[features]
default = ["host"]
host = ["dep:winit", "dep:cpal", "dep:gilrs", "slot-gfx/host", "slot-host/embedded-font"]
device = ["slot-gfx/device", "linkplay/device", "external-assets"] # 不含 slot-host/embedded-font
```

注意：`slot` 的 `host` feature 是桌面 winit/cpal/gilrs，不等于这里的 `slot-host/embedded-font`；不要混用。
- 可选回退：设备依赖临时加 `features=["embedded-font"]` 就回到当前内嵌形态，用于 A/B 或应急发布，不改业务代码。

### 2.3 `TextRenderer` 接口改造

文件：`crates/slot-host/src/ui/text.rs`。

现状只有 `TextRenderer::new()` 从 `EMBEDDED_FONT` 解析。建议改成：

```rust
pub const HOST_UI_FONT_REL: &str = "System/linkSlot/assets/fonts/SlotHost-UI.ttf";

impl TextRenderer {
    /// 桌面/测试默认路径：保留原行为。
    #[cfg(feature = "embedded-font")]
    pub fn new() -> Result<Self, TextError> {
        Self::from_bytes(EMBEDDED_FONT)
    }

    /// 显式注入字节，必须与旧实现使用完全相同的 FontSettings。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TextError> {
        let font = Font::from_bytes(bytes, FontSettings {
            load_substitutions: false,
            ..FontSettings::default()
        }).map_err(|err| TextError::Font(err.to_string()))?;
        Ok(Self { font, cache: HashMap::new() })
    }

    /// 设备 host 模式使用；错误带路径，不能静默回退到窄字体。
    pub fn from_file(path: &std::path::Path) -> Result<Self, TextError> {
        let bytes = std::fs::read(path)
            .map_err(|e| TextError::Font(format!("{}: {e}", path.display())))?;
        Self::from_bytes(&bytes)
    }
}
```

实施者需按当前 `fontdue` 版本确认 `Font::from_bytes` 是否复制/借用输入；若借用，应把字体存储改为 `Font<'static>` 兼容的自有缓冲或使用库提供的 owned API，禁止 unsafe 延长临时 `Vec` 生命周期。

- `EMBEDDED_FONT` 与 `new()` 仅 `#[cfg(feature="embedded-font")]` 编译。
- `has_glyph` 等测试辅助不变；`measure/fit/draw` 逻辑不改。
- 字体缓存仍只在 `TextRenderer` 实例内，首次 host 请求时解析一次。

### 2.4 `HostSession` 注入点

文件：`crates/slot-host/src/ui/mod.rs`。

- 现状 `HostSession::load_with_resolution` 在 line 343 直接 `TextRenderer::new()`。
- 新增核心构造函数：

```rust
pub fn load_with_resolution_and_text(
    root: impl Into<PathBuf>,
    resolution: HostResolution,
    text: TextRenderer,
) -> Result<Self, String>
```

将现有主体迁入；`load/load_with_resolution` 保留为默认（feature gated 或 desktop convenience）封装，先构造默认内嵌 `TextRenderer` 再调用核心。
- 新增不依赖内嵌字体的设备入口，名字可定为 `load_with_card_font(root, resolution)`：先取 root 规范化为 PathBuf，再 `TextRenderer::from_file(&root.join(HOST_UI_FONT_REL))`，再调 `load_with_resolution_and_text`。
- 避免隐式全局 `OnceLock` 字体：多实例测试会互相污染，也无法测试坏字体回退。
- 测试构造 `TextRenderer::new()` 的单元继续用默认 feature；新增 `from_bytes/from_file` 测试在 `--no-default-features` 下也能跑（准备临时测试字体副本）。

### 2.5 Device host 入口与失败处理

文件：`crates/slot/src/host_dock.rs`、`crates/slot/src/main.rs`、`crates/slot-host/src/ui/mod.rs`。

- `main.rs` 的设备分支仍只识别 `--host`、`--host-restore`；不改参数协议和退出码。
- `host_dock::run_host` 在调用 `HostSession::load_with_resolution` 的位置改用设备外部字体入口。root 来源以现有 `--root` 解析结果为准，不能硬编码 `/mnt/sdcard`。
- **在真正切换 disp/audio/backlight 前完成字体读取/解析和必要的 HostSession 初始化**；若现有顺序不是这样，把字体预检前移，只做字体资源和只读文件检查。字体缺失/损坏时：
  - 写明确日志：期望路径、错误原因；
  - 返回现有可恢复失败码或空 UI fallback，绝不能留下黑屏/错误显示模式；
  - 不静默使用 `slot-ui` 窄字体，避免字缺得无声无息。
- `--host-restore` 不渲染文字，不应强制读取字体。
- `slot::frontend::open_host_settings` 的 `slot_host::ui::SettingsPage` 引用在无 embedded-font 时仍能编译（SettingsPage 类型不依赖字体）；只有构造 `TextRenderer::new()` 的调用点需 feature gate。

### 2.6 打包、路径与校验

1. 输出路径固定：`System/linkSlot/assets/fonts/SlotHost-UI.ttf`。
2. `build/dist.sh` 在 copy 卡上字体附近新增一次受控安装（只复制，不改字体）。不要把它加入 `assets/ui/optional-ui.pak`：它是 host 启动必须顺序读取的独立字体，不是 54 张可选 UI 图的一部分。
3. 源文件仍是 `crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf`，避免两份源漂移；可在构建时改名复制。
4. `build/verify.sh` 新增检查：文件存在、大小=2,126,260、SHA-256=`17364…CEF51`；若已有通用清单/GNU `sha256sum` 机制，沿用该机制写入机器可读 manifest。
5. `version.json` 的 files 必须包含该新路径和哈希；生成器若自动扫描 OUT 应验证数量+1，避免手写遗漏。
6. 许可证/NOTICE：该字体沿用现有嵌入字体许可说明；外置不改变许可义务。
7. 设备主 ELF 反嵌入检查：用完整字体字节或哈希确认 `target/dist-build/release/slot` 不含 2,126,260 字节的旧字体 blob；保留 `slot-ui/assets/SlotSimplifiedChinese-ui.ttf` 的 369,812 B 窄字体是预期。

### 2.7 测试清单与验收

**自动测试**

- `cargo test -q -p slot-host`：默认 embedded 模式原测试全过。
- `cargo test -q -p slot-host --no-default-features`：新 `from_file` 正常/缺失/损坏/空文件、CJK 测量与默认 embedded 结果逐项一致。
- `cargo check -q --workspace --all-targets`。
- arm64 device：`cargo build --release --target-dir target/dist-build -p slot --no-default-features --features device`；`nm`/`strings`/字节扫描确认字体不进入主 ELF。
- 打包构建只在用户明确说“构建”时执行；校验主 ELF 实际缩减、字体文件哈希、版本清单。DEV 不改版本号。

**真机/人工验证**

- 设备 host 模式从 TV 输出进入，首页、游戏详情动态长标题、设置页、搜索、中文/BGM路径标识均无缺字/豆腐块；与原版截图逐像素或局部对比。
- 首次进入 host 的额外耗时应记录（字体从卡读取约2.1 MB + fontdue解析原本就发生，新增主要是一次读卡）。建议初始预算：host 首屏额外≤200 ms、无闪黑；超过则先优化读取（在 host 请求确认后提前预热/与现有资源并行），不得靠缩窄字体掩盖。
- 退出 host→恢复掌机面板/音频/背光原回归全用。字体加载失败注入测试：重命名卡上文件，确认清晰报错且硬件恢复。
- 手持普通启动与 Fast-Resume 各3～5次：主 ELF 缩减后预读中位应改善；**没有证据前不得写“零影响”**，至少检查预读时间和 `first ui/first game frame` 不劣化超过噪声门槛。DEV包全量磁盘大小应基本不变（ELF少2.126MB、外置多2.126MB）。

**W1 停止/进阶条件**

- 实测主 ELF 缩减≥2.10 MB且 host 功能/首屏预算通过：保留为第二阶段默认成果。
- 若 host 首次启动额外延迟超预算且预热不能解决：可保留设备内嵌作为临时回退，但不能宣称已拿到预读收益。
- 只有 W1 已交付后仍需要进一步减主 ELF，才进入 W2/W3。

---

## 3. 工作包 W3：可选媒体解码 helper（第二优先，代码收益最大）

> 建议先实现 OpenH264 视频 helper，验收稳定后再决定是否把 Symphonia BGM 也搬出。不要第一版同时改视频、BGM、实时混音。

### 3.1 边界

| 解码器 | 当前代码 | 调用时机 | 处理 |
|---|---|---|---|
| OpenH264 + MP4 解复用 | `crates/slot/src/intro_video.rs` | 游戏详情开场视频预览；手持弹窗15fps条带；TV detail最多30fps | 新 helper，按需启动 |
| Symphonia WAV/OGG/MP3 | `crates/slot/src/audio/bgm.rs` | 书架BGM开启后后台线程惰性启动；Web上传前 `probe_bgm_file` 验证 | 第二 helper 子命令或同一二进制，按需启动 |
| 普通游戏音频 resampler/ALSA | `audio/` 其他模块 | 每帧模拟器主路径 | **必须留主程序** |
| 图片 PNG/JPEG解码 | image codecs | 封面等首帧/游戏选择相关 | 留主程序，不拆 |

### 3.2 新 crate / 二进制

建议新 workspace crate `crates/slot-media`，输出独立二进制安装到 `System/linkSlot/bin/linkslot-media`（文件名最终可按打包惯例调整），依赖仅 `openh264`、`mp4`/`mp4_bitstream_converter`、`symphonia`、`serde` 等 helper 所需库。主 `slot` 设备构建删除这三个依赖；桌面/测试可保留 in-process 实现 feature。

主程序新增轻量 `media_helper` 客户端模块（只做 spawn/协议/超时/回收，不链接编解码器）。不要用 C ABI 把 OpenH264 C++ 对象跨进程传，helper 与主进程只传纯数据。

### 3.3 视频协议（建议版本化，端序固定小端）

每次视频预览启动一个短生命周期子进程：

```text
linkslot-media video --path <absolute-path> --max-width <px> --max-height <px> [--max-fps 15|30] [--timed]
```

- 参数用 argv 直接传，不经 shell；路径验证由父进程先完成，helper 再确认普通文件/大小上限。
- stdin 关闭或父进程退出即取消；父进程最多保留一个视频 helper，打开新视频/关闭详情/销毁会话时 cancel→等待退出→超时 kill→wait，绝不留僵尸。
- stdout只走二进制帧协议；stderr逐行日志（父进程可加 `slot: media:` 前缀）。

建议消息：

| 字段 | 类型 | 说明 |
|---|---|---|
| magic | `[u8;4]` = `LSMV` | 防错位 |
| version | u16 | 从1开始，不兼容就报错 |
| kind | u8 | 1=frame,2=done,3=error,4=probe_info |
| flags | u8 | 保留0 |
| seq | u32 | 帧序号 |
| pts_ms | u32 | 帧时间戳；probe时0 |
| duration_ms | u32 | 总时长；未知0 |
| width,height | u16 | RGBA帧尺寸；其它消息0 |
| payload_len | u32 | 小端；必须≤约定上限（如现有VIDEO_MAX_W×MAX_H×4） |
| payload | bytes | frame为RGBA8888；error为UTF-8文本；done空 |

- 父进程读取线程负责 framing、超时和背压。建议有界队列2帧（TV timed）或现有弹窗条带所需上限；消费者跟不上时丢旧帧/按原逻辑节流，不能无限内存增长。
- 必须保留现有`duration_ms`只读MP4头、`decode_stream_timed`按源PTS重采样至≤30fps等行为；协议只是搬运帧，时序判断尽量留在已有前端逻辑，减少行为漂移。
- helper缺失/启动失败/崩溃：视频路径返回现有`None/false`，界面退化到静态封面并记录一次原因；不得让打开详情或返回书架崩溃。
- 音频被忽略的现状保持，不把视频 helper扩展为音视频同步。

**验收**：原 `intro_video` 单元/集成样本全部通过；同一片源经helper逐帧RGBA、pts、duration与in-process基线一致；取消后无僵尸；首帧额外启动延迟目标≤300ms（建议预算，可据真机调整），持续播放帧数/节奏不回归；缺失helper UI可退化。

### 3.4 BGM helper / probe（第二阶段再评估）

`audio/bgm.rs` 的 `BgmPlayer` 仅在BGM开启且书架活跃后启动线程，不能在Fast-Resume启动。方案：

- helper子命令 `linkslot-media bgm --path <file> --out-rate 48000 --channels 1|2 --packet-frames 512`，输出带序号PCM帧（i16 LE或f32约定一种），EOF/错误同视频框架。
- 主程序继续拥有 `Ring`、混音、淡入淡出、切歌节奏 `rhythm_period_ms`、BGM开关与目录扫描；helper只解码/重采样成固定48k PCM。父进程按条选择/取消子进程，保持背压，最多一个活跃BGM helper。
- 首播/切歌需预热首包；初始预算：从请求到首包PCM≤300ms、连续播放零新增underrun/爆音。若达不到，先保留Symphonia在主程序，仅搬OpenH264，不能为0.78MiB牺牲BGM手感。
- `probe_bgm_file(path)`用于Web上传前验证。可同步启动helper `probe-bgm`，返回真实PCM帧数、源采样率、通道数或错误文本；helper缺失时Web明确返回“BGM解码组件缺失”的503/错误，不能假装成功或崩溃。保持现有仅支持WAV/OGG/MP3的拒绝行为。

### 3.5 Feature / 回退与打包

建议主 `slot` features：

```toml
# 概念示意：先把 openh264 / mp4 / symphonia 依赖标为 optional = true。
# 桌面默认继续在进程内解码；设备构建无默认features，只启用轻量客户端。
default = ["host", "media-inprocess"]
media-inprocess = ["dep:openh264", "dep:mp4", "dep:symphonia"]
media-helper-client = []
device = ["slot-gfx/device", "linkplay/device", "external-assets", "media-helper-client"]
```

Cargo feature 不能“关闭一个已默认启用的依赖”；更清晰做法是让 `openh264/mp4/symphonia` 成为 optional，仅在 `media-inprocess` 启用；`device`不再隐式启用它，而是启用 `media-helper-client`（无这些依赖）。桌面默认features继续启用`media-inprocess`。执行人需用 `cargo tree -e features -p slot --no-default-features --features device` 验证依赖树上三者全部消失，并检查 `nm` 不再有 `Wels*`/`symphonia*`/MP4 box符号。

- `build/dist.sh`额外复制helper到卡上`System/linkSlot/bin/`，只strip该helper，不向launch.sh预读加入它；`build/verify.sh`验证aarch64/GLIBC≤2.31/哈希/缺失提示；version.json列出helper。整包总占用可能增加（helper与主程序各自静态链接std及可能共享的codec crates），只承诺主ELF缩减和预读收益。
- 回退：设备保留`media-inprocess`应急构建；运行时helper缺失自动降级；不能把helper设为缺失即商店/游戏启动失败。
- 预期：按当前符号量级，OpenH264+MP4相关＋Symphonia全部移出后主ELF实际可能减约1.2～1.6MB（下限Wels+Symphonia符号约1.18MiB）；预读理论省约50～70ms。若实际<1MB，重新评估维护成本是否值得。

---

## 4. 工作包 W4：构建期消除运行时 SVG 栈（收益中等、难度最高）

### 4.1 现状与目标

当前设备 `slot-ui` 链接 `resvg/usvg/tiny-skia/fontdue`，可归属符号约0.48MiB（另有匿名/泛型）。调用点：

- `silhouette.rs`：内嵌 cart/fc/gb/gbc SVG 生成轮廓/细节遮罩；输入尺寸和壳型等参数。
- `board.rs`：`BOARD_*_SVG`、`SOCKET_SVG`、`CHIP_*_SVG`；`board_face` 会做主题/颜色/机种动态替换；`socket_face/chip_face` 固定SVG尺寸光栅化。
- `gbc_picker.rs`：部分动态色/端子图仍由SVG生成。
- `link_art.rs`：内嵌插头/热点/WiFi等SVG及颜色/状态组合。

**目标**：设备构建不链接SVG光栅器，把固定模板在构建期离线生成无损RGBA/PNG/WEBP只读资产；运行时只读取/覆盖颜色/文字/缓存。**不是**把同样SVG原封不动搬进helper让首次打开更慢。

### 4.2 必做盘点（先交清单，不改业务）

为每个调用点记录：模板SHA、目标宽高、缩放/面板档位、颜色/文字/主题输入、调用频率、是否首帧必需、输出像素哈希。

建议在 `build/` 加只读生成工具（如 `tools/preraster_svg.py`/Rust xtask）固定resvg版本，产物纳入生成清单；清单记录`name, input_svg_hash, w,h, variant_key, output_path, rgba_sha256`。变体键必须覆盖日间/夜间或仓库现有主题，不接受未登记变体运行时回退到SVG。

### 4.3 分类处理

1. **固定几何遮罩/细节**：`silhouette.rs`、`socket_face`、`chip_face`、固定`link_art` → 直接构建期生成，运行时decode缓存。
2. **有限主题/机种颜色变体**：`board_face`等枚举颜色/机种组合 → 预先枚举或在紧凑base mask上做运行时像素染色（不运行SVG）。需对比染色与原SVG逐像素误差≤现有黄金容忍。
3. **含动态文字/游戏名**：不让resvg渲染动态文字；沿用 `slot-ui::text`/Canvas绘制到已预栅格化的底图，与现有其他面板做法一致。
4. **真正无限/高成本动态模板**：若盘点发现无法合理枚举，本项降级或停止；不要为0.48MiB大面积重写渲染代码。

### 4.4 外置格式/内存/首用延迟

- 小且高频的轮廓掩码可走 `optional-ui.pak`同类顺序容器或编译进主程序的小型压缩RGBA；只有能从主ELF删除的字节才算收益，不能一边移依赖一边把几MB新底图塞回主程序。
- 若走随卡资产：加入`build/assets.py` schema/manifest/version校验，缺失提供安全占位并记录；首次进入核心选择器/链路页读取延迟必须测，必要时首帧后低优先级预热当前机种，绝不能同步拖慢Fast-Resume游戏首帧。
- 注意当前`optional-ui.pak`已4.4MB；新底图若加入该包会增大后台一次读取，需单独预算或独立文件，避免重演“小图外置拖慢后台收尾”。

### 4.5 验收/停止条件

- 设备最终ELF中`resvg/usvg/tiny_skia/fontdue`相关符号全部消失（可用`cargo tree`/`nm`；`gl`等同样名字字样要精确匹配）。
- 主ELF实际减少≥0.4MiB才有继续价值；若新增外置底图读卡/解码使首次选择器或后台收尾回归，则不达标。
- 像素回归：现有golden及新增固定模板逐像素对比；mask边缘误差只允许现行黄金已有容差，不扩大。
- 完成时间最早也要在W1交付后；预计2～5人日只够原型和固定子集，若发现大量动态模板，升级为独立项目重新估算，不强行排期。

---

## 5. 工作包 W2：独立 `linkslot-host`（可选，产品决策，不是第二步默认）

### 5.1 何时才做

- W1已经把2.126MB字体外置/移出主ELF。
- 业务明确希望TV host成为可独立安装/更新的可选组件，或W1实测后仍迫切需要更多主程序代码缩减。
- 若仅为了开机，W1之后本项最多再减约0.3～1MiB代码（`slot_host`/`host_dock`可归属符号约0.32MiB加匿名泛型），风险/维护成本很可能不划算。**不要把本项宣传成主要开机加速。**

### 5.2 目标结构

```text
/mnt/sdcard/System/linkSlot/
  bin/linkslot          手持主程序：device_app + 开机/模拟器/会话 + 轻量linkdock探测/请求/恢复协调
  bin/linkslot-host     可选TV host：slot_host原生桌面、HDMI/音频/手柄/显示切换
  bin/linkslot-media    可选媒体helper（W3）
  assets/fonts/SlotHost-UI.ttf   宽字体（W1已外置）
```

### 5.3 需拆的依赖/代码

- 新workspace crate（例如`crates/linkslot-host`）产出`linkslot-host`，拥有当前`crates/slot/src/host_dock.rs`主体和`slot-host`依赖。`host_dock.rs`使用的`slot::Frontend`, `Session`, `EmuHandle`, `slot-gfx`, `slot-input`, `slot-power`继续从`slot` rlib复用。
- `crates/slot/Cargo.toml`中`slot-host`改optional，device主构建不启用。
- `crates/slot/src/frontend.rs`的`open_host_settings`及对`slot_host::ui::SettingsPage`的引用移入host专属feature/模块，或定义host crate注入回调。
- `crates/slot/src/linkdock.rs`保留在主程序的只应是探测/请求/恢复所需最小代码；当前引用的`slot_host::probe::evaluate`、`state::Paths`、`hw::sys::SystemDevice`须抽轻量crate或移入主程序自有硬件协调模块，不能为了编译继续拉入整个`slot-host`。
- `main.rs`设备的`--host`/`--host-restore`入口迁移到host bin；主程序遇到这些旧参数应给出明确迁移日志/退出码，launcher只调用新路径。

### 5.4 Launcher协议与失败恢复

当前`launch.sh`在子进程退出码`HOSTMODE_EXIT`后再次运行同一`$SLOT_BIN --host`（line171–200），且同二进制`--host-restore`清理残状态。改为：

```sh
HOST_BIN="$SYS/bin/linkslot-host"
run_host ... "$HOST_BIN" --host ...
if [ ! -x "$HOST_BIN" ]; then log "host package missing"; 清request; 回手持/提示 ;;
fi
```

- `run_slot`若封装固定`$SLOT_BIN`需参数化或新增`run_host_bin`，不要误调用手持程序。
- `--hold/testcard/--root/--json`参数、退出码含义、`/run/linkdock`请求文件格式保持兼容。
- 崩溃后恢复：优先由`linkslot-host --host-restore`清理；若host模块本身启动即崩/缺失，应在手持主程序保留一个不依赖宽字体的小型硬件恢复路径（或launcher调用独立轻量restore helper），确保恢复LCD/背光/音频/触控/显示模式。不可假设host总能自恢复。
- 缺失host helper时：清请求并回手持；UI/日志给可安装提示或保持原无host模式，不影响开机与游戏。

### 5.5 构建/版本/验收

- `dist.sh`新增host bin构建（仅用户明确构建时），strip后装`bin/linkslot-host`；主程序strip/预读仅`bin/linkslot`，绝不能把host加入`dd`。
- version.json+verify记录两者hash、GLIBC≤2.31、aarch64；两者必须同源版本/协议版本；升级不得新旧-manifest错配。
- 总磁盘占用会上升（共享的slot rlib/slot-gfx/std静态代码在两二进制重复）；主ELF减少不等于整包减少。
- 真机矩阵：掌机正常启动/FastResume无host进程、无HDMI切换、耗时同基线；TV进入host首页/详情/视频/BGM/游戏启动帧率；host内退出回手持、异常kill/SIGTERM/断电恢复、请求文件缺失、旧版本host不兼容；host首次加载比原同进程慢多少、是否需预读helper（但不得影响手持启动）。
- 若上述恢复/版本成本不能被产品需求抵消，停在W1，不做W2。

---

## 6. 工作包 W0：公共测量与构建护栏（随每个PR做）

### 6.1 静态产物报告（每个PR必须附）

- 未剥离/剥离文件字节、SHA-256；`readelf -SW`的`.text/.rodata/.data/.eh_frame/.gcc_except_table`。
- 用`nm -S --size-sort -C`归因目标crate；不能把旧artifact/其他分支构建当当前结果。
- `cargo tree -e features`确认主设备依赖移除目标库；反向字节扫描确认目标字体/素材未嵌入；动态符号表/NEEDED未意外变。
- strip前后运行行为一致性，aarch64/GLIBC≤2.31校验。

### 6.2 真机A/B（仅用户授权部署/构建后）

同一设备、同一卡、亮度/性能设置；每组3～5次，分开记录：

- 普通启动到书架（首选可见UI、首键响应）；
- FastResume直接进游戏：launcher预读start→done、`emu: ready`、`first game frame`、`launch first frame shown`、首次MENU；
- 首次使用冷路径：首次进host、首次打开视频预览、首次打开核心选择器、首次BGM/切歌、Web上传BGM验证；
- 退出/切换：host回手持、TV游戏进出、书架切换帧率、声音连续；
- 功耗/温度/RSS/缺页：确认移出的冷功能没有让主路径资源争用变差。

阈值建议（可写入PR验收，最终由用户确认）：

- 主ELF字节目标不达不合并对应phase；预读中位改善要超过测量噪声（如≥30ms或与减少字节×正常吞吐相符）。
- 首帧/首游戏帧/首键响应不得出现可重复劣化；噪声门槛参考现有研究100ms太宽，第二阶段小改动建议用3次中位回退>20～30ms即调查，>50ms直接回退。
- 冷功能首次使用单独预算，不得用“平均开机快了”掩盖体验回归。

### 6.3 推荐提交/PR粒度

1. **PR-W1**：feature/injection + external font packaging + tests + rollback。独立可交付，先拿最大收益。
2. **PR-W3a**：先只搬OpenH264视频helper与协议/回退，不改BGM；实测收益和首用延迟。
3. **PR-W3b**：BGM helper/probe，只有在W3a成功且预算满足后。
4. **PR-W4**：先只交模板盘点/离线生成与像素测试，不切换设备路径；确认收益后再删resvg依赖。
5. **PR-W2**：只有产品确认可选TV包后另立专项，不同时与W3/W4混做。

每个PR独立feature/回退，不把多个高风险拆分绑在一次发布里。

---

## 7. 风险、回滚与交付清单

| 风险 | 预防 | 回退 |
|---|---|---|
| host字体缺失/损坏导致TV黑屏 | 切硬件前预检，清晰日志，保留恢复协调 | 设备依赖重开embedded-font/旧包 |
| host用错窄字体导致动态标题缺字 | 外置宽字体原字节哈希不变，golden字形覆盖 | 同上，不替换窄字体 |
| helper启动慢/丢帧/爆音 | 视频先做、有界队列、预算与真机压力测试 | `media-inprocess`旧构建/缺失退回静态封面 |
| helper残留/版本错配 | 单实例、timeout kill/wait、版本握手、manifest校验 | 不启动/回退旧包，清临时进程 |
| SVG像素漂移/主题变体缺失 | 先盘点/逐像素golden，未登记变体fail visible | 保留resvg feature停止W4 |
| 主程序变快但首次冷功能变差 | 冷路径单列SLO、真实卡测首用 | 按phase单独撤回 |
| FAT LTO误开导致卡启动 | 保留`profile.device lto=false`说明与审核 | 立即回原profile/旧产物 |
| 整包总量/许可 | verify清单、NOTICE更新、总字节报告 | 不发布该PR |

**交接完成定义**：执行人应能在不重新做架构调研的情况下按W1→W3a→（W3b/W4/W2按门槛）实施；每个PR附静态前后差、真机日志、UX影响说明和可回滚开关。设计本身不是实施授权；需要用户明确确认范围后才能改代码，明确说“构建”后才能出包。
