# Automated functional test of the Windows PC four-open debug package.
#
# Drives the real slot.exe instances with the host's SLOT_SCRIPT QA hook
# (synthetic button events, no desktop input needed), then verifies the app
# traces and debug link logs:
#   pair   : 2-player cable pair
#   room2  : four-seat room with 2 players (host + 1 joiner)
#   room3  : four-seat room with 3 players (host + 2 joiners)
#   room4  : four-seat room with 4 players (host + 3 joiners)
#
# Usage (from anywhere):
#   powershell -NoProfile -ExecutionPolicy Bypass -File build\4p\test-pc4p-modes.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File build\4p\test-pc4p-modes.ps1 -Modes room4
#   powershell -NoProfile -ExecutionPolicy Bypass -File build\4p\test-pc4p-modes.ps1 -PackageDir D:\path\to\extracted-package
#
# Only the slot.exe processes spawned by this run are stopped; existing slot
# processes are reported and left alone (the test aborts if any is running,
# because the link ports 7211/7212 would be in use).

param(
    [string]$Modes = 'all',
    [string]$PackageDir = '',
    [int]$WaitSeconds = 22
)

$ErrorActionPreference = 'Stop'
$scriptRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = Split-Path -Parent (Split-Path -Parent $scriptRoot)
$e2eRoot = Join-Path $repoRoot 'tmp\pc4p-e2e'

if (-not $PackageDir) {
    $zip = Get-ChildItem (Join-Path $repoRoot 'artifacts') -Filter 'linkslot-*-4p-windows.zip' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $zip) { throw 'No artifacts\linkslot-*-4p-windows.zip found; pass -PackageDir.' }
    $PackageDir = Join-Path $e2eRoot 'pkg'
    if (Test-Path $PackageDir) { Remove-Item -Recurse -Force $PackageDir }
    New-Item -ItemType Directory -Force -Path $PackageDir | Out-Null
    Expand-Archive -LiteralPath $zip.FullName -DestinationPath $PackageDir -Force
    Write-Host "Package: $($zip.Name) -> $PackageDir"
}
$PackageDir = (Resolve-Path -LiteralPath $PackageDir).Path
$exe = Join-Path $PackageDir 'slot.exe'
$template = Join-Path $PackageDir 'sdcard'
if (-not (Test-Path -LiteralPath $exe)) { throw "slot.exe not found in $PackageDir" }
if (-not (Test-Path -LiteralPath $template)) { throw "sdcard template not found in $PackageDir" }

$running = Get-Process -Name slot -ErrorAction SilentlyContinue
if ($running) {
    throw 'slot.exe is already running; close it before running this test (ports 7211/7212 must be free).'
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$runDir = Join-Path $e2eRoot ("run-$stamp")
New-Item -ItemType Directory -Force -Path $runDir | Out-Null

$allModes = @('pair', 'room2', 'room3', 'room4')
if ($Modes -eq 'all') { $selected = $allModes } else { $selected = @($Modes.Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ }) }
foreach ($m in $selected) { if ($allModes -notcontains $m) { throw "Unknown mode '$m' (use all or a comma list of pair,room2,room3,room4)." } }

$open = 'down:Select@4000;down:Menu@4020;up:Menu@4160;up:Select@4180;'
$pairHostScript = $open + 'tap:A@5000;tap:Start@8000;down:Right@10000;up:Right@12000;'
$pairJoinScript = $open + 'tap:Right@4800;tap:A@5400;tap:Start@8000;down:Left@10000;up:Left@12000;'
$roomHostScript = $open + 'tap:X@4800;tap:A@5400;tap:A@10500;tap:A@12500;tap:A@14500;tap:Start@13000;down:Right@15500;up:Right@18000;'
$roomJoinBase = $open + 'tap:Right@4800;tap:A@5400;tap:A@7500;tap:A@8500;tap:Start@13000;'
# P2 holds Left, P3 holds Up, P4 holds Down; P1 (host) holds Right.
$padScript = @{
    1 = 'down:Left@15500;up:Left@18000;'
    2 = 'down:Up@15500;up:Up@18000;'
    3 = 'down:Down@15500;up:Down@18000;'
}

function Start-Instance {
    param([string]$Tag, [string]$Script, [string]$Root)
    if (Test-Path -LiteralPath $Root) { Remove-Item -Recurse -Force $Root }
    Copy-Item -Recurse -LiteralPath $template -Destination $Root
    $cfg = Join-Path $Root 'linkSlot\Config'
    New-Item -ItemType Directory -Force -Path $cfg | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $cfg 'device_name.txt'), $Tag + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe
    $psi.WorkingDirectory = $PackageDir
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables['SLOT_ROOT'] = $Root
    $psi.EnvironmentVariables['SLOT_WINDOW'] = '480x320'
    $psi.EnvironmentVariables['SLOT_SILENT'] = '1'
    $psi.EnvironmentVariables['SLOT_SCRIPT'] = $Script
    return [System.Diagnostics.Process]::Start($psi)
}

function Get-Log([string]$Root) {
    return Get-Content -LiteralPath (Join-Path $Root 'linkSlot\Logs\linkSlot.log') -Encoding UTF8
}

function Get-TraceTail([string]$Root) {
    $p = Join-Path $Root 'host_trace.log'
    if (-not (Test-Path -LiteralPath $p)) { return '' }
    $lines = @(Get-Content -LiteralPath $p -Encoding UTF8 | Where-Object { $_ -match '^t=' })
    if ($lines.Count -eq 0) { return '' }
    return $lines[-1]
}

$results = @()
foreach ($mode in $selected) {
    $isPair = ($mode -eq 'pair')
    $players = 2
    if ($mode -eq 'room3') { $players = 3 }
    if ($mode -eq 'room4') { $players = 4 }
    $modeDir = Join-Path $runDir $mode
    Write-Host ""
    Write-Host ("==> {0}: {1} real slot.exe instance(s), wait {2}s" -f $mode, $players, $WaitSeconds)

    $procs = @()
    try {
        for ($i = 1; $i -le $players; $i++) {
            if ($i -gt 1) { Start-Sleep -Milliseconds 400 }
            $script = ''
            if ($isPair) {
                $script = if ($i -eq 1) { $pairHostScript } else { $pairJoinScript }
            } elseif ($i -eq 1) {
                $script = $roomHostScript
            } else {
                $script = $roomJoinBase + $padScript[$i - 1]
            }
            $root = Join-Path $modeDir ("PC{0}" -f $i)
            $p = Start-Instance -Tag ("PC{0}" -f $i) -Script $script -Root $root
            $procs += @{ Index = $i; Root = $root; Process = $p }
            Write-Host ("    PC{0} started pid={1}" -f $i, $p.Id)
        }
        Start-Sleep -Seconds $WaitSeconds
    } finally {
        # Stop joiners first, host last, and only our own processes.
        for ($k = $procs.Count - 1; $k -ge 0; $k--) {
            $p = $procs[$k].Process
            if ($p -and -not $p.HasExited) {
                Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
            }
        }
        Start-Sleep -Milliseconds 300
    }

    $errors = New-Object System.Collections.Generic.List[string]
    $summary = New-Object System.Collections.Generic.List[string]
    $traces = @{}
    $logs = @{}
    for ($i = 1; $i -le $players; $i++) {
        $root = Join-Path $modeDir ("PC{0}" -f $i)
        $tail = Get-TraceTail $root
        $traces[$i] = $tail
        $logPath = Join-Path $root 'linkSlot\Logs\linkSlot.log'
        if (Test-Path -LiteralPath $logPath) { $logs[$i] = @(Get-Log $root) } else { $logs[$i] = @(); $errors.Add("PC$i has no linkSlot.log") }
        if (-not $tail) { $errors.Add("PC$i has no host_trace.log") }
    }

    if ($isPair) {
        $expectClient = @(0, 1)
        for ($i = 1; $i -le 2; $i++) {
            $t = $traces[$i]
            $who = "PC$i"
            if ($t -notmatch 'publish(?:ed)?=(\d+)') {
                $m = [regex]::Match($t, 'published=(\d+)')
                if (-not $m.Success -or [int]$m.Groups[1].Value -lt 250) { $errors.Add("$who trace published frames too low or missing: $t") }
            }
            if ($t -notmatch 'paired=true') { $errors.Add("$who not paired=true: $t") }
            if ($t -notmatch 'room=false') { $errors.Add("$who not room=false: $t") }
            if ($t -notmatch 'pause=None') { $errors.Add("$who is paused: $t") }
            if ($t -notmatch 'speed=Some\(Normal\)') { $errors.Add("$who not running at Normal speed: $t") }
            if ($t -notmatch ("client=Some\({0}\)" -f $expectClient[$i - 1])) { $errors.Add("$who wrong client id: $t") }
            $joined = ($logs[$i] -join "`n")
            if ($joined -notmatch 'link: pair armed after') { $errors.Add("$who log missing 'pair armed'") }
            if ($joined -notmatch 'link: attached to') { $errors.Add("$who log missing 'attached to'") }
            if ($joined -notmatch 'link: core running attached=true paired=true') { $errors.Add("$who log missing core running paired") }
            if ($joined -match 'host bind failed') { $errors.Add("$who saw host bind failure") }
            $m = [regex]::Match($joined, 'link: pair armed after (\d+) ms')
            $summary.Add("$who client=$($expectClient[$i - 1]) paired=true" + $(if ($m.Success) { " armed_after=$($m.Groups[1].Value)ms" } else { '' }))
        }
    } else {
        $wantPeers = $players - 1
        $hostTail = $traces[1]
        if ($hostTail -notmatch 'room=true') { $errors.Add("PC1 host not room=true: $hostTail") }
        if ($hostTail -notmatch 'cap=Four') { $errors.Add("PC1 host not cap=Four: $hostTail") }
        if ($hostTail -notmatch 'paired=true') { $errors.Add("PC1 host not paired=true: $hostTail") }
        if ($hostTail -notmatch 'pause=None') { $errors.Add("PC1 host is paused: $hostTail") }
        if ($hostTail -notmatch 'speed=Some\(Normal\)') { $errors.Add("PC1 host not running Normal: $hostTail") }
        if ($hostTail -notmatch 'client=Some\(0\)') { $errors.Add("PC1 host wrong client id: $hostTail") }
        if ($hostTail -notmatch ("peers={0}\b" -f $wantPeers)) { $errors.Add("PC1 host trace expected peers=${wantPeers}: $hostTail") }
        if ($hostTail -notmatch ("ready={0}\b" -f $players)) { $errors.Add("PC1 host trace expected ready=${players}: $hostTail") }
        $hostLog = ($logs[1] -join "`n")
        if ($hostLog -notmatch ("room: host A start accepted ready={0} peers={1}" -f $players, $wantPeers)) { $errors.Add("PC1 host log missing start accepted ready=$players peers=$wantPeers") }
        if ($hostLog -notmatch ("room: host opening with {0} joiners" -f $wantPeers)) { $errors.Add("PC1 host log missing opening with $wantPeers joiners") }
        if ($hostLog -notmatch ("room: host runtime open seats={0}" -f $wantPeers)) { $errors.Add("PC1 host log missing runtime open seats=$wantPeers") }
        $hostFrames = @([regex]::Matches($hostLog, 'room: host frame=(\d+) linked=(\d+) pads=\[([^\]]*)\]'))
        if ($hostFrames.Count -eq 0) { $errors.Add("PC1 host log has no host frame lines") }
        $linked = 0
        if ($hostFrames.Count -gt 0) { $linked = [int]$hostFrames[$hostFrames.Count - 1].Groups[2].Value }
        if ($linked -lt 300) { $errors.Add("PC1 host only linked $linked frames (<300)") }

        for ($i = 2; $i -le $players; $i++) {
            $seat = $i - 1
            $t = $traces[$i]
            $who = "PC$i"
            if ($t -notmatch 'room=true') { $errors.Add("$who not room=true: $t") }
            if ($t -notmatch 'cap=Four') { $errors.Add("$who not cap=Four: $t") }
            if ($t -notmatch 'paired=true') { $errors.Add("$who not paired=true: $t") }
            if ($t -notmatch 'pause=None') { $errors.Add("$who is paused: $t") }
            if ($t -notmatch 'speed=Some\(Normal\)') { $errors.Add("$who not running Normal: $t") }
            if ($t -notmatch ("client=Some\({0}\)" -f $seat)) { $errors.Add("$who wrong client id (want seat $seat): $t") }
            $log = ($logs[$i] -join "`n")
            if ($log -notmatch ("room: joined seat {0} capacity 4" -f $seat)) { $errors.Add("$who log missing joined seat $seat capacity 4") }
            if ($log -notmatch ("room: joiner opening seat={0} capacity=4 frame=0" -f $seat)) { $errors.Add("$who log missing joiner opening seat=$seat capacity=4 frame=0") }
            if ($log -notmatch ("room: joiner runtime open seat={0}\b" -f $seat)) { $errors.Add("$who log missing joiner runtime open seat=$seat") }
            $frames = @([regex]::Matches($log, ("room: client seat={0} frame=(\d+) linked=(\d+) pads=\[([^\]]*)\]" -f $seat)))
            if ($frames.Count -eq 0) { $errors.Add("$who log has no client frame lines") }
            $jlinked = 0
            if ($frames.Count -gt 0) { $jlinked = [int]$frames[$frames.Count - 1].Groups[2].Value }
            if ($jlinked -lt 300) { $errors.Add("$who only linked $jlinked frames (<300)") }
            $summary.Add("$who seat=$seat linked=$jlinked")
        }

        # Distinct pad masks held by P1..PN after Start: Right=128, Left=64, Up=16, Down=32.
        $masks = @('128', '64', '16', '32')
        $expectedPads = '['
        for ($i = 0; $i -lt 4; $i++) {
            if ($i -lt $players) { $expectedPads += $masks[$i] } else { $expectedPads += '0' }
            if ($i -lt 3) { $expectedPads += ', ' }
        }
        $expectedPads += ']'
        $hostPadLine = $null
        foreach ($m in $hostFrames) {
            if ($m.Groups[3].Value -eq $expectedPads.Trim('[', ']')) { $hostPadLine = $m; break }
        }
        if (-not $hostPadLine) { $errors.Add("PC1 host never logged pads=$expectedPads (last: $($hostFrames[$hostFrames.Count-1].Groups[3].Value))") }
        $padFrame = if ($hostPadLine) { $hostPadLine.Groups[1].Value } else { '' }
        for ($i = 2; $i -le $players; $i++) {
            $seat = $i - 1
            $log = ($logs[$i] -join "`n")
            $matches = @([regex]::Matches($log, ("room: client seat={0} frame=(\d+) linked=(\d+) pads=\[([^\]]*)\]" -f $seat)))
            $seen = $false
            foreach ($m in $matches) {
                if ($m.Groups[3].Value -eq $expectedPads.Trim('[', ']')) { $seen = $true; break }
            }
            if (-not $seen) { $errors.Add("PC$i never logged its synchronized pads=$expectedPads") }
        }
        $summary.Insert(0, "PC1 host linked=$linked pads=$expectedPads at frame=$padFrame")
        Write-Host ("    pads check: host expected $expectedPads at frame $padFrame")
    }

    if ($errors.Count -eq 0) {
        Write-Host ("    PASS {0}: {1}" -f $mode, ($summary -join ' | '))
        Write-Host ("    logs: {0}" -f $modeDir)
        $results += [pscustomobject]@{ Mode = $mode; Result = 'PASS'; Detail = ($summary -join ' | '); Logs = $modeDir }
    } else {
        Write-Host ("    FAIL {0}:" -f $mode)
        foreach ($e in $errors) { Write-Host ("      - {0}" -f $e) }
        Write-Host ("    logs: {0}" -f $modeDir)
        $results += [pscustomobject]@{ Mode = $mode; Result = 'FAIL'; Detail = ($errors -join ' ; '); Logs = $modeDir }
    }
}

Write-Host ""
Write-Host "===== summary ====="
foreach ($r in $results) { Write-Host ("{0,-6} {1}  {2}" -f $r.Mode, $r.Result, $r.Detail) }
Write-Host ("run dir: {0}" -f $runDir)
$failed = @($results | Where-Object { $_.Result -ne 'PASS' })
if ($failed.Count -gt 0) { exit 1 }
exit 0
