# 构建 linkslot-fileserver.exe 到仓库 artifacts 目录
# 用法：在本目录执行  .\build.ps1
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$out = Join-Path $repoRoot "artifacts\linkslot-fileserver.exe"

$env:CGO_ENABLED = "0"
Push-Location $PSScriptRoot
try {
    go build -buildvcs=false -trimpath -ldflags "-s -w" -o $out .
    if ($LASTEXITCODE -ne 0) { throw "go build 失败 (exit $LASTEXITCODE)" }
    Get-Item $out | Select-Object FullName, Length, LastWriteTime
} finally {
    Pop-Location
}
