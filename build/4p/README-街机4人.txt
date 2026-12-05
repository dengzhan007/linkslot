# linkSlot 街机四人联机包（Windows）

一键开四个窗口，四台 PC 联机打同一块街机板。包里只有一张卡带（set 见
`BUILDINFO.toml` 的 `set`），没有别的 ROM。

## 包内容

| 路径 | 作用 |
|---|---|
| `slot.exe` | 前端（本版 1.1.33） |
| `sdcard\System\linkSlot\cores\fbneo\fbneo_libretro.dll` | FBNeo 核心（街机用） |
| `sdcard\Games\ARCADE\<set>.zip` | 本包唯一的街机 ROM |
| `sdcard\Labels\ARCADE\<set>.png` | 卡带 / 机台封面 |
| `sdcard\BIOS\fbneo\` | 需要 BIOS 的机板（如 PGM 的 `pgm.zip`）才带；Konami / CPS 板没有 |
| `sdcard\System\linkSlot\extensions\platforms\arcade-neogeo\` | 街机平台包元数据（DAT / 联机白名单 / 中文名） |
| `sdcard\linkSlot\Config\packs\installed.json` | 平台包安装记录（没有它街机货架不会出现） |
| `start-4p-arcade.bat` / `.ps1` | 一键四窗口启动（P1 左上、P2 右上、P3 左下、P4 右下） |
| `collect-logs.bat` / `.ps1` | 一键收集四份实例日志 |

## 怎么跑
> 四个窗口带标题栏、按可见边缘贴紧；**先点一下目标窗口再按键**，按键才会进到那一台。

1. 把整个文件夹解压到任意目录；
2. 双击 **`start-4p-arcade.bat`**：会关掉旧的 slot 进程，从 `sdcard\` 模板重铺 `instances\PC1..PC4`，并开四个窗口；
3. 按下面的顺序进入同一局。


## 操作顺序

1. **进机台**：四台都在街机柜界面（包内唯一一块板），按 `A`（`Z`）插板，等游戏画面出来；
2. **开局**：每台按 `Enter` 投币 / START；
3. **P1 建房**：`Tab` 打开菜单 → 方向键下 ×3 到「联机」→ `A` → 按 `X` 切到「4 人」→ `A` 创建；
4. **P2–P4 加入**：`Tab` → 下 ×3 → `A` → `←` 选「加入」→ `A`；
5. **开始**：每台副机在房间页按 `A` 准备，主机再按 `A` 开始。

> 只有联机白名单里标成 4 人机台的 set 才会出现「4 人」选项；不按 `X` 仍是两台配对。

## 键位（PC）

| 功能 | 键 |
|---|---|
| A / B / X / Y | `Z` / `X` / `C` / `V` |
| 方向 | 方向键 |
| START / SELECT | `Enter` / `Right Shift` |
| 打开菜单 | `Tab` |

## 出问题怎么查

- 双击 **`collect-logs.bat`**，会在包目录生成 `linkSlot-4p-logs-<时间>.zip`：四台实例的 `linkSlot\Logs\linkSlot.log`、`host_trace.log`、`input_probe.log` 和各台身份配置都在里面；
- 每台日志会周期性打印房间状态：`room: status client=Some(0) capacity=4 wires=3 ready=4 started=true peers=[…]`；
- 四台必须用同一份包（同版本、同核心、同 ROM），否则联机会被拒绝；
- 包内默认开 `debug` 日志（`sdcard\linkSlot\Config\log_level.txt`），问题看完可以改回 `info`。
