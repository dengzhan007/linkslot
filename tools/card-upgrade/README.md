# linkSlot 一键升级工具（card-upgrade）

一个独立的小工具（Go，单文件二进制），用来把 `linkslot-vX.Y.Z-h700.zip` 安装到 SD 卡。
**只动系统文件，用户数据一律保留。**

## 两种模式

| 模式 | 行为 |
|---|---|
| 默认（重装系统） | 先删除 `System/`、`linkSlot/version.json`、`README-ZH-CN.md`，再完整安装；用户数据保留 |
| `--overwrite` | 只把包内文件写入卡上并覆盖同名文件；不删除任何东西 |

默认重装模式是因为这个工具主要用在掌机端升级失败后；两种模式都会清理临时文件：`linkSlot/Config/{upgrade,work,linkSlot.lock,last-run.txt}`。

## 会保留什么

- 游戏：`Games/`
- 存档：`Saves/`、`States/`
- 金手指/资料：`Cheats/`、`Info/`、`Guides/`、`Labels/`、`Overlay/`、`Wallpapers/`、`Music/`、`Bootlogos/`、`BIOS/`
- 配置：`linkSlot/Config/` 全部（WiFi、WebDAV、语言、按键、主题选择、`device.txt`、`packs/installed.json` 等）
- 成就、mods、封面：`linkSlot/Achievements/`、`linkSlot/mods/`、`linkSlot/Bezel/`、`linkSlot/Metadata/`、`linkSlot/Fronts/`

默认还会**保留卡上的 `linkSlot/Config/theme.txt`**（不拿包内默认主题覆盖）；要覆盖加 `--overwrite-theme`。

## 重装时自动处理扩展包

`--reinstall` 会先暂存、安装后恢复：

- `System/linkSlot/extensions/`（平台包）
- `System/linkSlot/cores/` 里**新包没有的核心**（扩展核心包；系统核心由新包自带，不会额外备份/恢复）

没装过扩展包也没关系：以上两处为空时直接跳过，不会影响升级。

默认还会把旧 `System/` 备份到 `<卡>/linkSlot/Backups/upgrade-<旧版本>-<时间>/`，
可用 `--no-backup` 关闭。

## 用法

### 双击 / 拖拽（Windows）

1. 插好 SD 卡；
2. 双击 `card-upgrade.exe`，按提示拖入或粘贴升级包 zip 路径；
3. 程序自动找卡、校验包、显示计划，输入 `y` 确认。

也可以把 zip **拖到 exe 图标上**，程序会带上路径启动，再选择卡。

### 命令行

```bat
:: 默认就是重装系统（先删 System/，保留用户数据；自动找卡）
card-upgrade linkslot-v1.2.8-h700.zip

:: 指定卡盘符
card-upgrade linkslot-v1.2.8-h700.zip --card E:\

:: 只覆盖、不删 System/
card-upgrade linkslot-v1.2.8-h700.zip --card E:\ --overwrite

:: 只看计划，不写卡
card-upgrade linkslot-v1.2.8-h700.zip --card E:\ --dry-run

:: 列出检测到的卡
card-upgrade --list
```

### 选项

| 选项 | 说明 |
|---|---|
| `--card PATH` | 卡根目录（不填自动扫描） |
| `--overwrite` | 覆盖升级模式（不删 `System/`） |
| `--reinstall` | 显式指定重装（默认已是重装） |
| `--no-backup` | 重装时不备份旧 `System/` |
| `--overwrite-theme` | 用包内默认 `theme.txt` 覆盖卡上设置 |
| `--allow-same` | 允许安装相同版本 |
| `--allow-downgrade` | 允许降级 |
| `--dry-run` | 只打印计划 |
| `--yes` | 跳过确认（非交互模式必须加） |
| `--list` | 列出检测到的卡 |
| `--pause` | 结束前暂停 |

## 安全校验

- 升级包必须是带 `linkSlot/version.json` 的 h700 版本包；
- 逐文件校验 `version.json` 里的 sha256（缺文件、哈希不符直接拒绝）；
- 必需文件检查（`linkslot`、`launch_frontend.sh`、`linkslot.sh`、同步引擎）；
- 版本检查：默认拒绝同版本重装和降级；
- 解压时拒绝绝对路径、`..`、反斜杠等 zip-slip 写法；
- 完成后自检：卡上 `version.json` 版本正确、必需文件齐全。

## 从源码构建

```sh
cd tools/card-upgrade
go test ./...
go build -trimpath -ldflags "-s -w" -o bin/card-upgrade.exe .
# 交叉编译
GOOS=linux GOARCH=arm64 go build -trimpath -ldflags "-s -w" -o bin/card-upgrade-linux-arm64 .
```

## 注意

- 卡只读、被其他程序占用或空间不足时会报错，并尽量保持卡上原状；
- 重装删 `System/` 前默认备份，但仍然建议先整体备份卡；重复运行会按时间戳生成多份备份，可自行删除旧备份；
- 工具只做文件级替换，不负责插卡后首次启动的验证；升级后建议开机确认版本号与一次同步。
