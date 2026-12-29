# linkSlot on PaperPlane

PaperPlane 底座接入配置。设计见 [`doc/paperplane-port-design.md`](../doc/paperplane-port-design.md)。

## 组成

| 路径 | 作用 |
|---|---|
| `frontend/frontend.json` | PaperPlane frontend 描述（`name=linkslot`，overlay，GAMES 目录骨架） |
| `frontend/overlay/frontend/linkslot/start.sh` | rootfs 里唯一的文件：挂载 GAMES、导出环境、exec 卡上的 `System/linkSlot/shell/launch.sh` |
| `scripts/frontend.sh` | PaperPlane 前端仓库入口（`build quick\|full\|none`、`verify FOLDER`、`check IMAGE ROOTFS`） |
| `tests/check_frontend.py` | 校验前端目录；给了 PaperPlane checkout 时直接跑它的 `load_frontend` / `check_game_dirs` |

应用本体仍在 GAMES 卡上（`System/linkSlot/**`、`Games/**`、`linkSlot/**`），首期不搬进只读 rootfs。
前端包 zip 覆盖升级与完整系统自签 A/B OTA 见下文「自签 A/B 系统升级（linkSlot OS OTA）」。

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

## 自签 A/B 系统升级（linkSlot OS OTA）

方案 1（用户已批准设计）：**首次刷机必须重刷一次带自签基线的完整镜像**，之后用户直接在网页上传升级包，
再到掌机菜单用实体按键确认即可完成系统底层 + 前端一起升级（A/B 双分区切换，断电不砖，失败自动回退）。

### 双产物与信任模型

传入 `SLOT_OS_SIGN_KEY` 后，`scripts/inject-official-image.sh` 在一次注入里产出同源的：

- 完整可刷写镜像：`linkslotOS-<机型>-<版本>.img.xz` + `.img.xz.sha256`
- 系统升级包：`linkslotOS-<机型>-<版本>-update.zip` + `.sha256`（同时 `--export-l1` 导出内部 L1 文件
  `paperplane-<机型>-<版本>.update`，仅供排查/工具链使用，用户上传的是 `-update.zip`）

签名与密钥约定：

- 使用 vendored 的上游 `paperplane/vendor/ppupdate/make_update.py`（Ed25519 签名 + zstd 22 压缩；
  Python 侧经 `scripts/zstd_compat.py` 用 ctypes 调用系统 `libzstd.so.1`，无需编译扩展模块）。
  **私钥只是 64 个十六进制字符的种子文件**，放在仓库外的目录（如开发机 `D:\keys\linkslot-os\` 或容器 `/keys/`），
  绝不提交进 git、绝不写入镜像或 GAMES 卡；写入镜像 `/etc/paperplane-update-keys` 的只有公钥 hex 和名称。
- **密钥角色隔离**：`development` key 只能签 `0.0.x` 开发测试版本，`release` key 只能签 `>=0.1.0` 正式版本
  （`make_update.check_role` 强校验，不匹配直接中止构建）。正式与开发密钥分离、各自独立 `update-keys.release.json`
  与 `update-keys.dev.json`。
- **替换官方信任根**：签名模式下 `/etc/paperplane-update-keys` **只写我方签名公钥**（外加可选
  `SLOT_OS_EXTRA_TRUST_PUBKEY`），不再保留 PaperPlane 官方公钥——PaperPlane 官方 `.update` 包在设备上
  `ppupdate install` 会因公钥不受信直接报 `error invalid` 拒绝。同时写入 `/etc/linkslot-os-release`
  （`OS=linkslot`、`VERSION`、`SEQUENCE`、`DEVICE`、`FRONTEND_PROTOCOL`、`MIN_APP`）作为自签基线身份标记，
  `/etc/paperplane-release` 的 `VERSION`/`SEQUENCE` 同步为该 OS 版本。
- **未传 `SLOT_OS_SIGN_KEY` 时 fail-closed**：`/etc/paperplane-update-keys` 写空文件、不写
  `/etc/linkslot-os-release`、不产出 `-update.zip`（打印 WARNING），该镜像不具备 OTA 基线能力，也不会被
  Web「系统更新」误判为可 OTA 设备。
- `version.json`（L2）写入 `os_min`（取 `app.os_min`）及可选 `os_max`。

### 出包参数（环境变量）

| 变量 | 默认 | 含义 |
|---|---|---|
| `SLOT_OS_SIGN_KEY` | 空（不签） | 64-hex Ed25519 私钥种子文件路径；设置后要求存在且公钥出现在 `SLOT_OS_KEYS_JSON` 中 |
| `SLOT_OS_KEYS_JSON` | 私钥同目录 `update-keys.json` 或按文件名推 `update-keys.dev.json` / `update-keys.release.json` | `[{ "name", "role", "public" }]` 列表，用于校验 key 角色与公钥名 |
| `SLOT_OS_VERSION_OVERRIDE` | `Cargo.toml` 的 `version` | 覆盖本次 OS 版本（开发自测常用 `0.0.1`、`0.0.2`，注意 `0.0.x` 必须配 `development` key） |
| `SLOT_OS_MIN_BASELINE` | `1.5.2` | 外层 `min_baseline`：**最低允许 OTA 的当前基线 OS 版本**。低于它的当前系统上传暂存直接返回 400（旧暂存包保持不变）。同时默认作为 `app.os_min` |
| `SLOT_OS_APP_OS_MIN` | `SLOT_OS_MIN_BASELINE` | 新前端/L2 兼容运行的最低 OS 版本（必须 `<=` 包版本，同时写入 L2 `version.json` 的 `os_min` 和 rootfs `MIN_APP`）。若当前 OS 低于 `app.os_min`，允许上传暂存但返回 `compatible=false` 和 `compat_error` 原因；掌机进 `Blocked` 不显示开始按钮，`apply` 也会拒绝执行 |
| `SLOT_OS_APP_OS_MAX` | 空 | 可选 `os_max`（当前 OS 高于它时不兼容） |
| `SLOT_OS_EXTRA_TRUST_PUBKEY` | 空 | 额外追加进 `/etc/paperplane-update-keys` 的 64-hex 公钥（空格分隔），用于开发期同时信任 dev key 等场景 |
| `SLOT_OS_FILE_TAG` | 空 | 开发包外层文件名标签（格式 `X.Y.Z-dev-NNN`，如 `1.5.2-dev-001`）；详见下一节「开发自测包命名规则」。正式包不要设置 |

### 开发自测包命名规则（`dev-NNN` 标签，项目固定约定）

**开发自测包统一用 `linkslotOS-<机型>-<目标版本>-dev-<NNN>` 作为外层文件名**（例如
`linkslotOS-rg34xx-1.5.2-dev-001.img.xz`、`linkslotOS-rg34xx-1.5.2-dev-001-update.zip`），
下一包递增为 `-dev-002`、`-dev-003`…… 这条规则把「人看的文件名标签」和「机器校验的内部版本号」分开：

1. **外层文件名带 `-dev-NNN`**：完整镜像叫 `linkslotOS-<机型>-<目标版本>-dev-<NNN>.img.xz`（含同名 `.sha256`），
   升级包叫 `linkslotOS-<机型>-<目标版本>-dev-<NNN>-update.zip`（含同名 `.sha256`）。这里的 `<目标版本>`
   表示这批开发包基于/面向的目标版本（如 `1.5.2`），不表示 Cargo 版本号已升级。
2. **内部 `VERSION` 必须是严格纯数字 `X.Y.Z`**：PaperPlane 打包器 `make_update.py`、设备端 `ppupdate`
   和前端 `version_sequence` 都只接受三段纯数字（每段 `0–999`、无前导零），**带 `-dev-` 后缀的内部版本号一律会被拒**。
   - `SLOT_OS_FILE_TAG` 与内部版本 **1 对 1 绑定**：`dev-NNN` ↔ 内部 `VERSION = 0.0.N`（如 `dev-001` ↔ `0.0.1`、
     `dev-002` ↔ `0.0.2`、…、`dev-999` ↔ `0.0.999`）。
   - 设置 `SLOT_OS_FILE_TAG` 后脚本自动把内部 `OS_VERSION` 设为对应的 `0.0.N`（无需手填
     `SLOT_OS_VERSION_OVERRIDE`；若显式填了不一致的值会直接报错拒绝）。
   - rootfs `/etc/paperplane-release`、外层清单 `version`/`sequence`、L2 `version.json` 的 `version`、zip 内 L1 文件名
     全部使用内部 `0.0.N`；`BUILD_ID`（`/etc/paperplane-build-id`）写成 `linkslot-<FILE_TAG>-<commit>`（如
     `linkslot-1.5.2-dev-001-16e80b3`），方便在系统内查到对应的开发编号。
3. **必须用开发私钥 `linkslot-dev-1.key` 签**：内部 `0.0.N` 属于开发版本，`make_update.check_role` 只允许
   `development` 角色的 key 签名，镜像 `/etc/paperplane-update-keys` 只写 dev 公钥。正式私钥与 dev 私钥完全隔离。
4. **刷一次 `dev-001` 基线，后续连续 OTA 不重刷**：`dev-001`（内部 `0.0.1`）用读卡器整刷一次作为基线；之后每次改代码
   递增 `NNN`（`dev-002` → 内部 `0.0.2`，`dev-003` → 内部 `0.0.3`…），把对应的 `-update.zip` 传到 Web
   「设置 → 维护 → 上传系统更新」，再到掌机「M → 系统 → 维护与更新 → 安装更新」确认即可，**不需要重新整刷**。
   序号上限 `dev-999`（`0.0.N` 最大 999，序号 999 仍远小于正式版 `1.5.2` 的序号 1005002，绝不污染正式版本序列）。
5. **不要手动改名而不改 `.sha256`**：`.sha256` 文件内容里包含文件名（`<hash>  <filename>`）。统一用
   `SLOT_OS_FILE_TAG` 生成（`OUT` 参数也传带 tag 的同名路径），脚本会自动写出匹配的 `.sha256`；若手动重命名文件，
   必须同步重新生成 `.sha256`。
6. **正式包不受此规则影响**：正式版仍命名为 `linkslotOS-<机型>-<版本>.img.xz` 与 `linkslotOS-<机型>-<版本>-update.zip`
   （如 `linkslotOS-rg34xx-1.5.2.img.xz`），不设置 `SLOT_OS_FILE_TAG`，使用 `linkslot-release-1.key` 签名。

开发自测包出包示例（以 `1.5.2-dev-001` 基线和 `1.5.2-dev-002` 升级包为例）：

```sh
# 第 1 个开发包：dev-001（内部自动为 0.0.1）——整刷基线
SLOT_OS_SIGN_KEY=/keys/linkslot-dev-1.key \
SLOT_OS_KEYS_JSON=/keys/update-keys.dev.json \
SLOT_OS_FILE_TAG=1.5.2-dev-001 \
SLOT_OS_MIN_BASELINE=0.0.1 \
SLOT_OS_APP_OS_MIN=0.0.1 \
SLOT_GIT_HASH=$(git rev-parse --short HEAD) SLOT_GIT_DIRTY=0 SLOT_BUILD_DATE=$(date +%F) \
sh /src/paperplane/scripts/inject-official-image.sh \
    /src/target/pp-img/paperplane-rg34xx-0.1.0.img.xz \
    /out/dev-001/linkslotOS-rg34xx-1.5.2-dev-001.img.xz \
    /src/paperplane/frontend/overlay/frontend/linkslot/start.sh \
    /src/artifacts/dist-linkslot \
    /src/artifacts/dist-linkslot/System/linkSlot/bin/slot-quickboot

# 第 2 个开发包：dev-002（内部自动为 0.0.2）——只需把它的 -update.zip 上传到 dev-001 机器做 OTA
SLOT_OS_SIGN_KEY=/keys/linkslot-dev-1.key \
SLOT_OS_KEYS_JSON=/keys/update-keys.dev.json \
SLOT_OS_FILE_TAG=1.5.2-dev-002 \
SLOT_OS_MIN_BASELINE=0.0.1 \
SLOT_OS_APP_OS_MIN=0.0.1 \
SLOT_GIT_HASH=$(git rev-parse --short HEAD) SLOT_GIT_DIRTY=0 SLOT_BUILD_DATE=$(date +%F) \
sh /src/paperplane/scripts/inject-official-image.sh \
    /src/target/pp-img/paperplane-rg34xx-0.1.0.img.xz \
    /out/dev-002/linkslotOS-rg34xx-1.5.2-dev-002.img.xz \
    /src/paperplane/frontend/overlay/frontend/linkslot/start.sh \
    /src/artifacts/dist-linkslot \
    /src/artifacts/dist-linkslot/System/linkSlot/bin/slot-quickboot
```

> 注意：若改了前端代码（L2 `System/linkSlot/**` 有变化），重新出包前应先用新代码重新编译 arm64 payload
> （`build/dist.sh`），否则不同 `dev-NNN` 只是内部 OS 版本号递增、前端内容相同，验不出前端改动的升级效果。

### 正式 1.5.2 出包示例（Linux/容器内）

```sh
# 在带 e2fsprogs / dosfstools / mtools / xz / python3 / zstd 的构建容器内运行；
# 第 1 个参数必须是官方底包 .img.xz（脚本内部会 xz -dk 解压）。
# 每次 zstd 22 压缩 512 MiB rootfs 约 2–4 分钟、峰值 RSS 约 1.6 GB，属正常耗时。
SLOT_OS_SIGN_KEY=/keys/linkslot-release-1.key \
SLOT_OS_KEYS_JSON=/keys/update-keys.release.json \
SLOT_OS_MIN_BASELINE=1.5.2 \
sh /src/paperplane/scripts/inject-official-image.sh \
    /src/target/pp-img/paperplane-rg34xx-0.1.0.img.xz \
    /out/linkslotOS-rg34xx-1.5.2.img.xz \
    /src/paperplane/frontend/overlay/frontend/linkslot/start.sh \
    /src/artifacts/dist-linkslot \
    /src/artifacts/dist-linkslot/System/linkSlot/bin/slot-quickboot
```

参数 4 `PAYLOAD_DIR` 必须已按目标版本编好 arm64 前端二进制并含 `System/linkSlot/bin/{linkslot,linkslot-web,linksave,linksave_ext,slot-quickboot}`
及 `linkSlot/version.json`（`slot-quickboot` 与参数 5 必须逐字节一致）。脚本会先跑上游 `make_update.verify`
校验 `.update` 签名与压缩流，再核对升级包里的 L1 `system_sha256` 与最终输出镜像 `SYSTEM-A` 原始字节哈希同源，
并生成同名 `.sha256`。

### 用户升级流程与安全边界

1. **Web 上传**：掌机连 Wi-Fi 后，浏览器打开 linkSlot Web → **设置 → 维护 → 上传系统更新**，选择
   `linkslotOS-<机型>-<版本>-update.zip`（上限 1024 MiB，流式暂存到 GAMES）。
   - 含 `linkslot-os-update.json` 的 zip 识别为 `kind="os"`（L1+L2 完整升级）；不含它的普通 zip 仍是旧 `kind="app"`
     前端包流程（行为不变）。
   - 上传接口 `/api/upgrade` 只做校验和暂存；`/api/upgrade/apply` 不存在（404）。
     旧接口 `/api/system-update/check`、`download`、`install` 全部硬 **409**（`system_update_web_disabled`），
     不会联网下载 PaperPlane 官方包，也不会从网页直接调用 `ppupdate`。
   - `applying` / `rebooting` 期间重复上传返回 **409**；低版本、`min_baseline` 不满足、错设备/芯片、坏签名包返回
     **400** 且不会覆盖之前已暂存好的包。
2. **掌机确认**：掌机模式书架按 **M → 系统 → 维护与更新 → 安装更新**（不是主机模式菜单，也不是游戏内菜单）：
   - 显示 `当前 OS → 目标 OS` 确认页；不满足 `os_min`/`os_max`/基线版本条件的包显示 `Blocked` 原因且不显示开始按钮。
   - 按 A 前做电源硬门槛：电量 `<30%` 且未接充电器（非 `Charging`/`Full`）时弹「电量不足」，接电后按 A 直接开始。
   - `Applying` 期间所有按键忽略，按 `stage_step`（`app`/`system`/`finalize`）与 `progress` 刷新阶段文字和百分比；
     Web 页面同步每 1.5s 轮询显示进度。
3. **脚本执行与断电安全（`os_upgrade.rs` 的 `os_apply.sh`）**：
   - 阶段 0–1（L2，`stage_step="app"`，progress 0→39）：把现有 `System/linkSlot` 和 `linkSlot/version.json` 备份到
     `linkSlot/Config/upgrade/backup-os/`；L2 已是目标版本时幂等跳过，否则把 `System/linkSlot` 目录整体换入并用
     `/lib/ld-linux-aarch64.so.1` 运行 `linksave version` 自检，最后原子替换 `version.json`。L2 任一步失败自动从备份
     恢复并写 `state=failed, stage_step="app"`，**系统分区和启动记录完全未动**。
   - 阶段 2（L1，`stage_step="system"`，progress 40→98）：把 `.update` 移入 `GAMES/Update/`，后台调真
     `/usr/sbin/ppupdate install` 并解析行协议（`progress N` / `ready` / `error <code>`）。
     `ppupdate` 先验签、核对设备/芯片/`card.txt` 布局与版本严格大于当前 `SEQUENCE`，再用 `O_DIRECT` 写空闲系统槽、
     分段 `syncfs`、整槽回读 sha256、写目标槽 ext4 label，**直到最后一步才调用 `ppbootctl trial` 写启动记录**
     （上游 `TRIAL_TRIES=1`）。在此之前任何断电、`SIGKILL` 或写失败，启动记录仍指向当前运行槽（`good=2 trial=0`），
     重新上电照旧进原系统；脚本会把 `.update` 放回 `os-stage`、恢复 L2 备份并写 `state=failed`，下次按 A 免重传重试。
   - 阶段 3（`rebooting`）：只有 `ppupdate` 退出码 0 且 stdout 含 `ready` 才写 `state=rebooting` 退出 0。
     **脚本从不执行重启**；前端 `poll_upgrade` 读到 `rebooting` 后走既有 `self.restarting = true` 干净关机重启流程
     （熄背光/指示灯、停 Wi-Fi、释放日志等）。
4. **重启转正与回退核对**：
   - PaperPlane 自带 `boot.sh` 在菜单画出首帧（`/run/paperplane/menu_first_draw`）后执行 `ppbootctl boot` 把 trial
     标记为 good，成功后执行 `ppupdate done` 删除 `GAMES/Update/` 里 `SEQUENCE` 等于当前系统的 `.update` 文件。
   - 前端进入书架空闲后调用 `os_upgrade::reconcile` 读取**真实 rootfs**（`/etc/paperplane-release` 的 `VERSION` 与
     `SEQUENCE`）与 `status.target`/`target_os_sequence` 比对（不用 GAMES 上的 `PROJECT_VERSION` 判断）：
     - 一致 → 清理暂存目录，写 `state=done`、`notice_pending=true`；
     - 不一致（U-Boot trial 失败自动退回原槽、或 `trial` 提交前掉电导致未进新槽）→ 从 `backup-os` 恢复旧
       `System/linkSlot` 和 `version.json`，写 `state=rolled_back`、`notice_pending=true`。
   - 书架空闲（启动满 4 秒、无其它弹窗）检测到 `notice_pending` 时弹一次性「系统更新完成」或「系统已回退」提示，
     展示前调用 `mark_notice_shown` 清除 `notice_pending`，不会每次开机反复弹；Web 状态页同步显示 `done`/`rolled_back` 结果。

### 已完成的自动化验证

- `slot-card-ops` Linux x64 全量 lib 测试（含真实 `/bin/sh` 执行 `os_apply.sh` 成功、L2 失败回滚、L1 失败回滚与
  `reconcile` 用例）。
- Windows Web 全量 lib 测试（OS 包暂存、跨级 `compatible=false`、坏包 400 不覆盖旧暂存、`applying` 上传 409、
  L2 分流、旧 `system-update` 三接口硬 409 不拉起 `ppupdate`）、`slot-i18n` parity 测试与 `assets` 动态/静态 key 测试、
  掌机 `app.rs` 升级状态机单测。
- 打包冒烟：`0.0.1` 基线、`0.0.2` 目标、`0.0.3` 无签名三组真实注入，校验 `make_update.verify`、升级包 P2 sha256
  与最终镜像 P2 sha256 完全一致，以及未传 key 时 fail-closed 不出升级 zip。
- arm64 QEMU chroot 真机二进制沙箱（用自签基线 rootfs 里的真 `/usr/sbin/ppupdate` 与 `/usr/sbin/ppbootctl`，写稀疏
  合成整盘文件）验证了：`check`/`install` 成功输出 `ready` 且写入备用槽内容与目标镜像 P2 逐字节一致（仅 label 改为
  `SYSTEM-B`）、`good=2 trial=4`、`done` 只删对应 `SEQUENCE` 包并输出 `removed 1`、写盘 3% 时 `kill -9` 断电后
  启动记录不变且不删包、重试成功；dev 包在只信 release key 设备上拒装（0 字节改动）、伪造签名拒装、同版本 `error none`
  拒装、错 `DEVICE`/`CHIP` 报 `error device`、目标分区已挂载拒装、已有 `trial` 拒绝重复安装、截断与位翻转包拒装且
  `trial` 保持 0；以及真 `os_apply.sh` 端到端 L2+L1 成功与 L1 签名损坏自动回滚 L2。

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
- **蓝牙**：`slot-bt.sh` 通过 `slot-paperplane.sh` 调 `ppbt` 开关/等待状态，控制走 ppbt 的私有系统总线
  （`DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket`）。PaperPlane rootfs 只带 `bluetoothd` /
  `bluealsad`（由 `ppbt-agent` 驱动），**不带 `bluetoothctl`**；卡上随附同版本 `bluez 5.82-1.1` 的 Debian arm64
  `bluetoothctl`（`paperplane/bluez/`，构建时复制到 `System/linkSlot/bluez/bin/bluetoothctl`，不改 rootfs；rootfs 自带的
  `/usr/bin/bluetoothctl` 仍优先，见 `bluez/NOTICE.md`），其依赖的 libglib/libdbus/libreadline/glibc 均在 rootfs 内。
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
