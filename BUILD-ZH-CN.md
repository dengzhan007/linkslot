# 构建本修改版

本版已整合上游 Slot 1.9.0；主要改动为中文界面、Noto CJK 字库及四级 GLSL 渲染选项。

建议在 AArch64 Linux（glibc 2.31 或相近兼容环境）上构建。原版发布流程使用 ARM64 的 Rust bullseye 容器。

```sh
cargo +1.99.0 build --locked --profile device -p slot --no-default-features --features device
```

将 `target/device/slot` 复制到原 H700 运行包的 `System/slot`，添加 `card/System/shaders` 和新增许可证。已有模拟器核心可继续使用，无需重编译。字体与着色器都由 include_bytes/include_str 编译进程序。

本次交付实际使用 Windows Rust 1.99.0、AArch64 Rust 标准库、LLVM LLD 和 Debian bullseye ARM64 glibc 2.31 / GCC 10 sysroot 进行交叉编译，未改变运行包的动态库依赖要求。正式测试仍应在设备上完成。

新增着色器实现见 `crates/slot-gfx/src/four_pass.rs`。预设值固定在 PARAMETERS 常量中；默认缩放为中间级输入尺寸、末级显示区域尺寸，采样沿用 Slot 默认最近邻。`four-pass` 是持久化配置值。

界面文案以 `translations/` 目录下的结构化翻译表为准（编译期嵌入）。用户提供的包不含 BaseOS，因此不涉及底层系统页面和游戏 ROM 汉化。

`tools/qa` 是本次定向验证程序：直接使用 Slot 界面与渲染模块生成中文检查图，验证选项持久化、GLES2 四级渲染、图像方向及关闭后的状态恢复。Windows 上需要可用的 GNU Rust 链接工具链及 ANGLE 的 libEGL.dll / libGLESv2.dll，通过 SLOT_TEST_ANGLE 指向 DLL 目录，然后在 tools/qa 中执行 cargo run --release。ANGLE DLL 不随包分发。

原项目完整测试未在此 Windows 环境执行；部分旧测试以英文文案或原字体尺寸为期望，需要按中文界面维护。不要将本次定向验证表述为完整测试通过。

## R2

启动保护、字库裁剪和着色器按需初始化见 README-ZH-CN.md。产物包含 System/linkSlot/shell/launch.sh 等启动脚本，按 PaperPlane GAMES 卡根结构组装（无需旧版 System/slot.original 回退）。嵌入字体为 assets/SlotSimplifiedChinese.otf，原始完整字体不再参与构建。tools/qa 增加可选着色器故障注入验证，故障注入只在 test-support 功能下编译，不包含在掌机发行构建中。

## 一键构建 aarch64 Linux 产物（build/）

Linux 上一键生成 PaperPlane GAMES 分区（卡根）产物（Slot + linkSlot + 核心 + 卡上脚本 + 许可证）：

```sh
sh build/dist.sh h700
# 产物目录：artifacts/linkslot；同时打包到 artifacts/linkslot-v<版本>-h700.zip
# （开发分支为带 dev-NNN 小版本号的 zip）
```

- 在 aarch64 Linux 上可直接编译；在 x86_64 Linux / macOS / Windows 上默认用 Docker（`linux/arm64`）构建，需要 Docker 与 arm64 模拟。
- Windows 可用 `powershell -File build\dist.ps1`（封装 `build/dist.sh`）。
- 若需同时生成 linkSlot OS 可刷写镜像，使用 `paperplane/scripts/inject-official-image.sh` 或 PaperPlane 镜像构建流程（镜像命名 `linkslotOS-<机型>-<版本>.img.xz`）。
- 可选 `--no-cores` 只迭代 UI、`--out DIR` 指定产物目录等；完整选项见 `build/README.md`。`task dist:h700` 与 `task dist:host` 是对应的薄封装。

## 云同步引擎（LinkSave）

同步引擎已拆成独立仓库 **LinkSave**（旧 `crates/linkslot` 已删除），本仓库只负责打包与调用：

- 从源码构建（推荐）：`LINKSAVE_SRC=/path/LinkSave build/dist.sh h700`；脚本会以
  `--profile linkslot --features tls-rustls` 构建
  `target-brick/aarch64-unknown-linux-gnu/linkslot/linksave`。
- 用现成二进制：`LINKSAVE_BIN=/path/linksave build/dist.sh h700`。建议用 **LinkSave ≥ 0.0.9**：
  出包脚本会检查 `--profile` / `--data-dir`，并提示缺失的 `http-backend` /
  `state-format` / `s3-backend`。CI 与发布流程固定检出 LinkSave `v0.0.9`。
- **即时存档 lane**（0.0.6 起）：前端在卡内找到 `<核心>_libretro.so`、且引擎
  `version --json` 含 `state-format` 时，自动给 `sync` 加 `--core-build <核心指纹>`
  （核心 `.so` 的 SHA-256 前 12 位）走共享 lane；找不到核心或旧引擎则回退默认私有 lane。
  首次从 0.0.5 及更早的云端升级时，旧 `state/<核心>/` 会触发一次 `state-format` 冲突，
  需在掌机上选方向导入（或者用 `--resolve state=download` 手工跑一次）。
- **云端历史快照（0.0.9 起）**：普通 `sync` 在内容变化、要覆盖已有云端版本前，会先把
  旧 `meta.json` 和全部旧文件写到 `<unit>/.linksave-history.<时间戳>-<id>/`，逐文件上传、
  回读校验并写清单，确认完整后才提交新版本；强制覆盖仍写独立的 `.conflict.*` 备份。
  `protocol: 1`、`layout: 2`、`meta.json` schema 2 与现有配置不变，但**首次覆盖同一游戏时
  会多出上传/回读请求，云端也会多占一份完整旧版本**；直连 WebDAV/S3 不会自动清理历史快照，
  `keep_remote` 也不阻止写入。server 0.3.9 可在 Web“历史与恢复”里固定/清理服务端历史。
- **S3 兼容对象存储**（`kind = "s3"`）需要 **LinkSave ≥ 0.0.9**（`s3-backend` 特性）。
  引擎支持 AWS S3、Cloudflare R2、Backblaze B2、MinIO 等；配置字段与示例见 LinkSave
  的 `docs/CONFIG.md` §3.1。注意：**本版 linkSlot 的 Web 设置页、掌机同步选择器和插件
  云端目录尚未接入 S3**，S3 配置目前应使用 LinkSave 命令行写在主配置 `[[storage]]` 里，
  不要期待 linkSlot 的 Web 表单能编辑或展示它。
- **HTTP 服务器同步**（`kind = "http"`，自建 `linksave-server`）需要 **LinkSave ≥ 0.0.4**
  （`http-backend` 特性）。出包脚本会检查特性字符串：缺了只提示，不阻断（WebDAV 仍可用）。
  服务器程序来自 LinkSave 仓库 `server/`（`go build -o bin/linksave-server ./cmd/linksave-server`），
  发行包里也带 `linksave-server-v0.3.9-<平台>` 预编译二进制（x86_64 / aarch64）与飞牛
  `.fpk`。0.3.9 的服务端自带 Web 管理页（`http://主机:8788/`）、SQLite 索引
  （`-index`，默认在程序旁，可 `-index off` 关闭）和 `/v1` API；管理页支持 WebDAV / S3
  存储库、跨库同步、历史快照固定/清理/恢复、云端与本机冲突副本恢复、回收站恢复、
  完整性校验/审计、整库导出/导入。客户端 API 地址始终是 `http://主机:8788/v1`。
  **安全默认值（0.3.9 起）**：默认只监听 `127.0.0.1:8788`；绑定非回环地址（如
  `-listen 0.0.0.0:8788`）时必须配置认证（`-username`，密码建议走
  `LINKSAVE_SERVER_PASSWORD` 环境变量）或显式 `-allow-anonymous` /
  `LINKSAVE_SERVER_ALLOW_ANONYMOUS=true`，否则拒绝启动。0.3.2–0.3.8 的“默认监听
  `0.0.0.0`、未认证仅警告”已不适用；部署见 README 10.1.1。
- 主机侧自测（不需要设备）：
  ```sh
  cargo build --manifest-path /path/LinkSave/Cargo.toml --features tls-rustls
  /path/LinkSave/target/release/linksave version --json   # 需要 protocol 1 + profile + data-dir + http-backend + s3-backend + state-format

  # 真实引擎 + 真实 HTTP 服务端的冒烟（Windows / Linux 都可）
  LINKSAVE_BIN=/path/LinkSave/target/release/linksave \
  LINKSAVE_SERVER_BIN=/path/linksave-server \
    cargo test -p slot --test web_endpoints -- --test-threads=1
  ```
  推荐配套 LinkSave CLI `v0.0.9` 与 `linksave-server 0.3.9`；设置 `LINKSAVE_SERVER_BIN`
  时会额外跑「LinkSave 服务器」的配置/切换/测速、真实推拉往返，以及（0.0.6+）共享 lane
  的端到端测试。
- 产物检查：
  ```sh
  file …/linksave                                        # 必须是 aarch64
  readelf -V …/linksave | grep GLIBC | sort -u           # 需要 ≤ 2.41（PaperPlane Debian 13）
  ```
- 部署文件：`System/linkSlot/bin/linksave`（动态链接 AArch64 二进制）+ `System/linkSlot/shell/linkslot.sh`
  （`/bin/sh` 包装，经 `/lib/ld-linux-aarch64.so.1` 启动，FAT32 无可执行位也适用）+
  `System/linkSlot/shell/linkslot-net.sh`（按需连接家用 Wi-Fi）。`sh build/dist.sh h700`（或
  `task dist:h700`）组装的产物已包含这三个文件。
- 配置：`linkSlot/Config/config.toml`，可用 `linkslot.sh config init` 生成模板。卡上每次调用都要带
  `--profile linkslot --data-dir linkSlot`（前端与 `linksave_ext` 会自动加）：LinkSave 0.0.3
  的默认值是中性的 `generic` 布局与 `<卡根>/linksave` 私有目录，漏掉等于换了一张新卡。
  密码建议用环境变量 `LINKSAVE_WEBDAV_PASSWORD`（旧名 `LINKSLOT_WEBDAV_PASSWORD` 仍兼容）。
- 手持端行为：主界面选中卡带后长按 **Y 约 1.5 秒**触发 `linksave sync`；冲突时 UI 直接做
  “覆盖云端/覆盖本地”方向选择并自动备份被覆盖方。`push` / `pull` / `status` 保留给 PC/调试使用。
  引擎 0.0.9 起，普通上传覆盖云端旧版本前会先写已校验的历史快照；长按 Y 的同步耗时和
  云端占用可能上升（尚未做 H700 真机实测，以实际网络与存档大小为准）。
- 注意：本仓库原有的 Windows 构建链（Rust + LLD + bullseye sysroot）**没有交叉 C 编译器**，
  直接编 `--features tls-rustls` 会卡在 ring；需要先按上面任一方式准备工具链。主机默认构建
  不支持 HTTPS，`url` 为 https 时会给出配置错误。
- 同步引擎的这次口径变更（`--profile`/`--data-dir`、云端 `app` 迁移、`net` 命令替换）见本次
  改造清单（`doc/` 下的本地规划文档）与 CHANGELOG。
