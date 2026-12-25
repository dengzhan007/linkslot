@echo off
setlocal
set "SCRIPT_PATH=%~f0"
set "BOOT_DRV=%~d0"
set "BOOT_LTR=%BOOT_DRV::=%"

net session >nul 2>&1
if %errorlevel% neq 0 (
    powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath $env:SCRIPT_PATH -Verb RunAs"
    exit /b
)

powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$ErrorActionPreference = 'Stop';" ^
  "$boot = Get-Partition -DriveLetter $env:BOOT_LTR;" ^
  "$disk = $boot.DiskNumber;" ^
  "$parts = @(Get-Partition -DiskNumber $disk);" ^
  "$games = $parts | Where-Object { $v = $_ | Get-Volume -ErrorAction SilentlyContinue; $v -and $v.FileSystemLabel -eq 'GAMES' } | Select-Object -First 1;" ^
  "if (-not $games) { $games = $parts | Where-Object { $_.PartitionNumber -ne $boot.PartitionNumber -and $_.MbrType -in @(11, 12) } | Sort-Object Size -Descending | Select-Object -First 1 };" ^
  "if (-not $games) {" ^
  "  Write-Host 'GAMES partition not found yet. Boot the handheld once with this TF card first, then run Open-GAMES.bat again.' -ForegroundColor Yellow;" ^
  "  exit 2" ^
  "};" ^
  "if (-not $games.DriveLetter -or [int]$games.DriveLetter -eq 0) {" ^
  "  try { Add-PartitionAccessPath -DiskNumber $disk -PartitionNumber $games.PartitionNumber -AssignDriveLetter } catch {" ^
  "    @('select disk ' + $disk, 'select partition ' + $games.PartitionNumber, 'assign') | diskpart | Out-Null" ^
  "  };" ^
  "  Start-Sleep -Milliseconds 500;" ^
  "  $games = Get-Partition -DiskNumber $disk -PartitionNumber $games.PartitionNumber" ^
  "};" ^
  "$ltr = $games.DriveLetter;" ^
  "if (-not $ltr -or [int]$ltr -eq 0) {" ^
  "  Write-Host 'Failed to assign a drive letter. Please open Disk Management and assign a letter to GAMES manually.' -ForegroundColor Red;" ^
  "  exit 1" ^
  "};" ^
  "Write-Host ('GAMES is ready at ' + $ltr + ':\') -ForegroundColor Green;" ^
  "Start-Process explorer.exe ($ltr + ':\')"

if %errorlevel% neq 0 (
    echo.
    pause
)
