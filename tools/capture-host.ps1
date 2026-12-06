<#
.SYNOPSIS
  Launch the Windows host build at a given canvas size, capture its window, close it.

.DESCRIPTION
  Used for reviewing the three v1.2.0 canvases without hardware. The host build paints its
  frame with GDI, so PrintWindow(PW_RENDERFULLCONTENT) captures it even when occluded.

  Run with an execution-policy bypass, for example:
    powershell -ExecutionPolicy Bypass -File tools/capture-host.ps1 -Canvas 720x720 -Out artifacts/host-square.png

  The capture shows whatever screen the app is on. With one cart in the card root the app
  auto-plays it (game picture); a clean card (no linkSlot/Config) and two carts stay on the shelf.
#>
param(
    [string]$Canvas = "720x720",
    [string]$Out = "artifacts/host.png",
    [string]$Root = "tmp/host-card",
    [int]$WaitSeconds = 7
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $repo

# A minimal card with two carts so the shelf (not the auto-played game) is on screen.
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
    Start-Sleep -Seconds $WaitSeconds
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
