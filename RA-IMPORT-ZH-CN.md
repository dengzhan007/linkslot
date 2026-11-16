# RA 定义导入（阶段 2，FC 先行）

把 RetroAchievements 的 `patch.json` 转成 linkSlot 的本地定义文件。工具只做**容器转换**：

- `MemAddr` 条件串一字不改，交给设备上的 rcheevos 求值；
- `RA ID` 加上 `ra:` 前缀，保持永久稳定；
- 写入本机 ROM 的 **sha256**，云同步/改名都按它识别；
- 保留 `ra_hash` / `ra_game_id` / `console_id` 供以后匹配和排查。

## 支持的平台

| 平台 | RA hash | 设备求值 |
|---|---|---|
| FC/NES | 去 16 字节 iNES 头的 MD5 | ✅ 已支持 |
| SFC/SNES | 有 512 字节 copier 头时去掉，再 MD5 | ✅ 0x7E0000 WRAM fallback（待真机） |
| GB / GBC / GBA | 整文件 MD5 | ✅ SET_MEMORY_MAPS（mgba/gpsp，待真机） |
| MD | 暂不支持 hash（header 规则待核对） | ⏳ 64KB fallback 已写，待真机 |

> 设备目前只有 FC 的 SYSTEM_RAM 地址映射；其他平台先把定义准备好，求值要等 `SET_MEMORY_MAPS` / 各机种映射补上。

## 用法

在卡根目录（或任意目录，用 `--out` 指定输出）运行：

```bash
python tools/ra_import.py \
  --rom "Games/FC/Contra (USA).nes" \
  --patch contra-patch.json \
  --platform FC
```

输出默认：

```
linkSlot/Achievements/defs/FC/<ROM 文件名去扩展名>.json
```

也可以：

```bash
python tools/ra_import.py --rom ... --patch ... --platform FC \
  --out "/path/to/defs/FC/Contra.json"
```

## patch.json 从哪来

RA 的 `dorequest.php?r=patch&g=<game id>` 返回的 JSON，支持两种外层：

- 直接的 `PatchData` 对象；
- `{ "Success": true, "PatchData": { ... } }`。

工具会过滤：

- `Flags != 3`（非官方/提示类）；
- 条件为空的成就；
- `Warning: Unknown Emulator`、`Unsupported Game Version` 两条伪成就；
- 重复 id。

## 重要限制

- **RA hash 与 ROM 内容绑定**：工具按 FC 规则算去 16 字节 iNES 头的 MD5；
- 汉化/改版 ROM 的 hash 与 RA 原版不同，RA 不会识别；这份工具只能转换**对应那份 dump** 的 patch；
- 工具不联网、不校验 RA 是否收录；`patch.json` 的来源由用户自己负责；
- 条件是否合法由 rcheevos 在设备上激活时判断（失败会跳过该条并打日志）；
- 转好的 RA 数据不要随发布包分发，由用户自己生成/导入。

## 成就图标

RA 的徽章是公开图片，可以按成就 ID 下载：

```bash
python tools/ra_fetch_badges.py \
  --api contra-1447.api.json \
  --platform FC \
  --definition tmp/contra-cn.json
```

输出到 `tmp/badges/FC/<sha256>/`。也可以显式传 `--sha256`。

`contra-1447.api.json` 是 `API_GetGameExtended.php` 的返回；脚本会读取每条的 `BadgeName`，下载成 `<成就ID>.png`。复制到卡带上的 `linkSlot/Achievements/badges/<平台>/<sha256>/` 后，Web 成就页会显示缩略图。

## 文件名与 ROM 改名

定义文件的**内容**里 `game.sha256` 才是匹配依据；文件名只是给人看的，可以随意改。

游戏启动时：

- 先按 ROM 的 sha256 在 `defs/<平台>/` 下扫描匹配定义；
- 文件名暂时对不上也能加载；
- 老定义没有 `game.sha256` 时才回退到“文件名 = ROM stem”；
- 同名但 sha256 不一致的定义会被拒绝，避免换 ROM 后串用别人的成就。

所以重命名 ROM、重命名定义 JSON 都不会丢进度；进度本身也一直按 sha256 存在 `games/<平台>/<sha256>.json`。

## 后续

- 增加 GBA / SFC / GB / MD 的 RA hash 与内存映射；
- 把导入接到 Web 上传，而不是手工复制 JSON。
