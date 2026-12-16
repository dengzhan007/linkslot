# Windows 桌面版出包（P2-07 的桌面分支）。
#
#   powershell -ExecutionPolicy Bypass -File build\dist-windows.ps1
#   powershell -ExecutionPolicy Bypass -File build\dist-windows.ps1 -Zip
#   powershell -ExecutionPolicy Bypass -File build\dist-windows.ps1 -NoBuild      # 只重新组装
#
# 产物：dist\windows\（slot.exe + linksave.exe + sdcard\ 卡根 + 启动脚本 + 许可证 + README）。
# 与 h700 整包的区别：桌面版不需要 shell 脚本与 ARM 核心，模拟器核心要用户自备
# Windows 版 `<core>_libretro.dll`；构建过程也不碰 vendor/ 与 card/。
#
# 选项：
#   -Out DIR          产物目录（默认 dist\windows）
#   -TargetDir DIR    Cargo 中间目录（默认仓库 target\）
#   -LinkSaveBin FILE 现成的 linksave.exe（与 -LinkSaveSrc 二选一，必须给一个）
#   -LinkSaveSrc DIR  LinkSave 源码仓库（现场构建引擎）
#   -LinkSaveFeatures F  引擎特性（默认 tls-rustls，HTTPS WebDAV 需要）
#   -Static           静态链接 MSVC CRT（会重编全部依赖；默认动态 + 附带 VC 运行库 DLL）
#   -NoBuild          跳过 cargo 构建，只用现有产物组装
#   -Zip              额外生成 artifacts\linkslot-v<版本>-windows.zip

param(
    [string]$Out = 'dist\windows',
    [string]$TargetDir = '',
    [string]$LinkSaveBin = '',
    [string]$LinkSaveSrc = '',
    [string]$LinkSaveFeatures = 'tls-rustls',
    [switch]$Static,
    [switch]$NoBuild,
    [switch]$Zip
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Say($m) { Write-Host "==> $m" }
function Warn($m) { Write-Host "警告：$m" -ForegroundColor Yellow }
# 无 BOM 的 UTF-8：PowerShell 5.1 的 Set-Content -Encoding utf8 会写 BOM。
function Write-Utf8($path, $text) {
    [System.IO.File]::WriteAllText($path, ($text -replace "`r`n", "`n" -replace "`n", "`r`n"), (New-Object System.Text.UTF8Encoding($false)))
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw '找不到 cargo' }

$python = $null
foreach ($c in 'python', 'python3') {
    if (Get-Command $c -ErrorAction SilentlyContinue) { $python = (Get-Command $c).Source; break }
}
if (-not $python) { Warn '找不到 python，version.json 与 zip 将跳过' }

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw '无法从 Cargo.toml 读取 workspace 版本' }

# 构建号随基础版本走：同一个版本内递增，版本号一变就从 001 重新开始。
# dist\pc-build.txt 记两列："<版本> <构建号>"，与四开包共用同一个计数器。
$counterFile = Join-Path $root 'dist\pc-build.txt'
$last = 0
if (Test-Path $counterFile) {
    $text = (Get-Content -LiteralPath $counterFile -Raw).Trim()
    if ($text -match '^\d+$') {
        # 旧格式只有数字，视为属于当前版本。
        $last = [int]$text
    } elseif ($text -match '^(\S+)\s+(\d+)$') {
        if ($Matches[1] -eq $version) { $last = [int]$Matches[2] }
    }
}
$build = $last + 1
$tag = '{0:D3}' -f $build
Write-Host "==> Windows 桌面版 $version.$tag"

# ---------- 构建身份 ----------
# build.rs 会自己问 git，但这台机器 PATH 上先命中 msys2 git，受限环境里它起不来；
# 与 build/dist.sh 一样允许外部显式传值（`SLOT_GIT_HASH` / `SLOT_GIT_DIRTY` /
# `SLOT_BUILD_DATE`），这样从固定 release 提交出包时身份与包内 version.json 一致。
$gitExe = (Get-Command git -ErrorAction SilentlyContinue).Source
$hash = if ($env:SLOT_GIT_HASH) { $env:SLOT_GIT_HASH } elseif ($gitExe) {
    $h = & $gitExe rev-parse --short=7 HEAD 2>$null
    if ($LASTEXITCODE -eq 0 -and $h) { $h.Trim() } else { 'unknown' }
} else {
    Warn '找不到 git，构建身份记为 unknown'
    'unknown'
}
$dirty = if ($env:SLOT_GIT_DIRTY) { $env:SLOT_GIT_DIRTY } elseif ($gitExe) {
    $st = & $gitExe status --porcelain --untracked-files=no 2>$null
    if ($LASTEXITCODE -eq 0 -and ($st | Where-Object { $_ })) { '1' } else { '0' }
} else { '0' }
$buildDate = if ($env:SLOT_BUILD_DATE) { $env:SLOT_BUILD_DATE } else { (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd') }
$env:SLOT_BUILD_DATE = $buildDate
$env:SLOT_GIT_HASH = $hash
$env:SLOT_GIT_DIRTY = $dirty
Say "版本 $version · commit $hash · dirty $dirty · 构建日期 $buildDate"

if ($Static) { $env:RUSTFLAGS = '-C target-feature=+crt-static' }
$cargoCommon = @()
if ($TargetDir) { $cargoCommon += @('--target-dir', $TargetDir) }
$binDir = if ($TargetDir) { Join-Path $TargetDir 'release' } else { Join-Path $root 'target\release' }

# ---------- 1/5 构建 ----------
if (-not $NoBuild) {
    Say '1/5 构建 slot.exe（--release，默认 host 特性）'
    cargo build --release -p slot @cargoCommon
    if ($LASTEXITCODE -ne 0) { throw "slot 构建失败" }

    Say "2/5 准备 linksave.exe（LinkSave 云同步引擎）"
    # 引擎来自 LinkSave 仓库：-LinkSaveSrc 现场构建，或 -LinkSaveBin 直接用现成
    # 的 exe（例如解压 LinkSave 发布包 linksave-v0.0.9-windows-x86_64.zip 得到的 linksave.exe）。
    $engine = $null
    if ($LinkSaveSrc) {
        if (-not (Test-Path (Join-Path $LinkSaveSrc 'Cargo.toml'))) {
            throw "LinkSaveSrc 不是 LinkSave 仓库：$LinkSaveSrc"
        }
        $engineArgs = @('build', '--release', '--manifest-path', (Join-Path $LinkSaveSrc 'Cargo.toml'))
        if ($LinkSaveFeatures) { $engineArgs += @('--features', $LinkSaveFeatures) }
        if ($TargetDir) { $engineArgs += @('--target-dir', (Join-Path $TargetDir 'linksave')) }
        cargo @engineArgs
        if ($LASTEXITCODE -ne 0) { throw 'linksave 构建失败' }
        $engine = if ($TargetDir) {
            Join-Path $TargetDir 'linksave\release\linksave.exe'
        } else {
            Join-Path $root 'target\release\linksave.exe'
        }
    } elseif ($LinkSaveBin) {
        if (-not (Test-Path $LinkSaveBin)) { throw "找不到 LinkSave 二进制：$LinkSaveBin" }
        $engine = $LinkSaveBin
    } else {
        throw '缺少 LinkSave 引擎：请用 -LinkSaveBin <linksave.exe> 或 -LinkSaveSrc <LinkSave 仓库>'
    }
    if (-not (Test-Path $engine)) { throw "缺少 $engine" }
    Copy-Item $engine (Join-Path $binDir 'linksave.exe') -Force
    Say "linksave.exe：$engine"
} else {
    Say '1/5 跳过构建（-NoBuild）'
}

foreach ($f in 'slot.exe', 'linksave.exe') {
    if (-not (Test-Path (Join-Path $binDir $f))) { throw "缺少 $binDir\$f" }
}

# ---------- 3/5 组装 dist\windows ----------
Say "3/5 组装 $Out"
$outDir = if ([IO.Path]::IsPathRooted($Out)) { $Out } else { Join-Path $root $Out }
if (Test-Path $outDir) { Remove-Item -Recurse -Force $outDir }
New-Item -ItemType Directory -Force -Path $outDir, (Join-Path $outDir 'licenses') | Out-Null

Copy-Item (Join-Path $binDir 'slot.exe') (Join-Path $outDir 'slot.exe')
Copy-Item (Join-Path $binDir 'linksave.exe') (Join-Path $outDir 'linksave.exe')
# 卡根里也放一份：前端的云同步以 `--root sdcard` 运行，引擎按卡内路径查找。
New-Item -ItemType Directory -Force -Path (Join-Path $outDir 'sdcard\System\linkSlot\bin') | Out-Null
Copy-Item (Join-Path $binDir 'linksave.exe') (Join-Path $outDir 'sdcard\System\linkSlot\bin\linksave.exe') -Force
# 完整字体：前端首帧后从卡里解析，开机只解析内嵌子集。
New-Item -ItemType Directory -Force -Path (Join-Path $outDir 'sdcard\System\linkSlot\assets\fonts') | Out-Null
Copy-Item 'crates\slot-ui\assets\SlotSimplifiedChinese.ttf' (Join-Path $outDir 'sdcard\System\linkSlot\assets\fonts\SlotSimplifiedChinese.ttf') -Force
Copy-Item 'LICENSE' (Join-Path $outDir 'licenses\slot-GPL-3.0.txt')
Copy-Item 'NOTICE' (Join-Path $outDir 'licenses\NOTICE.txt')
Copy-Item 'third_party\rcheevos\LICENSE' (Join-Path $outDir 'licenses\rcheevos-MIT.txt') -ErrorAction SilentlyContinue
Copy-Item 'licenses\*' (Join-Path $outDir 'licenses') -Force
Copy-Item 'README-ZH-CN.md' (Join-Path $outDir 'README-ZH-CN.md')
Copy-Item 'CHANGELOG.md' (Join-Path $outDir 'CHANGELOG.md')

# 动态 CRT 时把 VC 运行库拷到包内，避免用户没装 Visual C++ 可再发行组件包就打不开。
if (-not $Static) {
    $crt = Get-ChildItem 'C:\Program Files*\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64' -Directory -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending |
        ForEach-Object { Get-ChildItem $_.FullName -Recurse -Filter 'vcruntime140.dll' -ErrorAction SilentlyContinue } |
        Select-Object -First 1
    if ($crt) {
        $dir = $crt.DirectoryName
        foreach ($dll in 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'concrt140.dll') {
            $src = Join-Path $dir $dll
            if (Test-Path $src) { Copy-Item $src $outDir -Force }
        }
        Say "已附带 VC 运行库：$dir"
    } else {
        Warn '未找到 VC 运行库 DLL，用户需要自行安装 Visual C++ 可再发行组件包'
    }
}

# 启动脚本：把卡根指到包内的 sdcard\，前端与 CLI 共用同一个根。
@"
@echo off
setlocal
set "SLOT_ROOT=%~dp0sdcard"
set "LINKSAVE_CLI=%~dp0linksave.exe"
"%~dp0slot.exe" %*
"@ | Set-Content -Encoding ascii (Join-Path $outDir 'run.bat')

@"
@echo off
setlocal
set "SLOT_ROOT=%~dp0sdcard"
"%~dp0linksave.exe" %*
"@ | Set-Content -Encoding ascii (Join-Path $outDir 'linkslot.bat')

Write-Utf8 (Join-Path $outDir 'BUILDINFO.toml') (@"
[build]
version = "$version"
commit = "$hash"
dirty = $dirty
date = "$buildDate"
target = "x86_64-pc-windows-msvc"
slot_features = "host"
linksave_features = "$LinkSaveFeatures"
"@)

$readme = @'
# linkSlot Windows 桌面版 v__VERSION__

这是同一套前端在 Windows（x86_64-pc-windows-msvc）上的可执行版本，用来在 PC 上
浏览界面、调试 UI、跑云同步命令行，**不是** H700 掌机的 SD 卡包。

## 怎么跑

双击 `run.bat`（或命令行里执行它）。脚本把内容根目录指到包内的 `sdcard\`：

- `SLOT_ROOT` = `<本目录>\sdcard`；不设这个变量时前端会用当前目录下的 `sdcard\`；
- ROM 放进 `sdcard\Games\GBA`、`sdcard\Games\FC` 等机种子目录；
- 设置与状态在 `sdcard\linkSlot\Config`，日志在 `sdcard\linkSlot\Logs`；
- 封面、元数据、mod、成就包分别放 `sdcard\linkSlot\Fronts`、`Metadata`、`mods`、
  `Achievements`。

首次启动会自动补齐 `sdcard\` 下的目录结构（也可先跑 `slot.exe --init-root sdcard`）。

## 模拟器核心需自备

桌面版随包**没有**模拟器核心：掌机用的是 AArch64 的 `.so`，Windows 需要 `.dll`。
把 Windows 版 libretro 核心按下面的位置放好才能真的开机：

```text
sdcard\System\linkSlot\cores\<核心名>\<核心名>_libretro.dll
```

例如 `mgba\mgba_libretro.dll`、`fceumm\fceumm_libretro.dll`、
`snes9x\snes9x_libretro.dll`。前端也会在 `slot.exe` 同目录（或其 `vendor\` 子目录）
里找 `<核心名>_libretro.dll`；找不到时用内置的模拟核心并提示缺少核心。

## 云同步 CLI

`linksave.exe` 是 LinkSave 的独立命令行（`version`、`sync` / `push` / `pull` /
`status` / `config`、`remote batch`）。`run.bat` 会把 `LINKSAVE_CLI` 指向它，前端里的云同步
就直接调用这个 exe；`sdcard\System\linkSlot\bin\linksave.exe` 是卡根内的同一份引擎。

- 配置：`sdcard\linkSlot\Config\config.toml`，可用 `linkslot.bat config init` 生成模板；
- 卡上的同步必须带 `--profile linkslot --data-dir linkSlot`（前端会自动加），手敲命令
  时不要漏，否则引擎会按它自己的中性默认值读错目录；
- 同步方式两种：WebDAV（`kind = "webdav"`，默认）与自建 `linksave-server`
  （`kind = "http"`，地址填 `http://主机:8788/v1`，Basic 认证）；Web 设置页可直接选类型；
- 密码建议放在环境变量 `LINKSAVE_WEBDAV_PASSWORD` 里；
- 本包内的引擎特性见 `BUILDINFO.toml`：带 `tls-rustls` 时支持 https 的 WebDAV；
  不含 `http-backend` 的引擎只能用 WebDAV。

## 按键对应

键盘按键直接当掌机按键用（`crates/slot/src/input/keys.rs`）：

| 掌机 | 键盘 | 掌机 | 键盘 |
|---|---|---|---|
| 十字键 ↑↓←→ | 方向键 | START | Enter |
| A | Z | SELECT | 右 Shift |
| B | X | MENU（M） | Tab 或反引号 |
| X | C | 音量 +/- | = / - |
| Y | V | 电源（休眠/唤醒） | \ |
| L1 | A | 合盖（休眠/唤醒） | ] |
| R1 | S | L2 | Q |
|  |  | R2 | W |

组合键窗口约 0.6 秒：**按住右 Shift（SELECT），再在 0.6 秒内按另一个键**。

| 操作 | 键盘 |
|---|---|
| 保存即时存档 | 右 Shift + S |
| 读取最新即时存档 | 右 Shift + A |
| 提高 / 降低亮度 | 右 Shift + ↑ / ↓ |
| 降低 / 提高蓝光 | 右 Shift + ← / → |
| 切换色彩校正 | 右 Shift + V |
| 上一个 / 下一个调色板 | 右 Shift + Q / W |
| 下一个 / 上一个着色器 | 右 Shift + Z / X |
| 切换静音 | 右 Shift + = 或 - |
| 连接联机 | 右 Shift + Tab |
| 进入 / 退出文件夹模式 | 按住右 Shift 约 1 秒 |

其他常用操作：

| 操作 | 键盘 |
|---|---|
| 游戏内快进 | 按住 W（双击锁定，再按解除） |
| 游戏内倒带 | 按住 Q（需开启倒带） |
| FC / GB / GBC 画面切换 | A = 拉伸铺满，S = 原始比例 |
| SFC / MD 画面切换 | 右 Shift + Q / W |
| 游戏菜单（M） | Tab 或反引号 |
| 长按 M 约 1 秒退出游戏 | 按住 Tab 或反引号 |
| 主界面长按 A 从头开始 | 按住 Z 约 0.5 秒 |

手柄（Xbox 类，走 SDL/gilrs）也能直接玩：

| 手柄 | 掌机 |
|---|---|
| 十字键 / 左摇杆 | 十字键 |
| A（南） | B |
| B（东） | A |
| X（西） | Y |
| Y（北） | X |
| LB / RB | L1 / R1 |
| LT / RT | L2 / R2 |
| Back / Start / Guide | SELECT / START / MENU |

注意：窗口只能用右上角 × 关闭；当前没有 Esc 退出或 F11 全屏的热键（窗口尺寸用
环境变量 `SLOT_WINDOW=宽x高` 指定）。

## 与掌机版的差异

- 没有 Wi-Fi 管理、自动关机、真实电源与卡修复逻辑，电池为模拟值；
- 联机默认走本机 LAN 回环，两台 PC 也可以互连；
- Web 管理服务器用本机局域网地址，离线时回退 `127.0.0.1`；
- 窗口尺寸可用环境变量 `SLOT_WINDOW=<宽>x<高>` 覆盖，`SLOT_SILENT=1` 关闭音频。

## 版本与许可证

- `BUILDINFO.toml`：本次构建的版本、commit、构建日期与特性；
- `sdcard\linkSlot\version.json`：包内文件清单（与 SD 卡包同一格式）；
- `licenses\`：本项目与第三方组件的许可证文本；
- `CHANGELOG.md` / `README-ZH-CN.md`：更新说明与完整文档。

本程序为 GPL-3.0-or-later 自由软件，详见 `licenses\slot-GPL-3.0.txt`。
'@
$readme = $readme.Replace('__VERSION__', $version)
Write-Utf8 (Join-Path $outDir 'README-WINDOWS.md') $readme

# ---------- 4/5 冒烟：建卡根 + 版本自述 ----------
Say '4/5 冒烟测试'
$prevRoot = $env:SLOT_ROOT
$env:SLOT_ROOT = (Join-Path $outDir 'sdcard')
& (Join-Path $outDir 'slot.exe') --init-root (Join-Path $outDir 'sdcard')
if ($LASTEXITCODE -ne 0) { throw "slot.exe --init-root 失败（exit $LASTEXITCODE）" }
foreach ($d in 'Games\GBA', 'linkSlot\Config', 'linkSlot\Logs', 'System\linkSlot\bin', 'System\linkSlot\cores') {
    if (-not (Test-Path (Join-Path $outDir "sdcard\$d"))) { throw "卡根缺少 $d" }
}
$engineOut = (& (Join-Path $outDir 'linksave.exe') version --json 2>&1 | Out-String).Trim()
Say "linksave.exe version --json -> $engineOut"
if ($engineOut -notmatch '"protocol":1' -or $engineOut -notmatch '"profile"' -or $engineOut -notmatch '"data-dir"') {
    throw "linksave.exe 不是 LinkSave ≥ 0.0.3（需要 protocol 1 + profile + data-dir）：$engineOut"
}
if ($engineOut -notmatch '"http-backend"') {
    Warn 'linksave.exe 不含 http-backend（LinkSave < 0.0.4）：Web 端的「LinkSave 服务器」同步在桌面上不可用'
}
if ($engineOut -notmatch '"state-format"') {
    Warn 'linksave.exe 不含 state-format（LinkSave < 0.0.6）：即时存档不按核心构建分 lane，走默认私有 lane'
}
if ($engineOut -notmatch '"s3-backend"') {
    Warn 'linksave.exe 不含 s3-backend（LinkSave < 0.0.9）：无法使用 S3 兼容对象存储同步'
}
if ($prevRoot) { $env:SLOT_ROOT = $prevRoot } else { Remove-Item Env:\SLOT_ROOT -ErrorAction SilentlyContinue }

# ---------- 5/5 version.json 与可选 zip ----------
Say '5/5 version.json / 打包'
if ($python) {
    & $python 'build/version_json.py' --dir (Join-Path $outDir 'sdcard') `
        --version $version --commit $hash --upstream 'slot-1.6.0' --build-date $buildDate
    if ($LASTEXITCODE -ne 0) { Warn 'version.json 生成失败' }
    if ($Zip) {
        # 注意：PowerShell 变量名不区分大小写，局部名不能叫 $zip（会撞上 -Zip 开关）。
        $zipName = "linkslot-$version.$tag-windows.zip"
        $zipPath = Join-Path $root ("artifacts\" + $zipName)
        & $python 'build/package.py' --dir $outDir --out $zipPath
        if ($LASTEXITCODE -ne 0) {
            Warn 'zip 打包失败'
        } else {
            $counterDir = Split-Path -Parent $counterFile
            if (-not (Test-Path $counterDir)) { New-Item -ItemType Directory -Force -Path $counterDir | Out-Null }
            Set-Content -LiteralPath $counterFile -Value ("{0} {1}" -f $version, $build) -Encoding ascii
            Say "已打包 $zipPath"
            Say ("    下次构建号 {0:D3}" -f ($build + 1))
        }
    }
} else {
    Warn '跳过 version.json 与 zip（无 python）'
}

$sizeSlot = (Get-Item (Join-Path $outDir 'slot.exe')).Length
$sizeCli = (Get-Item (Join-Path $outDir 'linksave.exe')).Length
Say "完成：$outDir"
Write-Host ("  slot.exe {0:N1} MB · linksave.exe {1:N1} MB" -f ($sizeSlot / 1MB), ($sizeCli / 1MB))
