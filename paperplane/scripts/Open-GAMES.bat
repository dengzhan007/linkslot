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
  "$diskObj = Get-Disk -Number $disk;" ^
  "$parts = @(Get-Partition -DiskNumber $disk);" ^
  "$games = $parts | Where-Object { $v = $_ | Get-Volume -ErrorAction SilentlyContinue; $v -and $v.FileSystemLabel -eq 'GAMES' } | Select-Object -First 1;" ^
  "if (-not $games) { $games = $parts | Where-Object { $_.PartitionNumber -ne $boot.PartitionNumber -and $_.MbrType -in @(11, 12) } | Sort-Object Size -Descending | Select-Object -First 1 };" ^
  "if (-not $games) {" ^
  "  $free = [int64]$diskObj.LargestFreeExtent;" ^
  "  if ($parts.Count -eq 3 -and $free -ge 536870912) {" ^
  "    if ($free -gt 34359738368) {" ^
  "      Write-Host 'This TF card has >32 GB free space. Windows cannot format >32 GB FAT32 natively.' -ForegroundColor Yellow;" ^
  "      Write-Host 'Please insert the card into the handheld and boot once to auto-create GAMES, then run Open-GAMES.bat again.' -ForegroundColor Yellow;" ^
  "      exit 2" ^
  "    };" ^
  "    Write-Host 'Freshly flashed card detected: creating and formatting GAMES (FAT32)...' -ForegroundColor Cyan;" ^
  "    @('select disk ' + $disk, 'create partition primary', 'format fs=fat32 quick label=GAMES', 'assign') | diskpart | Out-Null;" ^
  "    Start-Sleep -Seconds 1;" ^
  "    $parts = @(Get-Partition -DiskNumber $disk);" ^
  "    $games = $parts | Where-Object { $v = $_ | Get-Volume -ErrorAction SilentlyContinue; $v -and $v.FileSystemLabel -eq 'GAMES' } | Select-Object -First 1;" ^
  "    if (-not $games) { $games = $parts | Where-Object { $_.PartitionNumber -ne $boot.PartitionNumber -and $_.MbrType -in @(11, 12) } | Sort-Object Size -Descending | Select-Object -First 1 }" ^
  "  };" ^
  "  if (-not $games) {" ^
  "    Write-Host 'GAMES partition not found yet. Boot the handheld once with this TF card first, then run Open-GAMES.bat again.' -ForegroundColor Yellow;" ^
  "    exit 2" ^
  "  }" ^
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
  "$gamesRoot = $ltr + ':\';" ^
  "$tarPath = $env:BOOT_DRV + '\linkslot.tar';" ^
  "$launchSh = Join-Path $gamesRoot 'System\linkSlot\shell\launch.sh';" ^
  "if ((Test-Path $tarPath) -and -not (Test-Path $launchSh)) {" ^
  "  Write-Host ('Initializing linkSlot files on ' + $gamesRoot + '...') -ForegroundColor Cyan;" ^
  "  & tar.exe -xf $tarPath -C $gamesRoot;" ^
  "  foreach ($d in @('BIOS','BoxFronts','Cheats','Games','Games\GBA','Games\GB','Games\GBC','Games\FC','Games\SFC','Games\MD','Labels','Saves','Screenshots','States','Wallpapers')) {" ^
  "    New-Item -ItemType Directory -Path (Join-Path $gamesRoot $d) -Force | Out-Null" ^
  "  };" ^
  "  Write-Host 'TF card preparation complete! You can copy ROMs into Games\<Platform> now.' -ForegroundColor Green" ^
  "};" ^
  "Write-Host ('GAMES is ready at ' + $gamesRoot) -ForegroundColor Green;" ^
  "Start-Process explorer.exe $gamesRoot"

if %errorlevel% neq 0 (
    echo.
    pause
)
