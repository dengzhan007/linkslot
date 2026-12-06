# 把街机 ROM 按人数分类到子文件夹（2P / 3P / 4P）。
#
# 人数来自项目的联机白名单（crates/slot-store/src/arcade_link.rs），
# 未收录的 set 会放进「未分类」，不会猜。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\classify-arcade-roms.ps1 `
#       -Folder "D:\gameroms\66SLOT前端街机游戏包\gamegood\Games\ARCADE"
#
# 可加 -WhatIf 只看计划不移动。移动会写一份 分类清单.csv 到上级目录。

param(
    [Parameter(Mandatory = $true)][string]$Folder,
    [string]$NeogeoFolder = '',
    [switch]$WhatIf
)

$ErrorActionPreference = 'Stop'

$whitelist = Join-Path $PSScriptRoot '..\crates\slot-store\src\arcade_link.rs'
if (-not (Test-Path $whitelist)) {
    $whitelist = 'D:\workspace\linkslot\crates\slot-store\src\arcade_link.rs'
}
if (-not (Test-Path $whitelist)) {
    throw "找不到白名单：$whitelist"
}

$players = @{}
foreach ($line in (Get-Content -LiteralPath $whitelist -Encoding UTF8)) {
    if ($line -match '^\s*\("([a-z0-9_]+)",\s*entry\((\d)\)\),') {
        $players[$Matches[1]] = [int]$Matches[2]
    }
}

if (-not (Test-Path $Folder)) { throw "找不到目录：$Folder" }

$rows = @()
$buckets = @{}
foreach ($zip in (Get-ChildItem $Folder -Filter '*.zip' -File)) {
    $stem = $zip.BaseName
    $count = if ($players.ContainsKey($stem)) { $players[$stem] } else { 0 }
    $bucket = if ($count -gt 0) { '{0}P' -f $count } else { '未分类' }
    if (-not $buckets.ContainsKey($bucket)) { $buckets[$bucket] = 0 }
    $buckets[$bucket]++
    $rows += [pscustomobject]@{
        平台   = Split-Path (Split-Path $Folder -Parent) -Leaf
        人数   = $count
        分类   = $bucket
        文件   = $zip.Name
        MB     = [math]::Round($zip.Length / 1MB, 1)
        _source = $zip.FullName
    }
    if (-not $WhatIf) {
        $dest = Join-Path $Folder $bucket
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Move-Item -LiteralPath $zip.FullName -Destination $dest -Force
    }
}

# NeoGeo 硬件就是双人，整包归到 2P。
if ($NeogeoFolder -and (Test-Path $NeogeoFolder)) {
    foreach ($zip in (Get-ChildItem $NeogeoFolder -Filter '*.zip' -File)) {
        if (-not $buckets.ContainsKey('2P')) { $buckets['2P'] = 0 }
        $buckets['2P']++
        $rows += [pscustomobject]@{
            平台   = 'NEOGEO'
            人数   = 2
            分类   = '2P'
            文件   = $zip.Name
            MB     = [math]::Round($zip.Length / 1MB, 1)
            _source = $zip.FullName
        }
        if (-not $WhatIf) {
            $dest = Join-Path $NeogeoFolder '2P'
            New-Item -ItemType Directory -Force -Path $dest | Out-Null
            Move-Item -LiteralPath $zip.FullName -Destination $dest -Force
        }
    }
}

$manifest = Join-Path (Split-Path $Folder -Parent) '分类清单.csv'
if (-not $WhatIf -and $rows.Count -gt 0) {
    $rows | Select-Object 平台, 人数, 分类, 文件, MB |
        Sort-Object 平台, 人数, 文件 |
        Export-Csv -LiteralPath $manifest -NoTypeInformation -Encoding UTF8
}

Write-Host ''
if ($WhatIf) { Write-Host '（预览模式，没有移动任何文件）' }
$buckets.GetEnumerator() | Sort-Object Name | ForEach-Object {
    Write-Host ('  {0}: {1} 个' -f $_.Key, $_.Value)
}
if (-not $WhatIf) {
    Write-Host ''
    Write-Host "清单：$manifest"
}
