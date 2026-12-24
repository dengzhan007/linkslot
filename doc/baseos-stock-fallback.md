# 原版 BaseOS 下的改版功能降级（方案 A）

目标：用户从 BaseOS-MultiFrontend 改版刷回原版（或缺少某个改版辅助程序的旧底座）后，改版专属功能按**默认有效配置**运行和展示，但 SD 卡上的旧配置不被改写或删除；以后刷回具备对应程序的改版 BaseOS，会自动恢复原设置。

按能力逐项判断，不按 BaseOS 版本号整体清空：

| 功能 | 能力探针 | 缺失时的有效状态 | 保留内容 |
|---|---|---|---|
| 开机动画 | `/usr/sbin/baseos-boot-anim` 可执行 | `BootIntroConfig::default()`：`mode=static`、无遮罩、默认动画滤镜/音量/Nintendo 选项 | `linkSlot/Config/boot_intro.conf`、已烘焙动画/遮罩缓存、`BIOS/gba_bios.bin`、自定义遮罩、静态 bootlogo |
| LED 接管 | `/usr/sbin/baseos-led` 可执行 | `LedConfig::default()`：`enabled=false`、`schedule_enabled=false`、内置 `daily/night/native` 方案 | `linkSlot/Config/led.json` 中的自定义方案、计划、律动设置 |

## 运行时行为

- 开机路径、bootlogo 选择、Fast-Resume 关机逻辑、自动遮罩同步统一通过 `effective_config()` 读取开机动画设置。原版下旧 `mode=gba_bios` 不再让 linkSlot 误以为开机动画仍存在，不会因此跳过自身启动画面、延后首帧或继续把 bootlogo 刷成纯黑。
- bootlogo 在原版下按默认静态模式重新选回用户自定义静态 Logo / 随卡 Logo，把之前为 BIOS 动画改写的 vendor bootlogo 恢复正常。
- `LedController` 在原版下加载默认配置，不应用旧方案；旧 `led.json` 留在卡上。

## Web / API 行为

- `GET /api/boot-intro` 在原版下返回 `available=false` 和默认静态字段；`POST /api/boot-intro`、`PUT /api/boot-intro/bios`、`PUT /api/boot-intro/mask` 返回 HTTP 409，不写入任何文件。
- `GET /api/led` 在原版下返回 `available=false`、默认 `config`/`defaults`；`POST /api/led`、`/api/led/mode`、`/api/led/preview` 返回 HTTP 409，不改配置、不触发预览。
- 页面仍用原有 `available=false` 提示与置灰逻辑，不新增删除操作。

## 恢复

检测是每次按实际能力即时计算的：切回带 `baseos-boot-anim` 的底座后 `effective_config()` 立即读到原持久化配置；带 `baseos-led` 的底座启动后 `LedController.reload()` 重新读取旧 `led.json`。无需迁移、备份或手动恢复。

普通 linkSlot 设置、ROM、存档、金手指、核心、Mod 等不属于改版 BaseOS 专属配置，不在此降级范围。

## 验证

- `boot_intro`：无能力时有效配置等于默认、持久化文件字节不变、有能力时等于旧自定义配置。
- `bootlogo`：存在过期 GBA 动画配置与缓存时，无能力选择正常静态 Logo，有能力仍选动画用黑底。
- `led`：无能力时有效配置为默认、`led.json` 字节不变、有能力时恢复自定义配置。
- Web API：原版模拟下 info 返回默认值，全部写接口 409 且旧配置/附件未变化。
