$ErrorActionPreference = 'Stop'

# 一键收集四开日志：把每个实例的联机日志、主机状态、配置和版本信息
# 打包成一个 zip，方便直接发出去排查。
# 不会结束正在运行的实例。

$base = $PSScriptRoot
$instances = Join-Path $base 'instances'
$stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
$out = Join-Path $base ("linkSlot-4p-logs-{0}.zip" -f $stamp)
$work = Join-Path $env:TEMP ("linkslot-logs-{0}" -f $stamp)

if (-not (Test-Path $instances)) {
    Write-Host "没有找到 instances 目录：$instances"
    Write-Host "请先运行 start-4p.bat 至少一次。"
    exit 1
}

New-Item -ItemType Directory -Force -Path $work | Out-Null

# 版本与构建信息
$buildInfo = Join-Path $base 'BUILDINFO.toml'
if (Test-Path $buildInfo) { Copy-Item $buildInfo (Join-Path $work 'BUILDINFO.toml') }
"collected = $((Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))" |
    Out-File -FilePath (Join-Path $work 'COLLECTED.txt') -Encoding utf8
"os = $([System.Environment]::OSVersion.VersionString)" |
    Add-Content (Join-Path $work 'COLLECTED.txt')

foreach ($i in 1..4) {
    $src = Join-Path $instances ("PC{0}" -f $i)
    if (-not (Test-Path $src)) { continue }
    $dst = Join-Path $work ("PC{0}" -f $i)
    New-Item -ItemType Directory -Force -Path $dst | Out-Null

    # 主机状态追踪（定位“主机停在旧画面”的关键）
    foreach ($name in 'host_trace.log', 'input_probe.log') {
        $f = Join-Path $src $name
        if (Test-Path $f) { Copy-Item $f $dst }
    }

    # 联机日志与库扫描日志
    $logs = Join-Path $src 'linkSlot\Logs'
    if (Test-Path $logs) {
        New-Item -ItemType Directory -Force -Path (Join-Path $dst 'Logs') | Out-Null
        Get-ChildItem $logs -File -Filter *.log -ErrorAction SilentlyContinue |
            ForEach-Object { Copy-Item $_.FullName (Join-Path $dst 'Logs') }
    }

    # 配置：只带能说明身份和状态的小文件
    $cfg = Join-Path $src 'linkSlot\Config'
    if (Test-Path $cfg) {
        New-Item -ItemType Directory -Force -Path (Join-Path $dst 'Config') | Out-Null
        foreach ($name in 'device_name.txt', 'last-run.txt', 'log_level.txt', 'video_mode.txt') {
            $f = Join-Path $cfg $name
            if (Test-Path $f) { Copy-Item $f (Join-Path $dst 'Config') }
        }
    }
}

if (Test-Path $out) { Remove-Item -Force $out }
Compress-Archive -Path (Join-Path $work '*') -DestinationPath $out -CompressionLevel Optimal
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue

Write-Host ''
Write-Host "已收集到："
Write-Host "  $out"
Write-Host ''
Write-Host '把这个 zip 发出来即可。'
Start-Sleep -Seconds 1
