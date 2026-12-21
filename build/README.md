# 构建（唯一的构建说明）

本目录是 linkSlot 的**唯一构建入口**。旧的 `build/aarch64-linux.sh` 保留一个版本，
`build/dist.sh --legacy` 会转发过去；文档与 CI 只使用 `build/dist.sh`。

```
build/
├─ dist.sh           # 唯一出包实现：h700 整包 / host 桌面构建
├─ dist.ps1          # Windows 入口（探测 sh 或 WSL 后转发）
├─ verify.sh         # 产物校验（结构 / 架构 / GLIBC / 版本 / 许可证）
├─ package.py        # 可复现 zip 打包
├─ fetch-cores.sh    # 按 manifest/cores.toml 取/编 6 个核心
├─ clean-build.sh    # 用 git archive 导出干净树后完整出包（等价 fresh clone）
├─ modpack.py        # 把 mods/<id>/ 打成可分发的 mod ZIP（顶层 mods/<id>/）
├─ pack_lsp.py       # 把可选核心/平台打成 .lsp 扩展包（Web 关于页上传安装）
│                     # 成就包用独立工具 linkslot_tool（linkslot-ra）生成，随整合包导入导出
├─ dev_build_no.sh    # DEV 分支构建号（dist/dev-build.txt；同版本内递增，换版本重置）
├─ manifest.py       # 读取 manifest/cores.toml（无第三方依赖）
├─ skeleton.txt      # 卡目录骨架（由 gen-skeleton.py 从 root.rs DIRS 生成）
├─ container/        # 构建镜像 Dockerfile
└─ README.md
```

## 前置条件

| 构建主机 | 要求 |
|---|---|
| aarch64 Linux（推荐） | Rust 1.96（`rust-toolchain.toml` 自动拉取）、git、curl、cmake、make、g++、python3、file、zip、binutils；**glibc ≤ 2.31**（高于 2.31 会自动改走容器） |
| Windows / macOS / x86_64 Linux | Docker Desktop 或 Docker Engine，支持 `linux/arm64`（x86_64 需 QEMU binfmt） |
| 磁盘 | ≥ 40 GB 空闲（构建缓存 + 核心源码） |

Windows 推荐流程：

```powershell
# 1. 确认 Docker 可用且能跑 arm64 容器
docker run --rm --platform linux/arm64 alpine uname -m     # 应输出 aarch64

# 2. 出包（自动在容器里构建）
powershell -ExecutionPolicy Bypass -File build\dist.ps1

# 3. 校验（发布门槛）
powershell -ExecutionPolicy Bypass -File build\dist.ps1 --help
```

## 用法

```sh
# 生成 SD 卡整包 → artifacts/linkslot/
sh build/dist.sh h700

# 发布用：出包时直接跑发布门槛（许可证 / 对应源码 / GLIBC）
sh build/dist.sh h700 --release

# 只组装、不打包
sh build/dist.sh h700 --no-package

# 复用已构建的核心（调试 UI 用，不能作为发布包）
sh build/dist.sh h700 --no-cores

# 只出桌面版（不碰核心、不出卡包）
sh build/dist.sh host

# 干净树验证：导出 HEAD → 构建 → 校验（不依赖工作区未跟踪文件）
sh build/clean-build.sh

# 打包全部 mod（输出 dist/mods/linkslot-mod-<id>-v<version>.zip + SHA256SUMS）
python3 build/modpack.py

# 打包 LSP 扩展包（例如 SFC 的 supafaust 核心）
python3 build/pack_lsp.py \
  --meta packs/supafaust/pack.json \
  --payload System/linkSlot/cores/supafaust/supafaust_libretro.so=vendor/supafaust_libretro.so \
  --out dist/packs/linkslot-pack-supafaust-v1.0.0.lsp --bundle

# 街机平台包：核心 + DAT + 联机白名单 + 中文名表 + BIOS/依赖（BIOS/*.zip 与 BIOS/fbneo/** → BIOS/fbneo/）
# 注意：FBNeo 核心必须用上游 commit + build/fbneo-pgm-ncyclesdone-scan.patch 重编，
# 否则 PGM 家族（kov / kov2 / kovsh / olds / theglad …）联机接管存档后必然脱步。
python3 build/pack_lsp.py \
  --meta packs/arcade-neogeo/pack.json \
  --payload System/linkSlot/cores/fbneo/fbneo_libretro.so=dist/cores/fbneo_libretro.so \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade.dat.json=dist/platforms/arcade.dat.json \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/neogeo.dat.json=dist/platforms/neogeo.dat.json \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade-link.json=packs/arcade-neogeo/arcade-link.json \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade-titles.zh-CN.json=packs/arcade-neogeo/arcade-titles.zh-CN.json \
  --bios-dir "<BIOS 目录>" \
  --out dist/packs/linkslot-pack-arcade-neogeo-v1.1.0.lsp
# 发布时可固定时间戳，保证同样输入得到同样的 ZIP：
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct) python3 build/modpack.py --bundle

# 校验产物（--release 为发布门槛）
sh build/verify.sh artifacts/linkslot --release

# 打 zip（可复现：同一输入两次 SHA256 一致）
python3 build/package.py --dir artifacts/linkslot --out artifacts/linkslot-v1.0.0-h700.zip
```

包名按当前 git 分支自动决定：

- **DEV 分支**：不升语义版本，出 `artifacts/linkslot-v<Cargo.toml 版本>-dev-<NNN>-h700.zip`，例如 `linkslot-v1.2.14-dev-001-h700.zip`。NNN 存在 `dist/dev-build.txt`（格式 `<版本> <构建号>`），同一基础版本内递增 001、002…，基础版本一变就重置为 001。
- **test 分支**：发布版本由 test 分支构建（patch +1），出 `linkslot-v<版本>-h700.zip`。
- 其它分支/游离 HEAD：仍出 `linkslot-v<版本>-h700.zip`。
- DEV 包的 `linkSlot/version.json` 会多一个 `"dev": "dev-001"` 字段（正式包没有），便于在卡上核对是哪个 DEV 构建。

## 产物

```
artifacts/linkslot/
├─ Games/ Saves/ States/ Labels/ Guides/ Info/ Cheats/ Bootlogos/ Overlay/
│  Wallpapers/ Music/ BIOS/            # 公共区（跨前端共享）
├─ linkSlot/                           # 本前端私有
│  ├─ Config/（前端设置与状态；见其中的 README.txt）
│  ├─ Fronts/  Metadata/  mods/
│  ├─ Logs/
│  └─ version.json       # 版本、commit、upstream、逐文件 sha256
├─ System/
│  ├─ launch_frontend.sh    # BaseOS 入口（唯一留在 System 根的文件）
│  └─ linkSlot/
│     ├─ bin/
│     │  ├─ linkslot        # 前端主程序（aarch64）
│     │  ├─ linksave        # 云同步引擎（LinkSave）
│     │  ├─ linksave_ext    # 扩展（mods / 成就 / 时长）
│     │  └─ fsck.exfat
│     ├─ shell/             # 全部 .sh（launch.sh、linkslot.sh、slot-wifi.sh…）
│     ├─ cores/<核心>/      # 每个核心一个目录（mgba、gpsp、snes9x…）
│     ├─ assets/            # bezels、carts、bootlogo.bmp
│     └─ licenses/          # 许可证、补丁、GPL 核心对应源码
└─ README-ZH-CN.md
```

## 核心与合规

- 核心清单一律以 `manifest/cores.toml` 为准；
- `kind = "build"`：用 `cores/<id>/build.sh` 现场编译（源码/补丁随仓库）；
- `kind = "vendor"`：从 `vendor/<dylib>` 取预编译产物并校验 sha256；缺失时回退
  `card/System/<dylib>`（仅开发机，不入库）；
- FBNeo 是 `vendor` 核心，但源码带本地补丁 `build/fbneo-pgm-ncyclesdone-scan.patch`：
  给 `pgmScan()` 补扫每帧 CPU 周期余量 `nCyclesDone[3]`。重编核心时必须先打补丁，
  否则 PGM 家族（kov / kov2 / kovsh / olds / theglad / dmnfrnt …）联机接管存档后
  立刻脱步；补丁后的联机白名单随街机平台包 `packs/arcade-neogeo/arcade-link.json`
  一起下发。
- 街机联机白名单**只存在于平台包里**（app 没有内置表）：旧平台包 + 新 app 会没有
  联机入口，装上新包后恢复。改名单 = 改 `arcade-link.json` + 重打平台包，
  不用发 app 版本。
- 白名单条目的 `sha256`（整 ROM 文件摘要，用于发起联机时校验）用
  `python3 build/arcade_link_hashes.py --rom-dir <ROM 包根目录>` 生成，默认写回
  `packs/arcade-neogeo/arcade-link.json`。
- **发布门槛**：`verify.sh --release` 会拒绝缺许可证、缺对应源码、GLIBC > 2.31 的核心。
  `supafaust` 标记为 `optional = true`：**不随发布包分发**（许可证未知、要求 GLIBC 2.34），
  因此不会阻断发布；需要 SFC 的用户自行把核心放进 `System/linkSlot/cores/supafaust/`。

## 常见问题

| 现象 | 处理 |
|---|---|
| `exec format error` | `docker run --privileged --rm tonistiigi/binfmt --install arm64` |
| Docker Hub 不可达 | `DOCKER_IMAGE=<镜像站>/library/rust:1.96-bullseye sh build/dist.sh h700` |
| 宿主 glibc 太新 | 脚本自动改走容器，无需手动处理 |
| 核心缺失 | 把 `.so` 放进 `vendor/`，或修正 `manifest/cores.toml` |
| 产物结构不对 | `sh build/verify.sh <目录>` 会逐项列出缺什么 |
