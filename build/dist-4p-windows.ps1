# Windows PC 四开包。
#
#   powershell -ExecutionPolicy Bypass -File build\dist-4p-windows.ps1
#   powershell -ExecutionPolicy Bypass -File build\dist-4p-windows.ps1 -NoBuild
#
# 产物：artifacts\linkslot-<版本>.<构建号>-4p-windows.zip
#   版本    取 Cargo.toml 的 workspace version，不因 PC 包而变化；
#   构建号  读 dist\pc-build.txt，同一版本内 +1（001、002…）；版本变化时重置为 001。
#
# 包内容：slot.exe + fceumm 核心 + FC 卡带 + sdcard 模板 + 一键四开脚本 +
#         VC 运行库 + 许可证。

param(
    [string]$Rom = '',
    [string[]]$ExtraRoms = @(),
    [string]$Core = 'target\debug\fceumm_libretro.dll',
    [string]$Staging = 'dist\linkslot-4p',
    [switch]$NoBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw '无法从 Cargo.toml 读取版本' }

# 构建号随基础版本走：同一个版本内递增，版本号一变就从 001 重新开始。
# dist\pc-build.txt 记两列："<版本> <构建号>"。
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
New-Item -ItemType Directory -Force -Path (Join-Path $root 'dist') | Out-Null

Write-Host "==> 基础版本 $version · 构建号 $tag"

if (-not $NoBuild) {
    Write-Host '==> cargo build --release -p slot'
    cargo build --release -p slot
    if ($LASTEXITCODE -ne 0) { throw 'slot 构建失败' }
}

$exe = Join-Path $root 'target\release\slot.exe'
if (-not (Test-Path $exe)) { throw "缺少 $exe" }
if (-not (Test-Path (Join-Path $root $Core))) { throw "缺少核心 $Core" }

if (-not $Rom) {
    $found = Get-ChildItem 'tmp\win4\root1\Games\FC' -Filter *.nes -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $found) { throw '找不到默认 ROM，请用 -Rom 指定' }
    $Rom = $found.FullName
}
if (-not (Test-Path -LiteralPath $Rom)) { throw "缺少 ROM $Rom" }

$out = Join-Path $root $Staging
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force -Path $out | Out-Null

Copy-Item $exe (Join-Path $out 'slot.exe')
Copy-Item -LiteralPath $Rom (Join-Path $out 'fceumm-rom.nes') -ErrorAction SilentlyContinue
$sd = Join-Path $out 'sdcard'
New-Item -ItemType Directory -Force -Path (Join-Path $sd 'Games\FC'), (Join-Path $sd 'System\linkSlot\cores\fceumm'), (Join-Path $sd 'linkSlot\Config') | Out-Null
Copy-Item -LiteralPath $Rom (Join-Path $sd 'Games\FC')
foreach ($extra in $ExtraRoms) {
    if (-not (Test-Path -LiteralPath $extra)) { throw "缺少额外 ROM $extra" }
    Copy-Item -LiteralPath $extra (Join-Path $sd 'Games\FC')
}
Copy-Item (Join-Path $root $Core) (Join-Path $sd 'System\linkSlot\cores\fceumm\fceumm_libretro.dll')
Copy-Item (Join-Path $root $Core) (Join-Path $out 'fceumm_libretro.dll')
Remove-Item (Join-Path $out 'fceumm-rom.nes') -Force -ErrorAction SilentlyContinue

$stem = [System.IO.Path]::GetFileNameWithoutExtension($Rom)
$utf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $sd 'linkSlot\Config\last-run.txt'), "cart=$stem`r`nlinked=0`r`n", $utf8)
[System.IO.File]::WriteAllText((Join-Path $sd 'linkSlot\Config\device_name.txt'), "PC1`r`n", $utf8)
# 测试包默认开 debug 日志，联机过程的问题才能从日志里看出来。
[System.IO.File]::WriteAllText((Join-Path $sd 'linkSlot\Config\log_level.txt'), "debug`r`n", $utf8)

Copy-Item 'build\4p\start-4p.ps1' $out
Copy-Item 'build\4p\start-4p.bat' $out
Copy-Item 'build\4p\collect-logs.ps1' $out
Copy-Item 'build\4p\collect-logs.bat' $out
Copy-Item 'build\4p\README-四开.txt' $out

New-Item -ItemType Directory -Force -Path (Join-Path $out 'licenses') | Out-Null
Copy-Item 'LICENSE' (Join-Path $out 'licenses\slot-GPL-3.0.txt') -ErrorAction SilentlyContinue
Copy-Item 'NOTICE' (Join-Path $out 'licenses\NOTICE.txt') -ErrorAction SilentlyContinue

$crt = Get-ChildItem 'C:\Program Files*\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64' -Directory -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending |
    ForEach-Object { Get-ChildItem $_.FullName -Recurse -Filter 'vcruntime140.dll' -ErrorAction SilentlyContinue } |
    Select-Object -First 1
if ($crt) {
    foreach ($dll in 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'concrt140.dll') {
        $src = Join-Path $crt.DirectoryName $dll
        if (Test-Path $src) { Copy-Item $src $out -Force }
    }
}

$commit = (& git rev-parse --short=7 HEAD).Trim()
$info = "[build]`r`nversion = `"$version`"`r`nbuild = $build`r`ncommit = `"$commit`"`r`ndate = `"$((Get-Date).ToString('yyyy-MM-dd'))`"`r`nkind = `"four-window package`"`r`n"
[System.IO.File]::WriteAllText((Join-Path $out 'BUILDINFO.toml'), $info, $utf8)

$name = "linkslot-$version.$tag-4p-windows.zip"
$zip = Join-Path $root ("artifacts\" + $name)
New-Item -ItemType Directory -Force -Path (Join-Path $root 'artifacts') | Out-Null
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip -CompressionLevel Optimal

Set-Content -LiteralPath $counterFile -Value ("{0} {1}" -f $version, $build) -Encoding ascii

Write-Host ("==> {0}" -f $zip)
Write-Host ("    下次构建号 {0:D3}" -f ($build + 1))
