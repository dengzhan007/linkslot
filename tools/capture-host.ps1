<#
.SYNOPSIS
  Launch the Windows host build at a given canvas, replay an input script, capture the window, close it.

.DESCRIPTION
  This is the "virtual handheld screen": the host build renders the real canvas/UI stack into a
  window, and PrintWindow captures the exact frame (the host paints it with GDI, so an occluded
  window still captures).

  -Canvas   canvas to render: 720x480 | 640x480 | 720x720
  -Script   optional `SLOT_SCRIPT` input replay, e.g. "tap:Menu@6000;tap:Down@6600"
            (times in ms from the first frame; tap = down + up 120 ms later)
  -Wait     seconds to wait before capturing
  -Out      output PNG path (relative to the repo root)

  Run with an execution-policy bypass, e.g.:
    powershell -ExecutionPolicy Bypass -File tools/capture-host.ps1 -Canvas 720x720 -Script "tap:Menu@6000" -Wait 8 -Out artifacts/quick-square.png
#>
param(
    [string]$Canvas = "720x720",
    [string]$Out = "artifacts/host.png",
    [string]$Script = "",
    [int]$Wait = 7,
    [string]$Root = "tmp/host-card"
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $repo

# Two minimal carts so the shelf shows (one cart auto-plays instead).
$games = Join-Path $repo "tmp/host-card/Games/GBA"
New-Item -ItemType Directory -Force -Path $games | Out-Null
foreach ($stem in "matcha", "oolong") {
    $rom = Join-Path $games "$stem.gba"
    if (Test-Path $rom) { continue }
    $bytes = New-Object byte[] 0x200
    $title = [System.Text.Encoding]::ASCII.GetBytes($stem.ToUpper())
    [Array]::Copy($title, 0, $bytes, 0xA0, $title.Length)
    [System.IO.File]::WriteAllBytes($rom, $bytes)
}

$env:SLOT_ROOT = (Resolve-Path (Join-Path $repo $Root)).Path
$env:SLOT_CANVAS = $Canvas
$env:SLOT_WINDOW = $Canvas
$env:SLOT_SILENT = "1"
if ($Script) { $env:SLOT_SCRIPT = $Script } else { Remove-Item Env:SLOT_SCRIPT -ErrorAction SilentlyContinue }

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SlotCapture {
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
}
"@

$exe = Join-Path $repo "target/debug/slot.exe"
if (-not (Test-Path $exe)) { throw "build it first: cargo build -p slot --bin slot" }
$proc = Start-Process -FilePath $exe -PassThru
try {
    Start-Sleep -Seconds $Wait
    $proc.Refresh()
    $hwnd = $proc.MainWindowHandle
    if ($hwnd -eq [IntPtr]::Zero) { throw "no window yet" }
    $rect = New-Object SlotCapture+RECT
    [SlotCapture]::GetWindowRect($hwnd, [ref]$rect) | Out-Null
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $gfx.GetHdc()
    [SlotCapture]::PrintWindow($hwnd, $hdc, 2) | Out-Null
    $gfx.ReleaseHdc($hdc)
    $gfx.Dispose()
    $path = Join-Path $repo $Out
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    "captured $Out ($w x $h)"
}
finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
}
