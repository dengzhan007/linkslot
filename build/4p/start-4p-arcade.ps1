$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SlotWin {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool SetWindowText(IntPtr h, string text);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
}
'@

$base = $PSScriptRoot
$exe = Join-Path $base 'slot.exe'
$template = Join-Path $base 'sdcard'
$instances = Join-Path $base 'instances'
$names = @('P1 主机', 'P2 副机', 'P3 副机', 'P4 副机')
$xs = @(10, 500, 10, 500)
$ys = @(10, 10, 350, 350)

if (-not (Test-Path $exe)) { throw "缺少 slot.exe：$exe" }
if (-not (Test-Path $template)) { throw "缺少 sdcard 模板：$template" }

Write-Host '==> 关闭旧的 slot 实例'
Get-Process -Name slot -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 700

New-Item -ItemType Directory -Force -Path $instances | Out-Null

$handles = @()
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
  $psi.EnvironmentVariables['SLOT_WINDOW'] = '480x320'
  $psi.EnvironmentVariables['SLOT_SILENT'] = '1'
  $p = [System.Diagnostics.Process]::Start($psi)

  $h = [IntPtr]::Zero
  for ($n = 0; $n -lt 300; $n++) {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    $h = $p.MainWindowHandle
    if ($h -ne [IntPtr]::Zero) { break }
  }
  if ($h -eq [IntPtr]::Zero) { throw ("P{0} 没有窗口" -f $i) }

  [SlotWin]::SetWindowText($h, ("linkSlot {0}" -f $names[$i - 1])) | Out-Null
  [SlotWin]::ShowWindow($h, 5) | Out-Null
  [SlotWin]::SetWindowPos($h, [IntPtr]::Zero, $xs[$i - 1], $ys[$i - 1], 480, 320, 0x0044) | Out-Null
  $handles += $h
  Write-Host ("    P{0} 启动 (pid {1})" -f $i, $p.Id)
}

[SlotWin]::SetForegroundWindow($handles[0]) | Out-Null
Start-Sleep -Milliseconds 500
for ($i = 1; $i -le 4; $i++) {
  $h = $handles[$i - 1]
  [SlotWin]::SetWindowText($h, ("linkSlot {0}" -f $names[$i - 1])) | Out-Null
  [SlotWin]::SetWindowPos($h, [IntPtr]::Zero, $xs[$i - 1], $ys[$i - 1], 480, 320, 0x0044) | Out-Null
}

Write-Host ''
Write-Host '四开已启动：P1 主机在左上，P2 右上，P3 左下，P4 右下。'
Write-Host ''
Write-Host '操作顺序（四台窗口都要先进入游戏）：'
Write-Host '  1) 每台：进入街机柜（只有一块板：三国战记）-> 按 A 插板 -> 等画面出现'
Write-Host '  2) 每台：按 Enter（投币 / START）开局'
Write-Host '  3) P1：Tab 打开菜单 -> 下、下、下 到「联机」-> A -> 按 X 切到「4 人」-> A 创建房间'
Write-Host '  4) P2/P3/P4：Tab -> 下、下、下 -> A -> 按 ← 选「加入」-> A'
Write-Host '  5) 每台副机在房间页按 A 准备；主机再按 A 开始，四台进入同一局'
Write-Host ''
Write-Host '注：副机必须按 A 准备，主机才会开始（和 FC 四人房一致）。'
Start-Sleep -Seconds 2
