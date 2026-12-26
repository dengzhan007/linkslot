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

powershell -NoProfile -ExecutionPolicy Bypass -Command "$raw = [System.IO.File]::ReadAllText($env:SCRIPT_PATH); $m = '#===' + 'PS_BEGIN==='; $idx = $raw.IndexOf($m); Invoke-Expression $raw.Substring($idx)"
set "RC=%errorlevel%"
if %RC% neq 0 (
    echo.
    pause
)
exit /b %RC%

#===PS_BEGIN===
$ErrorActionPreference = 'Stop'

$csCode = @"
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

public static class Fat32Prep
{
    private const uint GENERIC_READ = 0x80000000;
    private const uint GENERIC_WRITE = 0x40000000;
    private const uint FILE_SHARE_READ = 0x00000001;
    private const uint FILE_SHARE_WRITE = 0x00000002;
    private const uint OPEN_EXISTING = 3;
    private const uint IOCTL_DISK_GET_LENGTH_INFO = 0x0007405C;
    private const uint IOCTL_DISK_UPDATE_PROPERTIES = 0x00070140;

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern SafeFileHandle CreateFile(
        string lpFileName,
        uint dwDesiredAccess,
        uint dwShareMode,
        IntPtr lpSecurityAttributes,
        uint dwCreationDisposition,
        uint dwFlagsAndAttributes,
        IntPtr hTemplateFile);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool DeviceIoControl(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        IntPtr lpInBuffer,
        int nInBufferSize,
        out long lpOutBuffer,
        int nOutBufferSize,
        out int lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool DeviceIoControl(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        IntPtr lpInBuffer,
        int nInBufferSize,
        IntPtr lpOutBuffer,
        int nOutBufferSize,
        out int lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetFilePointerEx(
        SafeFileHandle hFile,
        long liDistanceToMove,
        out long lpNewFilePointer,
        uint dwMoveMethod);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool ReadFile(
        SafeFileHandle hFile,
        byte[] lpBuffer,
        int nNumberOfBytesToRead,
        out int lpNumberOfBytesRead,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool WriteFile(
        SafeFileHandle hFile,
        byte[] lpBuffer,
        int nNumberOfBytesToWrite,
        out int lpNumberOfBytesWritten,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool FlushFileBuffers(SafeFileHandle hFile);

    private static void Seek(SafeFileHandle h, long offset)
    {
        long newPos;
        if (!SetFilePointerEx(h, offset, out newPos, 0))
            throw new IOException("SetFilePointerEx failed: Win32=" + Marshal.GetLastWin32Error());
    }

    private static void WriteExact(SafeFileHandle h, byte[] data, int count)
    {
        int written;
        if (!WriteFile(h, data, count, out written, IntPtr.Zero) || written != count)
            throw new IOException("WriteFile failed: Win32=" + Marshal.GetLastWin32Error());
    }

    private static void WriteU16(byte[] buf, int off, ushort v)
    {
        buf[off] = (byte)(v & 0xFF);
        buf[off + 1] = (byte)((v >> 8) & 0xFF);
    }

    private static void WriteU32(byte[] buf, int off, uint v)
    {
        buf[off] = (byte)(v & 0xFF);
        buf[off + 1] = (byte)((v >> 8) & 0xFF);
        buf[off + 2] = (byte)((v >> 16) & 0xFF);
        buf[off + 3] = (byte)((v >> 24) & 0xFF);
    }

    private static uint ReadU32(byte[] buf, int off)
    {
        return (uint)(buf[off] | (buf[off + 1] << 8) | (buf[off + 2] << 16) | (buf[off + 3] << 24));
    }

    public static string CreateAndFormatGames(int diskNumber)
    {
        string path = @"\\.\PhysicalDrive" + diskNumber;
        using (SafeFileHandle h = CreateFile(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, IntPtr.Zero, OPEN_EXISTING, 0, IntPtr.Zero))
        {
            if (h.IsInvalid)
                throw new IOException("Cannot open " + path + ": Win32=" + Marshal.GetLastWin32Error());

            long diskBytes;
            int returned;
            if (!DeviceIoControl(h, IOCTL_DISK_GET_LENGTH_INFO, IntPtr.Zero, 0, out diskBytes, 8, out returned, IntPtr.Zero))
                throw new IOException("IOCTL_DISK_GET_LENGTH_INFO failed: Win32=" + Marshal.GetLastWin32Error());

            ulong totalDiskSectors = (ulong)(diskBytes / 512L);
            byte[] mbr = new byte[512];
            Seek(h, 0);
            int read;
            if (!ReadFile(h, mbr, 512, out read, IntPtr.Zero) || read != 512)
                throw new IOException("Read MBR failed: Win32=" + Marshal.GetLastWin32Error());
            if (mbr[510] != 0x55 || mbr[511] != 0xAA)
                throw new InvalidOperationException("Invalid MBR signature on disk " + diskNumber);

            int p3Off = 446 + 2 * 16;
            if (mbr[p3Off + 4] != 0)
                throw new InvalidOperationException("MBR slot 3 is already occupied (type=0x" + mbr[p3Off + 4].ToString("X2") + ").");

            ulong maxEnd = 0;
            for (int i = 0; i < 4; i++)
            {
                if (i == 2) continue;
                int off = 446 + i * 16;
                byte ptype = mbr[off + 4];
                if (ptype == 0) continue;
                ulong pStart = ReadU32(mbr, off + 8);
                ulong pCount = ReadU32(mbr, off + 12);
                if (pStart + pCount > maxEnd)
                    maxEnd = pStart + pCount;
            }
            if (maxEnd == 0)
                throw new InvalidOperationException("No existing PaperPlane partitions found in MBR.");

            // Match PaperPlaneOS gamessetup.sh: 4 MiB aligned start, even sector count, type 0x0C.
            ulong p3Start = ((maxEnd + 8191UL) / 8192UL) * 8192UL;
            if (totalDiskSectors <= p3Start + 1048576UL)
                throw new InvalidOperationException("Not enough free space after SYSTEM-B for GAMES partition.");

            ulong avail = totalDiskSectors - p3Start;
            if (avail > 0xFFFFFFFEUL) avail = 0xFFFFFFFEUL;
            ulong p3Sectors = avail & ~1UL; // Even sector count so gamessetup.sh treats GAMES as finished.

            // Choose FAT32 cluster size (sectors per cluster).
            ulong partBytes = p3Sectors * 512UL;
            uint spc;
            if (partBytes < 8UL * 1024 * 1024 * 1024) spc = 8;        // 4 KiB
            else if (partBytes < 16UL * 1024 * 1024 * 1024) spc = 16; // 8 KiB
            else if (partBytes < 32UL * 1024 * 1024 * 1024) spc = 32; // 16 KiB
            else spc = 64;                                            // 32 KiB

            uint resvd = 32;
            uint numFats = 2;
            uint fatSz32;
            uint clusterCount;
            while (true)
            {
                ulong tmp1 = p3Sectors - resvd;
                ulong tmp2 = (256UL * spc + numFats) / 2UL;
                fatSz32 = (uint)((tmp1 + tmp2 - 1UL) / tmp2);
                ulong dataSec = p3Sectors - resvd - (ulong)numFats * fatSz32;
                clusterCount = (uint)(dataSec / spc);
                while ((ulong)fatSz32 * 128UL < (ulong)clusterCount + 2UL)
                {
                    fatSz32++;
                    dataSec = p3Sectors - resvd - (ulong)numFats * fatSz32;
                    clusterCount = (uint)(dataSec / spc);
                }
                if (clusterCount >= 65525 || spc <= 1) break;
                spc /= 2;
            }
            if (clusterCount < 65525)
                throw new InvalidOperationException("Partition too small for FAT32.");

            // Build Boot Sector (BPB).
            byte[] bpb = new byte[512];
            bpb[0] = 0xEB; bpb[1] = 0x58; bpb[2] = 0x90;
            Encoding.ASCII.GetBytes("MSWIN4.1").CopyTo(bpb, 3);
            WriteU16(bpb, 11, 512);
            bpb[13] = (byte)spc;
            WriteU16(bpb, 14, (ushort)resvd);
            bpb[16] = (byte)numFats;
            bpb[21] = 0xF8;
            WriteU16(bpb, 24, 63);
            WriteU16(bpb, 26, 255);
            WriteU32(bpb, 28, (uint)p3Start);
            WriteU32(bpb, 32, (uint)p3Sectors);
            WriteU32(bpb, 36, fatSz32);
            WriteU32(bpb, 44, 2);   // RootClus = 2
            WriteU16(bpb, 48, 1);   // FSInfo = 1
            WriteU16(bpb, 50, 6);   // BkBootSec = 6
            bpb[64] = 0x80;
            bpb[66] = 0x29;
            uint serial = (uint)(DateTime.UtcNow.Ticks & 0xFFFFFFFF);
            WriteU32(bpb, 67, serial);
            Encoding.ASCII.GetBytes("GAMES      ").CopyTo(bpb, 71);
            Encoding.ASCII.GetBytes("FAT32   ").CopyTo(bpb, 82);
            bpb[510] = 0x55; bpb[511] = 0xAA;

            // Build FSInfo Sector.
            byte[] fsinfo = new byte[512];
            WriteU32(fsinfo, 0, 0x41615252);
            WriteU32(fsinfo, 484, 0x61417272);
            WriteU32(fsinfo, 488, clusterCount - 1);
            WriteU32(fsinfo, 492, 3);
            fsinfo[510] = 0x55; fsinfo[511] = 0xAA;

            // Zero reserved + FAT1 + FAT2 + root directory cluster (cluster 2).
            long totalMetaSectors = (long)resvd + 2L * fatSz32 + spc;
            byte[] zeros = new byte[1024 * 1024]; // 1 MiB (2048 sectors)
            Seek(h, (long)p3Start * 512L);
            long remBytes = totalMetaSectors * 512L;
            while (remBytes > 0)
            {
                int chunk = (int)Math.Min(remBytes, zeros.Length);
                WriteExact(h, zeros, chunk);
                remBytes -= chunk;
            }

            // Write Boot Sector (0), FSInfo (1), Backup Boot Sector (6), Backup FSInfo (7).
            Seek(h, (long)(p3Start + 0) * 512L); WriteExact(h, bpb, 512);
            Seek(h, (long)(p3Start + 1) * 512L); WriteExact(h, fsinfo, 512);
            Seek(h, (long)(p3Start + 6) * 512L); WriteExact(h, bpb, 512);
            Seek(h, (long)(p3Start + 7) * 512L); WriteExact(h, fsinfo, 512);

            // Write initial FAT1 and FAT2 sectors (clusters 0, 1, 2).
            byte[] fat0 = new byte[512];
            WriteU32(fat0, 0, 0x0FFFFFF8);
            WriteU32(fat0, 4, 0x0FFFFFFF);
            WriteU32(fat0, 8, 0x0FFFFFFF);
            Seek(h, (long)(p3Start + resvd) * 512L); WriteExact(h, fat0, 512);
            Seek(h, (long)(p3Start + resvd + fatSz32) * 512L); WriteExact(h, fat0, 512);

            // Write Volume Label entry in root directory (cluster 2).
            byte[] rootDir = new byte[512];
            Encoding.ASCII.GetBytes("GAMES      ").CopyTo(rootDir, 0);
            rootDir[11] = 0x08; // ATTR_VOLUME_ID
            Seek(h, (long)(p3Start + resvd + 2UL * fatSz32) * 512L); WriteExact(h, rootDir, 512);

            FlushFileBuffers(h);

            // Commit MBR slot 3 only after FAT32 metadata is flushed.
            mbr[p3Off + 0] = 0x00;
            mbr[p3Off + 1] = 0xFE; mbr[p3Off + 2] = 0xFF; mbr[p3Off + 3] = 0xFF;
            mbr[p3Off + 4] = 0x0C; // FAT32 LBA
            mbr[p3Off + 5] = 0xFE; mbr[p3Off + 6] = 0xFF; mbr[p3Off + 7] = 0xFF;
            WriteU32(mbr, p3Off + 8, (uint)p3Start);
            WriteU32(mbr, p3Off + 12, (uint)p3Sectors);
            Seek(h, 0);
            WriteExact(h, mbr, 512);
            FlushFileBuffers(h);

            // Tell Windows kernel to re-read partition table.
            DeviceIoControl(h, IOCTL_DISK_UPDATE_PROPERTIES, IntPtr.Zero, 0, IntPtr.Zero, 0, out returned, IntPtr.Zero);

            double gb = (double)partBytes / (1024.0 * 1024.0 * 1024.0);
            return string.Format("FAT32 ({0:F1} GB, {1} KB clusters, LBA {2}, {3} sectors)", gb, spc / 2, p3Start, p3Sectors);
        }
    }
}
"@

function Find-GamesPartition([int]$DiskNum, [int]$BootPartNum) {
    $parts = @(Get-Partition -DiskNumber $DiskNum -ErrorAction SilentlyContinue)
    $g = $parts | Where-Object {
        $v = $_ | Get-Volume -ErrorAction SilentlyContinue
        $v -and $v.FileSystemLabel -eq 'GAMES'
    } | Select-Object -First 1
    if (-not $g) {
        $g = $parts | Where-Object {
            $_.PartitionNumber -ne $BootPartNum -and $_.MbrType -in @(11, 12)
        } | Sort-Object Size -Descending | Select-Object -First 1
    }
    return $g
}

$boot = Get-Partition -DriveLetter $env:BOOT_LTR
$disk = $boot.DiskNumber
$games = Find-GamesPartition -DiskNum $disk -BootPartNum $boot.PartitionNumber

if (-not $games) {
    $parts = @(Get-Partition -DiskNumber $disk)
    if ($parts.Count -eq 3) {
        Write-Host 'Freshly flashed card detected: creating and formatting GAMES (FAT32)...' -ForegroundColor Cyan
        Add-Type -TypeDefinition $csCode -Language CSharp
        $summary = [Fat32Prep]::CreateAndFormatGames($disk)
        Write-Host ('Created GAMES: ' + $summary) -ForegroundColor Green
        try { Update-HostStorageCache } catch {}
        try { Update-Disk -Number $disk } catch {}
        for ($i = 0; $i -lt 10; $i++) {
            Start-Sleep -Milliseconds 500
            $games = Find-GamesPartition -DiskNum $disk -BootPartNum $boot.PartitionNumber
            if ($games) { break }
        }
    }
    if (-not $games) {
        Write-Host 'GAMES partition not found after formatting. Please unplug/replug the card reader and run Open-GAMES.bat again.' -ForegroundColor Yellow
        exit 2
    }
}

if (-not $games.DriveLetter -or [int]$games.DriveLetter -eq 0) {
    try {
        Add-PartitionAccessPath -DiskNumber $disk -PartitionNumber $games.PartitionNumber -AssignDriveLetter
    } catch {
        @("select disk $disk", "select partition $($games.PartitionNumber)", 'assign') | diskpart
    }
    Start-Sleep -Milliseconds 600
    $games = Get-Partition -DiskNumber $disk -PartitionNumber $games.PartitionNumber
}

$ltr = $games.DriveLetter
if (-not $ltr -or [int]$ltr -eq 0) {
    Write-Host 'Failed to assign a drive letter. Please open Disk Management and assign a letter to GAMES manually.' -ForegroundColor Red
    exit 1
}

$gamesRoot = "$ltr`:\"
$tarPath = "$($env:BOOT_DRV)\linkslot.tar"
$launchSh = Join-Path $gamesRoot 'System\linkSlot\shell\launch.sh'

if ((Test-Path $tarPath) -and -not (Test-Path $launchSh)) {
    Write-Host ("Initializing linkSlot files on $gamesRoot ...") -ForegroundColor Cyan
    & tar.exe -xf $tarPath -C $gamesRoot
    if ($LASTEXITCODE -ne 0) {
        Write-Host "tar.exe failed with exit code $LASTEXITCODE" -ForegroundColor Red
        exit 1
    }
    $dirs = @(
        'BIOS','BoxFronts','Cheats','Games',
        'Games\GBA','Games\GB','Games\GBC','Games\FC','Games\SFC','Games\MD',
        'Labels','Saves','Screenshots','States','Wallpapers'
    )
    foreach ($d in $dirs) {
        New-Item -ItemType Directory -Path (Join-Path $gamesRoot $d) -Force | Out-Null
    }
    Write-Host 'TF card preparation complete! You can copy ROMs into Games\<Platform> now.' -ForegroundColor Green
}

Write-Host ("GAMES is ready at $gamesRoot") -ForegroundColor Green
Start-Process explorer.exe $gamesRoot
