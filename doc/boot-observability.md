# 开机耗时观测与日志采集

本文说明为后续开机优化准备的诊断字段、BaseOS 证据随包导出的范围，以及采集可比样本的方法。
旧日志包（例如 2026-12-24 12:42 的 `rg34xx_20261224124245_log.zip`）不包含这些新增字段。

## 1. linkSlot 侧新增内容

### 启动器诊断

`slot-startup-r2.log` 的环境段新增：

- `boot_id=...`：内核每次启动生成的 UUID，同时出现在 `slot.log` 和 BaseOS 运行数据里，用来把同一次启动的多个日志对齐，不依赖墙上时钟。
- `/etc/baseos-release` 的原始键值（`BASEOS_VERSION`、`BASEOS_TARGET`、`BASEOS_MODEL` 等）。以后每个日志包都能自证 BaseOS 版本，不必再靠截图。
- `boot-frontend-exec`：BaseOS 在首次把前台交给 linkSlot 前写下的时间标记（秒，来自内核 uptime）。
- `boot-clock-handoff`：BaseOS 的原始计数器分段（legacy uptime、pre-kernel、post-kernel raw、combined），存在时原样记录。
- `cmdline`：内核启动参数，便于判断内核包、根设备、引导参数是否影响耗时。
- `marker-present` / `marker-absent`：启动器刚启动时 `/run/boot-anim.running`、`/run/boot-anim.video-done` 是否存在。

修正：`first frame confirmed after N polls`。以前写成 `after Ns`，其中 N 实际是 0.2 秒轮询次数，不是秒数。

### 应用内启动标记

- `slot.log` 的启动标记段新增 `slot: boot-id: ...` 和 `slot: boot-baseos: 版本 (target)`，与二进制版本戳分开。
- Linux 上 `slot: boot: ...` 的 `uptime` 改用 `CLOCK_BOOTTIME`，输出三位小数（毫秒）；应用内 `ms` 列含义不变。
- 新增一行 `slot: boot-info: boot-path: ...`，记录本次是普通启动还是 Fast-Resume、启动器观测到的动画锁/视频完成标记、开机动画模式和最终 `intro_active`。这样能区分“等 BaseOS 动画”与“linkSlot 自己在准备”。
- 在两次等待 BaseOS 视频完成的位置增加成对标记：
  - `egl wait start` → `egl wait end`：打开 EGL/接管 fb0 之前。
  - `first swap wait start` → `first swap wait end`：首次提交界面前。

上述身份行、说明行和标记在首个 UI 帧之前只进入内存缓冲，随原有 `first ui frame` 一次性写出，不新增首帧前的 SD 写入；它们的成本是极少的内存和首次 flush 的几行文本。
启动器在原有环境信息块里多做了几个 `/proc`、`/run`、`/etc` 小文件读取，并多写少量诊断行，这段发生在顺序预读之前，真机需复测其耗时。

## 2. BaseOS 证据（只在导出时读取）

`GET /api/logs/export` / Web「关于 → 日志导出 → 一键导出日志」在 BaseOS 设备上会额外打包以下只读证据，统一放在压缩包的 `baseos/` 下：

| 归档路径 | 来源 | 说明 |
|---|---|---|
| `baseos/runtime.txt` | `/proc`、`/etc/baseos-release`、`/run/boot-*` | 导出时的快照索引：版本、boot_id、cmdline、交接标记、是否采到 dmesg |
| `baseos/baseos-release.txt` | `/etc/baseos-release` | BaseOS 自报的版本与机型 |
| `baseos/baseos-boot.log` | 卡根目录 `baseos-boot.log` | BaseOS 持久化的开机日志（若它存在且非空） |
| `baseos/baseos-boot.data.log` / `baseos-boot.tmp.log` | `/data/baseos-boot.log`、`/tmp/baseos-boot.log` | 上游 BaseOS 的早期日志回退位置，有内容才带 |
| `baseos/dmesg.log` | `dmesg` | 导出瞬间的完整内核环形缓冲，带内核时间戳；不是串口或 U-Boot 日志 |

注意：

- 这些读取只在用户点导出时发生，不在开机路径运行，因此导出本身不增加开机耗时。
- 归档仍遵守单文件 8 MiB、总计 32 MiB 的限制；放不下的可选证据会被跳过，`runtime.txt` 始终保留并标明 `dmesg_captured=false`。
- `baseos/runtime.txt` 是导出时快照；`/run/boot-frontend-exec` 等首次交接值在本次启动内保持不变，而动画锁在导出时通常早已消失，所以判断启动瞬间的动画状态请看启动器诊断里的 `marker-*` 和应用内 `boot-path` 行。
- `dmesg` 与 BaseOS 日志可能包含设备标识、网络或存储信息；对外分享前按需脱敏。

## 3. 能力边界：还缺 1.7.2 底座源码

本仓库只有 linkSlot 前端，本机找到的 BaseOS 源码是上游 1.4.0，不是设备上的 BaseOS 1.7.2 / MultiFrontend。因此本轮**没有修改 1.7.2 的底座程序，也没有新增底座内部阶段打点**；只是把它已经写出的日志、内核环形缓冲和交接标记纳入导出。

若要继续细分 BaseOS 内部（例如 rcS 各步骤、驱动/固件加载、`baseos-boot-anim` 起播和结束、挂载与网络启动），需要提供实际 1.7.2 底座的源码与构建环境。建议底座按与上游 `boot-log.sh` 相同的格式追加到持久化日志：`<uptime_s> <阶段> <细节>`，并在用户导出时保留给 linkSlot 采集。U-Boot/内核装载前的耗时仍不在 Linux uptime 内，需要串口或硬件计时。

## 4. 采集可比基线

1. 先装一版包含本观测改动的 linkSlot（本轮只改源码，未出包）。
2. 同一台设备、同一张卡、同一亮度/网络/性能设置；普通进书架与 Fast-Resume 分开统计，冷关机与软重启分开统计。
3. 每种路径至少 3–5 次：正常关机 → 等几秒 → 开机 → 不按键至少等 30 秒 → 立即导出日志。每份标明路径；不要先清日志或手动重进应用。
4. 查看时间线：

   ```sh
   python tools/boot-report.py rg34xx_YYYYMMDDHHMMSS_log.zip --all --baseos
   ```

   对比时先核对 `boot_id`/版本，再比较启动器 `start`、`pre-read`、`app launched`、首帧，以及应用内 `egl wait`、`first frame`、`font switched`、`ui faces`。导出时已格式化为新字段的日志，`boot-report.py` 会显示 boot id、BaseOS、boot info 和 `baseos/` 摘要。

## 5. 验证状态

- 单元测试覆盖 BaseOS 证据的采集、缺失回退、大小上限；原有日志导出测试保持通过。
- 新字段的真机实测与对开机耗时的影响尚未验证。新包上机后，首要复测项：冷启动 uptime 首帧与旧基线（本次快速恢复约 6.65 秒）相比，以及启动器诊断新增读取是否改变 `pre-read` 起点和耗时。
