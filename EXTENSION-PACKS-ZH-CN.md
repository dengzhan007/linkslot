# LSP 扩展包

扩展包用于给已发布的 linkSlot 增加**可选核心**以及**街机 / NeoGeo 平台**（平台包），
不需要重新刷整包，也不需要手动拷卡。支持 `kind = "core"` 和 `kind = "platform"`。

> **成就包不再是扩展包**：成就定义与徽章随 linkSlot 整合包 / 游戏包 ZIP 导出和导入
> （Web → 游戏库 → 导出游戏包 / 导出合集 → 导入 linkslot 游戏包）。旧 `.lsp` 成就包
> 现在会被拒绝，并提示改用整合包导入；旧 `installed.json` 里的成就包记录也不再
> 显示在扩展包列表中。

| 扩展包 | 机种 | 说明 |
|---|---|---|
| `linkslot-pack-supafaust-v1.0.0.lsp` | SFC | 第二个 SFC 核心，兼容性选项 |
| `linkslot-pack-nestopia-v1.0.0.lsp` | FC | 高兼容 FC 核心，适合汉化/特殊 mapper 游戏 |
| `linkslot-pack-arqgba-v2.5.0.lsp` | GBA | 第三个 GBA 核心 arqGBA v2.5（AArch64 重编译器，GPL-2.0-or-later）；netpacket 联机（Link Mode Separate，电缆/无线） |
| `linkslot-pack-arcade-neogeo-v1.1.0.lsp` | Arcade + NeoGeo | 平台包：一次激活两台机种，带一个 FBNeo，并携带 `neogeo.zip` / `pgm.zip` 等街机依赖 |

> `arqGBA` 的 libretro 核心通过 netpacket 提供联机（`Link Mode = Separate`，
> 电缆或无线适配器）；linkSlot 的 2 人会话走这条接口（Together 不接，两端需同一构建）。旧的 `armGBA` 扩展包请先卸载，再安装 `linkslot-pack-arqgba-v2.5.0.lsp`；旧 `selected_core.txt` 会自动迁移为 `arqgba`。

## 使用

1. 下载 `linkslot-pack-<id>-v<version>.lsp`；
2. 设备 Web → **扩展** → **扩展包** → 选择文件 → **上传并安装**；
3. 安装成功后重开对应卡带的插槽选择器，多出一颗芯片（平台包同时点亮对应机种）。

不需要重启，也不需要解压。卸载在同一张卡片里点「卸载」。

卸载核心包时：

- 卡带的 `selected_core` 记录会保留；核心文件不在时，启动暂时回退到机种默认
  核心并提示一次；重新安装后恢复原来的选择。
- `Saves/`、`States/`、`Cheats/` 下该核心的存档/状态/金手指不会被删除。
- 如果核心选择器正开着，会关闭并提示“扩展包已变更”；重新打开时按实际可用
  核心数显示 2 核或 3 核布局，不会留下已卸载的芯片。

> 只安装可信来源的扩展包：核心是原生代码，会以设备权限运行。设备在游戏中或
> 同步中时，安装/卸载按钮会被拒绝。

## 文件格式

扩展包是一个 ZIP 容器，扩展名 `.lsp`。根目录必须有 `pack.json`，其余条目就是
卡片上的目标路径：

```text
pack.json
System/linkSlot/cores/supafaust/supafaust_libretro.so
```

`pack.json`：

```json
{
  "schema": 1,
  "kind": "core",
  "id": "supafaust",
  "name": "SFC 核心 · supafaust",
  "version": "1.0.0",
  "min_app": "1.0.0",
  "license": "unknown",
  "source": "https://github.com/libretro/supafaust",
  "files": [
    {
      "path": "System/linkSlot/cores/supafaust/supafaust_libretro.so",
      "size": 1138552,
      "sha256": "cba32007baeab16f424ad12edaadb212f36336df78c6f96a4b12b4c974f08bee"
    }
  ]
}
```

字段：

| 字段 | 说明 |
|---|---|
| `schema` | 固定 `1`；平台包固定 `2` |
| `kind` | `core` 或 `platform`（成就包不再走 `.lsp` 扩展包，见下文“成就包”） |
| `id` | 核心 id，必须是 linkSlot 已知核心（`mgba`/`gpsp`/`fceumm`/`snes9x`/`supafaust`/`genesis_plus_gx`/`nestopia`/`arqgba`，旧 `armgba` 记录仅保留卸载兼容） |
| `version` | 扩展包版本（字符串，≤ 32 字符） |
| `min_app` | 可选；要求的最低 linkSlot 版本，格式 `x.y.z` |
| `license` / `source` | 可选，便于合规与溯源 |
| `files` | 文件清单，`path` 是卡内相对路径，安装时逐个校验 `size` 与 `sha256` |

安装限制（v1）：

- `core`：只允许写 `System/linkSlot/cores/<id>/<dylib>_libretro.so`，其中 `dylib` 通常与 id 相同；`arqGBA` 为 `System/linkSlot/cores/arqgba/arq_gba_libretro.so`（旧 `armgba/armgba_libretro.so` 仅用于兼容卸载）；
- 平台包：路径白名单见下文“平台包”；
- `bin/`、`shell/`、`linkSlot/Config/`、游戏/存档等目录一律拒绝；
- 不允许 `..`、绝对路径、反斜杠、符号链接；
- 压缩包内除 `pack.json` 外不能有多余文件，清单里的文件也不能缺失；
- 安装记录在 `linkSlot/Config/packs/installed.json`，卸载只删除记录中的文件；
- 同一 `id` 重装会覆盖旧文件并更新记录；
- 旧记录里的 `kind = "achievements"` 不再出现在扩展包列表；成就进度始终独立保存在
  `linkSlot/Achievements/games/` 与 `unlocks.json`，不会被整合包覆盖。

## 成就包（随整合包导入导出）

成就包不再是 `.lsp` 扩展包，也不在 `installed.json` 里登记：

- 定义与徽章仍落在卡内
  `linkSlot/Achievements/defs/<平台>/<名称>.json` 和
  `linkSlot/Achievements/badges/<平台>/<sha256>/<成就ID>.png`；
- Web → 游戏库导出**游戏包**时，会按 ROM 的 SHA-256 / 文件名匹配，把该游戏的定义
  和对应徽章打进同一个 ZIP；导出**平台合集**时会带上该平台的全部定义与徽章（含
  卡上暂时缺 ROM 的定义）；
- 导入 `linkslot` 整合包 / 游戏包时，ZIP 里的
  `linkSlot/Achievements/defs/<清单机种>/...` 与
  `linkSlot/Achievements/badges/<清单机种>/...` 会按白名单校验后一并导入；
  其它机种、解锁记录、路径穿越和非法扩展名会被忽略；
- 只导出定义与徽章，不导出 `linkSlot/Achievements/games/` 与 `unlocks.json`；
  导入不会清空或覆盖已有解锁进度；
- 如果卡上已有同一 ROM，导入仍会补齐包里缺失的成就定义与徽章（`overwrite=false`
  时已存在的目标文件按冲突处理，保持原样）。

成就定义与徽章由独立工具仓库 `linkslot_tool`（命令 `linkslot-ra`）生成后放入上述
目录；不再生成 `.lsp` 成就包。

## 打包

核心包用本仓库的 `build/pack_lsp.py`：

```bash
python3 build/pack_lsp.py \
  --meta packs/supafaust/pack.json \
  --payload System/linkSlot/cores/supafaust/supafaust_libretro.so=vendor/supafaust_libretro.so \
  --out dist/packs/linkslot-pack-supafaust-v1.0.0.lsp

# arqGBA：使用上游 v2.5 官方预编译的 aarch64 核心（也可用 cores/arqgba/build.sh 源码构建）
python3 build/pack_lsp.py \
  --meta packs/arqgba/pack.json \
  --payload System/linkSlot/cores/arqgba/arq_gba_libretro.so=target/cores/arqgba-release/unpacked/arq_gba_libretro.so \
  --out dist/packs/linkslot-pack-arqgba-v2.5.0.lsp
```

- `pack.json` 模板里的 `files` 留空，脚本按实际文件填 `size`/`sha256`；
- 可重复 `--payload` 添加多个文件（核心包目前只支持一个 `.so`；平台包必须
  带核心 `.so`，DAT/资产/BIOS 依赖可多份）；
- 平台包（schema 2）示例，DAT 由 Phase 3 的生成器产在 `dist/platforms/`；
  `--bios-dir` 会把 FBNeo 的 BIOS 目录收进包（`BIOS/*.zip` →
  `BIOS/fbneo/<name>.zip`，`BIOS/fbneo/**` 原样保留）：

```bash
python3 build/pack_lsp.py \
  --meta packs/arcade-neogeo/pack.json \
  --payload System/linkSlot/cores/fbneo/fbneo_libretro.so=dist/cores/fbneo_libretro.so \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade.dat.json=dist/platforms/arcade.dat.json \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/neogeo.dat.json=dist/platforms/neogeo.dat.json \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade-link.json=packs/arcade-neogeo/arcade-link.json \
  --payload System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade-titles.zh-CN.json=packs/arcade-neogeo/arcade-titles.zh-CN.json \
  --bios-dir "<BIOS 目录>" \
  --out dist/packs/linkslot-pack-arcade-neogeo-v1.1.0.lsp
```

- 也可以不用 `--bios-dir`，逐个写 `--payload BIOS/fbneo/neogeo.zip=<本地文件>`；
  例如只带两个 BIOS 集合：`neogeo.zip`、`pgm.zip`；
- 固定 `SOURCE_DATE_EPOCH` 时，同样的输入产生同样的 `.lsp`；
- 发布时把 `.lsp` 作为独立附件，不放进卡包；
- `arqGBA` 是 GPL-2.0-or-later：发布它的 `.lsp` 时，同时附上
  对应源码或上游标签 commit 的源码包与 `licenses/arqgba-*`
  （对应源码与许可证）。

## 平台包（`kind = "platform"`）

平台包是**唯一能让 Arcade / NeoGeo 出现**的东西：没有合法的平台包记录，
`Games/Arcade` 与 `Games/NeoGeo` 完全不扫描（连目录都不会被读取），书架上也
没有街机入口。手动把 `fbneo_libretro.so` 拷进卡里不算安装。

一个包同时激活两台机种（`arcade` + `neogeo`），共用一个 FBNeo；卸载一次两台
一起消失。ROM / 存档 / 记录保留；BIOS 只删除本包装进去的那几份，用户自己
放的 BIOS 不动。

### 格式：schema 2 + 多文件

```text
linkslot-pack-arcade-neogeo-v1.1.0.lsp
├─ pack.json
├─ System/linkSlot/cores/fbneo/fbneo_libretro.so
├─ System/linkSlot/extensions/platforms/arcade-neogeo/
│  ├─ metadata/arcade.dat.json
│  ├─ metadata/neogeo.dat.json
│  ├─ metadata/arcade-link.json       # 可选，联机白名单
│  ├─ metadata/arcade-titles.zh-CN.json  # 可选，机柜 marquee 中文名表
│  └─ assets/...                      # 可选，静态图片
└─ BIOS/fbneo/                        # 可选，街机运行依赖（BIOS、hiscore.dat 等）
   ├─ neogeo.zip
   └─ pgm.zip
```

`pack.json`（模板见 `packs/arcade-neogeo/pack.json`）：

| 字段 | 说明 |
|---|---|
| `schema` | 固定 `2`（`core` 仍是 `1`） |
| `kind` | 固定 `platform` |
| `extension_api` | 固定 `1`；app 不认识就拒装并提示升级 |
| `min_app` | **必填**，格式 `x.y.z` |
| `platforms[]` | 至少一项；每项 `id`（`arcade` / `neogeo`）、`folder`、`rom_extensions`、`scanner`、`ui`、`ui_profile`、`input`、`core_ids`、`default_core`、`bios` |
| `cores[]` | v1.1.0 **只允许一条**；`id` 必须是已知核心，`dylib` 必须是 `<id>_libretro.so`，`license` 必填 |
| `files[]` | 与其它 kind 相同：逐个校验 `size` / `sha256` |

模板 id 只能点名 app 已实现的那一套（不接受包自带代码）：

- `scanner` 只能是 `arcade_zip_v1`；
- `ui` 只能是 `arcade_cabinet_v1`，`ui_profile` 必须等于平台 id；
- `input` 只能是 `arcade_6button_v1`；
- `bios` 是"这台机种要哪些 BIOS"的说明，只接受 `neogeo.zip`、`pgm.zip`、
  `skns.zip`；Arcade 也可以声明 `pgm.zip`（PGM 板子需要）；
- BIOS 文件可以随包放在 `BIOS/fbneo/` 下（见下节），也可以由用户自己放。

### 路径白名单（只有这六类）

| 卡内路径 | 说明 |
|---|---|
| `System/linkSlot/cores/<core>/<core>_libretro.so` | 必须是声明的那个核心 |
| `System/linkSlot/extensions/platforms/<包 id>/metadata/<平台>.dat.json` | 必须是声明的平台 |
| `System/linkSlot/extensions/platforms/<包 id>/metadata/arcade-link.json` | 可选，联机白名单（见 `packs/arcade-neogeo/arcade-link.md`） |
| `System/linkSlot/extensions/platforms/<包 id>/metadata/arcade-titles.zh-CN.json` | 可选，机柜 marquee 中文名表 |
| `System/linkSlot/extensions/platforms/<包 id>/assets/<1–4 层>` | 只接受 `png/jpg/jpeg/webp`，单张 ≤ 4 MiB |
| `BIOS/fbneo/<1–4 层>/<文件>` | FBNeo 的 BIOS / 依赖；扩展名见下，单文件 ≤ 16 MiB |

`bin/`、`Config/`、别的包 id、别的核心目录、`BIOS/` 根目录（如
`BIOS/gba_bios.bin`）一律拒绝。`BIOS/fbneo/` 下接受：

- BIOS 集合：`zip`（`neogeo.zip`、`pgm.zip`、`skns.zip` …）；
- 数据：`dat`（`hiscore.dat` 等）、`xml`、`ips`、`bin`、`json`；
- 样例音效：`wav`；
- 少量按 set 命名的 NVRAM / Flash 文件：`nv`、`fs`。

可执行文件（`.so` / `.sh` / `.exe` …）一律拒绝。

**安装时不覆盖用户已有的 BIOS**：

- 卡上已有同名普通文件（无论是包里的同一份，还是用户自己的版本）：保留它，
  不重写、也不记成包的文件，卸载时保留；
- 符号链接 / 目录：拒装（不能确认它是不是用户真放的文件）；
- 扩展包只"补齐缺的那几份"。要换用包里的版本，先删掉卡上的同名文件再装；
- 包真正安装的 BIOS 文件会记进安装记录，卸载时删除；用户自己放的其它 BIOS /
  依赖文件（例如自己的 `hiscore.dat`）不受影响。

> BIOS 与 ROM 一样是第三方版权内容。仓库只提供"能装"的机制，不随包分发
> BIOS；只有你确认自己有权分发某个 BIOS 文件时，才把它打进扩展包。


### DAT（set → 标题 / 机板）

`metadata/<平台>.dat.json` 由 `build/fbneo_dat.py` 从 FBNeo 的 ClrMamePro XML DAT
转换而来（Arcade 一份 8039 条、NeoGeo 一份 708 条）：

```json
{
  "schema": 1,
  "platform": "arcade",
  "generated_from": {
    "dat": "FinalBurn Neo (ClrMame Pro XML, Arcade only).dat",
    "version": "1.0.0.03"
  },
  "sets": [
    {
      "set": "sf2",
      "title": "Street Fighter II: The World Warrior (World 910522)",
      "system": "CPS-1",
      "year": "1991",
      "parent": "",
      "is_bios": false
    }
  ]
}
```

| 字段 | 说明 |
|---|---|
| `schema` | 固定 `1` |
| `platform` | `arcade` / `neogeo`；与文件所在平台一致 |
| `generated_from.dat` / `.version` | 来源文件名与 DAT 版本，仅用于溯源 |
| `sets[].set` | **必填**，等于 `Games/<平台>/<set>.zip` 的文件名（不含扩展名） |
| `sets[].title` | 展示名；空则回退到 `set` |
| `sets[].system` | 机板名（`CPS-1` / `CPS-2` / `NEOGEO` / `Konami` …）；来自 DAT 的 `sourcefile` |
| `sets[].year` | 年份原样字符串（`1991` / `199?`），可为空 |
| `sets[].players` | 人数，缺省 1 |
| `sets[].orientation` | `horizontal`（缺省）/ `vertical` |
| `sets[].parent` | 该 set 的母版；空表示它自己就是母版（来自 DAT 的 `cloneof`） |
| `sets[].is_bios` | BIOS 集合：不进书架，但运行时可能被别的 set 依赖 |

**扫描怎么用它**：`is_bios` 跳过；`parent` 的 zip 也在卡上时跳过 clone（收进
"版本"子菜单，由母版代表）；`parent` 不在卡上时**保留**该 clone 并记一行警告
（只装了一个改版的用户仍然能玩到）。

生成方式：

```bash
python3 build/fbneo_dat.py \
  --dat "vendor/fbneo/dats/FinalBurn Neo (ClrMame Pro XML, Arcade only).dat" \
  --platform arcade --out dist/platforms/arcade.dat.json
python3 build/fbneo_dat.py \
  --dat "vendor/fbneo/dats/FinalBurn Neo (ClrMame Pro XML, Arcade only).dat" \
  --platform neogeo --out dist/platforms/neogeo.dat.json
```

同一份 DAT 出两个平台：`arcade` 排除 `sourcefile` 以 `neogeo/` 开头的条目，
`neogeo` 只保留它们。

**方向 / 人数**：ClrMamePro DAT 里没有 `orientation` / `players`，所以再加上
`--drivers`（FBNeo 源码包 `.tar.gz` 或解开的源码目录）时，脚本会读驱动表补上
这两项 —— `BDF_ORIENTATION_VERTICAL` 就是 DAT 里缺的"这是竖板"，`Players`
就是人数：

```bash
python3 build/fbneo_dat.py \
  --dat "..." --platform arcade \
  --drivers vendor/fbneo-src.tar.gz --out dist/platforms/arcade.dat.json
```

只写非缺省值（`orientation` 只给竖板写 `vertical`，`players` 只写 2 人以上），
所以不传 `--drivers` 时输出与旧版完全一致。运行时的 TATE 判定不依赖它：
FBNeo 加载时用 `RETRO_ENVIRONMENT_SET_ROTATION` 给出每块板的真实转向，
前端照它转；DAT 只是核心还没加载时的回退，以及机柜信息卡上的"横屏/竖屏 ·
2P"。

**缺 DAT / 坏 DAT 的兜底**：DAT 只做增强，不做门。

- 没有 DAT、JSON 解析失败、字段类型不对、`sets` 超过 200 000 条 → 当成"没有
  DAT"，记一行日志，不出错、不清库；
- DAT 缺失或损坏不会阻止扫描：标题回退为文件名，BIOS/clone 过滤降级（BIOS
  集合可能作为普通游戏出现）。包作者应始终随包提供两份 DAT；
- 某个 set 不在 DAT 里 → 照常出现在书架，标题用文件名；
- 因此 DAT 可以后补：装好平台包先玩，DAT 到了再刷新一次库就有标题和机板。

### 中文 marquee 名表（`arcade-titles.zh-CN.json`）

机柜灯箱（marquee）要显示中文短名，但 FBNeo DAT 只有英文标题。这张表是**平台包
数据**，随包发布、不编进主程序：改一个中文名与改 DAT 一样，重打一个 `.lsp` 就
能生效，不需要发新版本 app。

```json
{
  "schema": 1,
  "language": "zh-CN",
  "titles": {
    "nbbatman": "忍者棒球",
    "ddtod": "龙与地下城 毁灭之塔"
  }
}
```

- 键是 set 名（zip 文件名，不区分大小写），值是最多 80 字的中文短名；
- 只影响中文界面的机柜灯箱；机台页、信息卡与英文界面仍用 DAT 标题；
- 没收录的 set、文件缺失或 JSON 损坏都只回退到 DAT 标题，不影响扫描和启动；
- 仓库里的源文件是 `packs/arcade-neogeo/arcade-titles.zh-CN.json`，打包时按上面
  的 `--payload` 收进包；
- 包里没有这张表时，中文机柜显示 DAT 英文标题。

### ROM 布局（zip 里怎么放）

- 一个 zip = 一套 set，文件名就是 set 名：`Games/Arcade/<set>.zip`、`Games/NeoGeo/<set>.zip`；
- FBNeo 只在两个位置找 ROM：**zip 根目录**，或**以 set 名命名的子目录**
  （`1941j.zip` 里放 `1941j/…`）。两处都没有时——例如一个合集里只有
  `ddonpacha/`、`ddonpachj/` 而没有 `ddonpach/`——核心会报
  `No romset found`，板子进错误画面；
- Web「添加游戏 / 替换 ROM」会先按这个规则检查：读不了的合集直接 400 并说明
  原因，不会往卡上写一个起不来的板子；能读的 zip **原样保存，不重写**；
- clone 还需要母版：卡上只有 `1941j.zip` 而没有 `1941.zip` 时，这块板可能
  缺文件。只带 clone 的合集要把母版一起放进来；
- 66SLOT 一类整理包常见「一个 zip 里塞多套地区版本」：只要父版 ROM 在 zip
  根目录就能读（`1941.zip` 就是这种）；只有 clone 目录的合集需要换单套 set。

### 限制与规则

- 单文件 ≤ 96 MiB、解压总量 ≤ 128 MiB（FBNeo 的 aarch64 `.so` 是 79.6 MiB）；
  BIOS 文件另有 16 MiB 的单文件上限；96 MiB 只用于扩展包；128 MiB 与升级包
  的解压总量上限是同一个数值，但两者的校验入口独立，Web 上传设置里的默认
  32 MB 不受影响；
- **一个平台只能属于一个包**：第二个声明 `arcade` 的包会被拒（否则卸载任一个
  都会删掉另一个的核心）；要换包请先卸载旧的；
- 安装/卸载后立刻重扫游戏库，不需要重启；
- 卸载只删记录里的文件与因此变空的目录，不碰 `Games/`、`Saves/`、`States/`、
  `Cheats/`、`selected_core.txt`；`BIOS/` 下只删本包装进去的那几份，用户自己
  放的 BIOS / 依赖文件保持原样。

## 后续扩展

新增 `kind` 时同步修改三处：

1. `crates/slot/src/packs.rs` 的 `KINDS` 与路径白名单；
2. 安装目标目录（例如主题包写 `System/linkSlot/assets/`）；
3. Web 关于页的提示文案（`translations/web.*.json` 的 `web.about.packs*`）。
