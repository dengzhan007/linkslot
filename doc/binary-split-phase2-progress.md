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
