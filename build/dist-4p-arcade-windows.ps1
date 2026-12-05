# Windows PC four-window package, arcade variant (one FBNeo set).
#
#   powershell -ExecutionPolicy Bypass -File build\dist-4p-arcade-windows.ps1 `
#       -Rom <set.zip> -Set <set> [-Cover <cover.png>] [-Bios <pgm.zip>] [-NoBuild]
#
# Output: artifacts\linkslot-<version>.<build>-4p-windows.zip
#   version  Cargo.toml workspace version (the PC pack never changes it)
#   build    dist\pc-build.txt, shared with dist-4p-windows.ps1:
#            +1 inside one version, reset to 001 when the version changes.
#
# Package: slot.exe + FBNeo core + one arcade set + its cover + the arcade
#          platform-pack metadata + launchers + VC runtime + licences.
#          -Bios is optional: only PGM (pgm.zip) and a few other boards need one.

param(
    [Parameter(Mandatory = $true)][string]$Rom,
    [string]$Bios = '',
    [string]$Cover = '',
    [string]$Set = 'kov',
    [string]$Core = 'dist\linkslot-4p-arcade\fbneo_libretro.dll',
    [string]$Dat = 'dist\platforms\arcade.dat.json',
    [string]$Titles = 'build\4p\arcade-titles.zh-CN.json',
    [string]$Staging = 'dist\linkslot-4p-arcade-pack',
    [switch]$NoBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'Cannot read the workspace version from Cargo.toml' }

# The counter follows the base version: +1 within one version, 001 after a bump.
$counterFile = Join-Path $root 'dist\pc-build.txt'
$last = 0
if (Test-Path $counterFile) {
    $text = (Get-Content -LiteralPath $counterFile -Raw).Trim()
    if ($text -match '^\d+$') {
        $last = [int]$text
    } elseif ($text -match '^(\S+)\s+(\d+)$') {
        if ($Matches[1] -eq $version) { $last = [int]$Matches[2] }
    }
}
$build = $last + 1
$tag = '{0:D3}' -f $build
New-Item -ItemType Directory -Force -Path (Join-Path $root 'dist') | Out-Null

Write-Host "==> base version $version, build $tag (set $Set)"

foreach ($required in @($Rom, $Dat, $Core, $Titles, 'packs\arcade-neogeo\arcade-link.json')) {
    if (-not (Test-Path -LiteralPath $required)) { throw "Missing $required" }
}
if ($Bios -and -not (Test-Path -LiteralPath $Bios)) { throw "Missing BIOS $Bios" }
if ($Cover -and -not (Test-Path -LiteralPath $Cover)) { throw "Missing cover $Cover" }

if (-not $NoBuild) {
    Write-Host '==> cargo build --release -p slot'
    cargo build --release -p slot
    if ($LASTEXITCODE -ne 0) { throw 'slot build failed' }
}

$exe = Join-Path $root 'target\release\slot.exe'
if (-not (Test-Path $exe)) { throw "Missing $exe" }

$out = Join-Path $root $Staging
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force -Path $out | Out-Null

$sd = Join-Path $out 'sdcard'
$meta = Join-Path $sd 'System\linkSlot\extensions\platforms\arcade-neogeo\metadata'
New-Item -ItemType Directory -Force -Path `
    (Join-Path $sd 'Games\ARCADE'), `
    (Join-Path $sd 'Labels\ARCADE'), `
    (Join-Path $sd 'System\linkSlot\cores\fbneo'), `
    $meta, `
    (Join-Path $sd 'linkSlot\Config\packs') | Out-Null
if ($Bios) {
    New-Item -ItemType Directory -Force -Path (Join-Path $sd 'BIOS\fbneo') | Out-Null
}

Copy-Item $exe (Join-Path $out 'slot.exe')
$romTarget = Join-Path (Join-Path $sd 'Games\ARCADE') ("{0}.zip" -f $Set)
Copy-Item -LiteralPath $Rom -Destination $romTarget
if ($Cover) {
    Copy-Item -LiteralPath $Cover -Destination (Join-Path (Join-Path $sd 'Labels\ARCADE') ("{0}.png" -f $Set))
}
if ($Bios) {
    Copy-Item -LiteralPath $Bios -Destination (Join-Path (Join-Path $sd 'BIOS\fbneo') (Split-Path -Leaf $Bios))
}
Copy-Item -LiteralPath $Core -Destination (Join-Path $sd 'System\linkSlot\cores\fbneo\fbneo_libretro.dll')

Copy-Item -LiteralPath $Dat -Destination (Join-Path $meta 'arcade.dat.json')
Copy-Item -LiteralPath 'packs\arcade-neogeo\arcade-link.json' -Destination (Join-Path $meta 'arcade-link.json')
Copy-Item -LiteralPath $Titles -Destination (Join-Path $meta 'arcade-titles.zh-CN.json')

$record = '[{"kind":"platform","platforms":["arcade"],"cores":["fbneo"],"id":"arcade-neogeo"}]'
$utf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $sd 'linkSlot\Config\packs\installed.json'), $record, $utf8)
[System.IO.File]::WriteAllText((Join-Path $sd 'linkSlot\Config\device_name.txt'), "PC1`r`n", $utf8)
# Test packs log at debug so link problems can be read back.
[System.IO.File]::WriteAllText((Join-Path $sd 'linkSlot\Config\log_level.txt'), "debug`r`n", $utf8)

Copy-Item 'build\4p\SlotWin.ps1' $out
Copy-Item 'build\4p\SlotHotkeys.ps1' $out
Copy-Item 'build\4p\start-4p-arcade.ps1' $out
Copy-Item 'build\4p\start-4p-arcade.bat' $out
Copy-Item 'build\4p\collect-logs.ps1' $out
Copy-Item 'build\4p\collect-logs.bat' $out
Copy-Item 'build\4p\README-街机4人.txt' $out -ErrorAction Stop

New-Item -ItemType Directory -Force -Path (Join-Path $out 'licenses') | Out-Null
Copy-Item 'LICENSE' (Join-Path $out 'licenses\slot-GPL-3.0.txt') -ErrorAction SilentlyContinue
Copy-Item 'NOTICE' (Join-Path $out 'licenses\NOTICE.txt') -ErrorAction SilentlyContinue
Copy-Item 'licenses\fbneo-license.txt' (Join-Path $out 'licenses\fbneo-license.txt') -ErrorAction SilentlyContinue

# VC++ runtime: reuse the FC staging when it is around, else ask Visual Studio.
$vc = @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'concrt140.dll')
$vcSource = $null
$fcStaging = Join-Path $root 'dist\linkslot-4p'
if ((Test-Path (Join-Path $fcStaging 'vcruntime140.dll'))) { $vcSource = $fcStaging }
if (-not $vcSource) {
    $crt = Get-ChildItem 'C:\Program Files*\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64' -Directory -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending |
        ForEach-Object { Get-ChildItem $_.FullName -Recurse -Filter 'vcruntime140.dll' -ErrorAction SilentlyContinue } |
        Select-Object -First 1
    if ($crt) { $vcSource = $crt.DirectoryName }
}
if ($vcSource) {
    foreach ($dll in $vc) {
        $src = Join-Path $vcSource $dll
        if (Test-Path $src) { Copy-Item $src $out -Force }
    }
} else {
    Write-Warning 'VC++ runtime DLLs not found; the package needs the VC++ 2015-2022 x64 runtime installed'
}

$commit = (& 'git' rev-parse --short=7 HEAD 2>$null | Out-String).Trim()
$romHash = (Get-FileHash -LiteralPath $Rom -Algorithm SHA256).Hash.ToLower()
$biosLine = if ($Bios) { "`r`nbios = `"$(Split-Path -Leaf $Bios)`"" } else { '' }
$info = "[build]`r`nversion = `"$version`"`r`nbuild = $build`r`ncommit = `"$commit`"`r`ndate = `"$((Get-Date).ToString('yyyy-MM-dd'))`"`r`nkind = `"four-window arcade package`"`r`nset = `"$Set`"`r`nrom_sha256 = `"$romHash`"$biosLine`r`n"
[System.IO.File]::WriteAllText((Join-Path $out 'BUILDINFO.toml'), $info, $utf8)

$name = "linkslot-$version.$tag-4p-windows.zip"
$zip = Join-Path $root ("artifacts\" + $name)
New-Item -ItemType Directory -Force -Path (Join-Path $root 'artifacts') | Out-Null
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip -CompressionLevel Optimal

Set-Content -LiteralPath $counterFile -Value ("{0} {1}" -f $version, $build) -Encoding ascii

$zipItem = Get-Item $zip
$zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
Write-Host ("==> {0}" -f $zip)
Write-Host ("    {0} bytes  sha256 {1}" -f $zipItem.Length, $zipHash)
Write-Host ("    next build number {0:D3}" -f ($build + 1))
