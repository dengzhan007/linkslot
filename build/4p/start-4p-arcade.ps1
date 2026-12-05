$ErrorActionPreference = 'Stop'

# 窗口查找/摆放的细节见 SlotWin.ps1：不能用 MainWindowHandle（会拿到 winit 的
# 16x16 辅助窗口），尺寸也要按“客户区”算而不是外框。
. (Join-Path $PSScriptRoot 'SlotWin.ps1')

$base = $PSScriptRoot
$exe = Join-Path $base 'slot.exe'
$template = Join-Path $base 'sdcard'
$instances = Join-Path $base 'instances'
$names = @('P1 主机', 'P2 副机', 'P3 副机', 'P4 副机')
$clientW = 480
$clientH = 320
$gap = 0

if (-not (Test-Path $exe)) { throw "缺少 slot.exe：$exe" }
if (-not (Test-Path $template)) { throw "缺少 sdcard 模板：$template" }

Write-Host '==> 关闭旧的 slot 实例'
Get-Process -Name slot -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 700

New-Item -ItemType Directory -Force -Path $instances | Out-Null

$pids = @(0, 0, 0, 0)
for ($i = 1; $i -le 4; $i++) {
  $root = Join-Path $instances ("PC{0}" -f $i)
  # 每次启动都从模板重铺，保证四台从同一起点开机。
  if (Test-Path $root) { Remove-Item -Recurse -Force $root }
  Copy-Item -Recurse -LiteralPath $template -Destination $root
  $cfg = Join-Path $root 'linkSlot\Config'
  New-Item -ItemType Directory -Force -Path $cfg | Out-Null
  [System.IO.File]::WriteAllText((Join-Path $cfg 'device_name.txt'), ("PC{0}`r`n" -f $i), (New-Object System.Text.UTF8Encoding($false)))

  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $exe
  $psi.WorkingDirectory = $base
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.EnvironmentVariables['SLOT_ROOT'] = $root
  $psi.EnvironmentVariables['SLOT_WINDOW'] = ("{0}x{1}" -f $clientW, $clientH)
  $psi.EnvironmentVariables['SLOT_SILENT'] = '1'
  $p = [System.Diagnostics.Process]::Start($psi)
  $pids[$i - 1] = [uint32]$p.Id
  Write-Host ("    P{0} 启动 (pid {1})" -f $i, $p.Id)
}

# 等四个真正的窗口都出现。GameWindow 会跳过 winit 的辅助窗口，所以不会像
# MainWindowHandle 那样拿到 16x16 的占位窗。
$deadline = (Get-Date).AddSeconds(30)
$handles = @([IntPtr]::Zero, [IntPtr]::Zero, [IntPtr]::Zero, [IntPtr]::Zero)
for ($i = 0; $i -lt 4; $i++) {
  while ([SlotWin]::GameWindow($pids[$i]) -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 100
  }
  $handles[$i] = [SlotWin]::GameWindow($pids[$i])
  if ($handles[$i] -eq [IntPtr]::Zero) { throw ("P{0} 没有窗口" -f ($i + 1)) }
}

function Set-Layout {
  param([IntPtr[]]$Handles, [uint32[]]$Pids, [string[]]$Names)
  # 用当前窗口的边框差值，把“客户区 480x320”换算成外框尺寸后再摆位。
  foreach ($h in $Handles) { [SlotWin]::Thin($h) }
  Start-Sleep -Milliseconds 250
  $vw = 0
  $vh = 0
  $offL = 0
  $offT = 0
  [void][SlotWin]::VisibleSize($Handles[0], [ref]$vw, [ref]$vh, [ref]$offL, [ref]$offT)
  # 按可见外框铺：相邻窗口的可见边缘直接相接（Win10 的隐形边不再算成空隙）。
  $pitchX = $vw
  $pitchY = $vh
  for ($i = 0; $i -lt 4; $i++) {
    $col = $i % 2
    $row = [math]::Floor($i / 2)
    $x = 10 + $col * $pitchX
    $y = 10 + $row * $pitchY
    [void][SlotWin]::PlaceVisible($Handles[$i], ("linkSlot {0}" -f $Names[$i]), [int]$x, [int]$y, $clientW, $clientH)
  }
}

# winit 建窗后再写一次标题/尺寸的时序很难完全避免；先摆一遍，稳定后按进程
# 重新取一次句柄再摆一遍，四个窗口最终保持同一客户区尺寸、同一网格。
Set-Layout -Handles $handles -Pids $pids -Names $names
Start-Sleep -Milliseconds 1200
for ($i = 0; $i -lt 4; $i++) {
  $h = [SlotWin]::GameWindow($pids[$i])
  if ($h -ne [IntPtr]::Zero) { $handles[$i] = $h }
}
Set-Layout -Handles $handles -Pids $pids -Names $names
[void][SlotWin]::SetForegroundWindow($handles[0])

# 四开期间的 1/2/3/4 热键：隐藏窗口里跑一个宿主，按下去把 P1..P4 提到前台；
# 四个实例都退出后宿主自己结束，键也随之释放，平时不占用。
$hotkeys = Join-Path $PSScriptRoot 'SlotHotkeys.ps1'
try {
  Start-Process -FilePath 'powershell.exe' -WindowStyle Hidden -ArgumentList @(
    '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$hotkeys`"", '-Pids', ($pids -join ',')
  ) | Out-Null
  Write-Host '热键 1/2/3/4 已启用：分别把 P1/P2/P3/P4 提到前台（四开全部退出后自动失效）。'
} catch {
  Write-Warning "热键没有启动：$($_.Exception.Message)"
}

Write-Host ''
Write-Host '四开已启动：P1 主机在左上，P2 右上，P3 左下，P4 右下。'
Write-Host ''
Write-Host '操作顺序（四台窗口都要先进入游戏）：'
Write-Host '  1) 每台：进入街机柜（包内唯一一块板）-> 按 A 插板 -> 等画面出现'
Write-Host '  2) 每台：按 Enter（投币 / START）开局'
Write-Host '  3) P1：Tab 打开菜单 -> 下、下、下 到「联机」-> A -> 按 X 切到「4 人」-> A 创建房间'
Write-Host '  4) P2/P3/P4：Tab -> 下、下、下 -> A -> 按 ← 选「加入」-> A'
Write-Host '  5) 每台副机在房间页按 A 准备；主机再按 A 开始，四台进入同一局'
Write-Host ''
Write-Host '注：副机必须按 A 准备，主机才会开始（和 FC 四人房一致）。'
Start-Sleep -Seconds 2
