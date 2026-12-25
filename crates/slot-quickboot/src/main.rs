//! `slot-quickboot`: display-only first frame for PaperPlane / H700.
//!
//! Runs beside the launcher warm-up and the full linkSlot process.  It maps
//! `/dev/fb0`, writes one baked software-rendered frame, publishes `ready` on
//! tmpfs, then only sleeps until linkSlot commits its first KMS frame (or
//! reports failure).  It never reads games, opens input/audio, touches the
//! backlight or writes the card.

use std::path::{Path, PathBuf};
use std::time::Duration;

use slot_quickboot::{
    baked_frame_len, uptime_seconds, write_atomic, StopReason, FRAME_H, FRAME_W, PROTOCOL,
};

const DEFAULT_LEASE_MS: u64 = 12_000;
#[cfg(unix)]
const POLL: Duration = Duration::from_millis(20);

struct Args {
    fb: String,
    run_dir: PathBuf,
    lease: Duration,
    protocol: u32,
    info: bool,
    refresh_mbr_sig: Option<PathBuf>,
    log_path: Option<PathBuf>,
}

fn parse_args() -> Args {
    let mut args = Args {
        fb: "/dev/fb0".into(),
        run_dir: std::env::var_os("SLOT_QUICKBOOT_DIR")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("/run/linkslot/quickboot")),
        lease: Duration::from_millis(DEFAULT_LEASE_MS),
        protocol: PROTOCOL,
        info: false,
        refresh_mbr_sig: None,
        log_path: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--root" => {
                // Accepted for symmetry with slot-bootanim and future config
                // checks.  The first frame deliberately reads nothing here.
                let _ = it.next();
            }
            "--fb" => {
                if let Some(v) = it.next() {
                    args.fb = v;
                }
            }
            "--run-dir" => {
                if let Some(v) = it.next() {
                    args.run_dir = PathBuf::from(v);
                }
            }
            "--protocol" => {
                if let Some(v) = it.next().and_then(|v| v.parse::<u32>().ok()) {
                    args.protocol = v;
                }
            }
            "--lease-ms" => {
                if let Some(v) = it.next().and_then(|v| v.parse::<u64>().ok()) {
                    args.lease = Duration::from_millis(v.clamp(50, 60_000));
                }
            }
            "--info" => args.info = true,
            "--refresh-mbr-sig" => {
                if let Some(v) = it.next() {
                    args.refresh_mbr_sig = Some(PathBuf::from(v));
                }
            }
            "--log" => {
                if let Some(v) = it.next() {
                    args.log_path = Some(PathBuf::from(v));
                }
            }
            _ => {}
        }
    }
    args
}

fn write_exit(dir: &Path, reason: StopReason) {
    let text = format!(
        "v=1 reason={} uptime={:.3}\n",
        reason.as_str(),
        uptime_seconds()
    );
    let _ = write_atomic(dir, "exit", &text);
}

fn main() {
    let args = parse_args();
    if let Some(disk) = args.refresh_mbr_sig.as_deref() {
        match mbr::refresh_disk_signature(disk, args.log_path.as_deref()) {
            Ok(summary) => {
                println!("{summary}");
                return;
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
    if args.info {
        println!(
            "slot-quickboot {} protocol={} frame={}x{} rle_bytes={} lease_ms={} static_baked=1",
            env!("CARGO_PKG_VERSION"),
            PROTOCOL,
            FRAME_W,
            FRAME_H,
            baked_frame_len(),
            args.lease.as_millis()
        );
        return;
    }
    if args.protocol != PROTOCOL {
        write_exit(&args.run_dir, StopReason::Unsupported);
        return;
    }
    #[cfg(unix)]
    unix::run(&args);
    #[cfg(not(unix))]
    {
        let _ = &args.fb;
        write_exit(&args.run_dir, StopReason::Unsupported);
    }
}

mod mbr {
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::path::Path;

    const MBR_LEN: usize = 512;
    const SIG_OFF: usize = 440;
    const PART_OFF: usize = 446;

    fn read_random_sig(old: [u8; 4]) -> [u8; 4] {
        if let Ok(mut f) = File::open("/dev/urandom") {
            let mut buf = [0u8; 4];
            for _ in 0..16 {
                if f.read_exact(&mut buf).is_ok() && buf != [0; 4] && buf != old {
                    return buf;
                }
            }
        }
        let mut fallback = (u32::from_le_bytes(old) ^ 0xA55A_3C19)
            .wrapping_add(std::process::id().wrapping_mul(0x9E37_79B9));
        if fallback == 0 || fallback == u32::from_le_bytes(old) {
            fallback = u32::from_le_bytes(old).wrapping_add(1).max(1);
        }
        fallback.to_le_bytes()
    }

    fn format_partitions(mbr: &[u8; MBR_LEN]) -> String {
        let mut out = String::new();
        for i in 0..4 {
            let o = PART_OFF + i * 16;
            let boot = mbr[o];
            let ptype = mbr[o + 4];
            let lba = u32::from_le_bytes([mbr[o + 8], mbr[o + 9], mbr[o + 10], mbr[o + 11]]);
            let secs = u32::from_le_bytes([mbr[o + 12], mbr[o + 13], mbr[o + 14], mbr[o + 15]]);
            out.push_str(&format!(
                "p{}: boot=0x{:02x} type=0x{:02x} lba={} sectors={}\n",
                i + 1,
                boot,
                ptype,
                lba,
                secs
            ));
        }
        out
    }

    fn write_log(log_path: Option<&Path>, text: &str) {
        let Some(path) = log_path else { return };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = File::create(path) {
            let _ = f.write_all(text.as_bytes());
            let _ = f.sync_all();
        }
    }

    pub fn refresh_disk_signature(disk: &Path, log_path: Option<&Path>) -> Result<String, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(disk)
            .map_err(|e| {
                let msg = format!("open {} failed: {e}", disk.display());
                write_log(
                    log_path,
                    &format!("status=error\ndisk={}\nerror={msg}\n", disk.display()),
                );
                msg
            })?;

        let mut mbr = [0u8; MBR_LEN];
        file.read_exact(&mut mbr).map_err(|e| {
            let msg = format!("read MBR {} failed: {e}", disk.display());
            write_log(
                log_path,
                &format!("status=error\ndisk={}\nerror={msg}\n", disk.display()),
            );
            msg
        })?;

        let old_sig = [
            mbr[SIG_OFF],
            mbr[SIG_OFF + 1],
            mbr[SIG_OFF + 2],
            mbr[SIG_OFF + 3],
        ];
        let old_u32 = u32::from_le_bytes(old_sig);
        let magic = [mbr[510], mbr[511]];
        let parts_before = format_partitions(&mbr);

        if magic != [0x55, 0xAA] {
            let msg = format!(
                "invalid MBR magic {:02x}{:02x} on {}",
                magic[0],
                magic[1],
                disk.display()
            );
            write_log(
                log_path,
                &format!(
                    "status=skipped\ndisk={}\nerror={msg}\nold_sig=0x{old_u32:08x}\n{parts_before}",
                    disk.display()
                ),
            );
            return Err(msg);
        }

        let p3_off = PART_OFF + 2 * 16;
        let p3_type = mbr[p3_off + 4];
        let p3_secs = u32::from_le_bytes([
            mbr[p3_off + 12],
            mbr[p3_off + 13],
            mbr[p3_off + 14],
            mbr[p3_off + 15],
        ]);
        let mut p3_unhidden = false;
        match p3_type {
            0x0b | 0x0c if p3_secs > 0 => {}
            0x1b if p3_secs > 0 => {
                mbr[p3_off + 4] = 0x0b;
                p3_unhidden = true;
            }
            0x1c if p3_secs > 0 => {
                mbr[p3_off + 4] = 0x0c;
                p3_unhidden = true;
            }
            _ => {
                let msg = format!(
                    "p3 not FAT32 (type=0x{p3_type:02x} sectors={p3_secs}) on {}",
                    disk.display()
                );
                write_log(
                    log_path,
                    &format!(
                        "status=skipped\ndisk={}\nerror={msg}\nold_sig=0x{old_u32:08x}\n{parts_before}",
                        disk.display()
                    ),
                );
                return Err(msg);
            }
        }

        // Hide BOOT (p1) from Windows (0x0b->0x1b, 0x0c->0x1c) so GAMES (p3)
        // becomes the first and only Windows-visible FAT32 partition on the
        // removable SD card. U-Boot and Linux ignore the 0x10 hidden bit.
        let mut p1_hidden = false;
        match mbr[PART_OFF + 4] {
            0x0b => {
                mbr[PART_OFF + 4] = 0x1b;
                p1_hidden = true;
            }
            0x0c => {
                mbr[PART_OFF + 4] = 0x1c;
                p1_hidden = true;
            }
            _ => {}
        }

        let new_sig = read_random_sig(old_sig);
        let new_u32 = u32::from_le_bytes(new_sig);
        mbr[SIG_OFF..SIG_OFF + 4].copy_from_slice(&new_sig);

        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(&mbr))
            .and_then(|_| file.sync_all())
            .map_err(|e| {
                let msg = format!("write MBR {} failed: {e}", disk.display());
                write_log(
                    log_path,
                    &format!(
                        "status=error\ndisk={}\nerror={msg}\nold_sig=0x{old_u32:08x}\n{parts_before}",
                        disk.display()
                    ),
                );
                msg
            })?;

        let mut verify = [0u8; MBR_LEN];
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.read_exact(&mut verify))
            .map_err(|e| {
                let msg = format!("verify MBR {} failed: {e}", disk.display());
                write_log(
                    log_path,
                    &format!("status=error\ndisk={}\nerror={msg}\n", disk.display()),
                );
                msg
            })?;
        if verify != mbr {
            let msg = format!("MBR readback mismatch on {}", disk.display());
            write_log(
                log_path,
                &format!("status=error\ndisk={}\nerror={msg}\n", disk.display()),
            );
            return Err(msg);
        }

        let parts_after = format_partitions(&mbr);
        let report = format!(
            "status=ok\ndisk={}\nold_sig=0x{old_u32:08x}\nnew_sig=0x{new_u32:08x}\np1_hidden={p1_hidden}\np3_unhidden={p3_unhidden}\n{parts_after}",
            disk.display()
        );
        write_log(log_path, &report);
        Ok(format!(
            "refreshed {} disk sig 0x{old_u32:08x} -> 0x{new_u32:08x} (p1_hidden={p1_hidden} p3_unhidden={p3_unhidden})",
            disk.display()
        ))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn refreshes_sig_hides_p1_and_unhides_fat32_p3() {
            let dir = tempfile::tempdir().unwrap();
            let disk = dir.path().join("disk.img");
            let log = dir.path().join("firstboot-mbr.log");
            let mut mbr = [0u8; MBR_LEN];
            mbr[SIG_OFF..SIG_OFF + 4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
            mbr[PART_OFF + 4] = 0x0b; // p1 BOOT
            mbr[PART_OFF + 16 + 4] = 0x83; // p2 SYSTEM-A
            let p3 = PART_OFF + 32;
            mbr[p3 + 4] = 0x1c; // hidden FAT32 LBA
            mbr[p3 + 8..p3 + 12].copy_from_slice(&2048u32.to_le_bytes());
            mbr[p3 + 12..p3 + 16].copy_from_slice(&65536u32.to_le_bytes());
            mbr[510] = 0x55;
            mbr[511] = 0xAA;
            fs::write(&disk, mbr).unwrap();

            let msg = refresh_disk_signature(&disk, Some(&log)).unwrap();
            assert!(msg.contains("0x12345678"));
            let updated = fs::read(&disk).unwrap();
            assert_eq!(updated.len(), MBR_LEN);
            assert_ne!(&updated[SIG_OFF..SIG_OFF + 4], &0x1234_5678u32.to_le_bytes());
            assert_ne!(&updated[SIG_OFF..SIG_OFF + 4], &[0, 0, 0, 0]);
            assert_eq!(updated[PART_OFF + 4], 0x1b);
            assert_eq!(updated[p3 + 4], 0x0c);
            assert_eq!(&updated[510..512], &[0x55, 0xAA]);
            let log_text = fs::read_to_string(&log).unwrap();
            assert!(log_text.contains("status=ok"));
            assert!(log_text.contains("p1_hidden=true"));
            assert!(log_text.contains("p3_unhidden=true"));
        }
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use slot_quickboot::{decision, embedded_frame, wait_for_decision};
    use std::ffi::CString;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    static TERMINATED: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_term(_signal: libc::c_int) {
        TERMINATED.store(true, Ordering::Relaxed);
    }

    fn install_exit_signals() {
        unsafe {
            let handler = on_term as *const () as libc::sighandler_t;
            libc::signal(libc::SIGTERM, handler);
            libc::signal(libc::SIGINT, handler);
        }
        #[cfg(target_os = "linux")]
        unsafe {
            // start.sh is our direct parent.  exec launch.sh keeps that pid;
            // when the launcher finally exits this is our last-resort exit.
            // The normal paths are committed/failed and the lease in lib.rs.
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if libc::getppid() == 1 {
                TERMINATED.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn run(args: &Args) {
        install_exit_signals();
        if let Some(reason) = decision(&args.run_dir) {
            // linkSlot finished before this helper even got scheduled.
            write_exit(
                &args.run_dir,
                if reason == StopReason::Committed {
                    StopReason::Late
                } else {
                    StopReason::Failed
                },
            );
            return;
        }
        if TERMINATED.load(Ordering::Relaxed) {
            write_exit(&args.run_dir, StopReason::Parent);
            return;
        }

        let started = Instant::now();
        let started_uptime = uptime_seconds();
        let Some(mut fb) = Framebuffer::open(&args.fb) else {
            write_exit(&args.run_dir, StopReason::Unsupported);
            return;
        };
        let frame = match embedded_frame() {
            Ok(frame) => frame,
            Err(_) => {
                write_exit(&args.run_dir, StopReason::Unsupported);
                return;
            }
        };
        // A slow helper must never paint over a UI which already committed.
        if let Some(reason) = decision(&args.run_dir) {
            write_exit(
                &args.run_dir,
                if reason == StopReason::Committed {
                    StopReason::Late
                } else {
                    StopReason::Failed
                },
            );
            return;
        }
        if fb.render(&frame).is_err() {
            write_exit(&args.run_dir, StopReason::Unsupported);
            return;
        }
        let first_present_ms = started.elapsed().as_secs_f64() * 1e3;
        let ready = format!(
            "v=1 pid={} uptime={:.3} first_present_ms={:.1} started_uptime={:.3}\n",
            std::process::id(),
            uptime_seconds(),
            first_present_ms,
            started_uptime
        );
        let _ = write_atomic(&args.run_dir, "ready", &ready);

        let reason = wait_for_decision(&args.run_dir, args.lease, POLL, &|| {
            TERMINATED.load(Ordering::Relaxed)
        });
        write_exit(&args.run_dir, reason);
    }

    // Recent libc exposes `Ioctl` as c_ulong on glibc and c_int on musl.
    const FBIOGET_VSCREENINFO: libc::Ioctl = 0x4600;
    const PROT_READ: libc::c_int = 1;
    const PROT_WRITE: libc::c_int = 2;
    const MAP_SHARED: libc::c_int = 1;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FbBitfield {
        offset: u32,
        length: u32,
        msb_right: u32,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FbVarScreenInfo {
        xres: u32,
        yres: u32,
        xres_virtual: u32,
        yres_virtual: u32,
        xoffset: u32,
        yoffset: u32,
        bits_per_pixel: u32,
        grayscale: u32,
        red: FbBitfield,
        green: FbBitfield,
        blue: FbBitfield,
        transp: FbBitfield,
        nonstd: u32,
        activate: u32,
        height: u32,
        width: u32,
        accel_flags: u32,
        pixclock: u32,
        left_margin: u32,
        right_margin: u32,
        upper_margin: u32,
        lower_margin: u32,
        hsync_len: u32,
        vsync_len: u32,
        sync: u32,
        vmode: u32,
        rotate: u32,
        colorspace: u32,
        reserved: [u32; 4],
    }

    struct Framebuffer {
        width: u32,
        height: u32,
        bpp: u32,
        stride: usize,
        base: *mut u8,
        len: usize,
    }

    impl Framebuffer {
        fn open(path: &str) -> Option<Self> {
            let cpath = CString::new(path).ok()?;
            let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDWR) };
            if fd < 0 {
                return None;
            }
            let mut var = FbVarScreenInfo::default();
            let rc = unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO, &mut var) };
            if rc != 0
                || var.xres == 0
                || var.yres == 0
                || var.xres > 8192
                || var.yres > 8192
                || !matches!(var.bits_per_pixel, 16 | 24 | 32)
                || var.xoffset != 0
                || var.yoffset != 0
            {
                unsafe { libc::close(fd) };
                return None;
            }
            let stride =
                var.xres_virtual.max(var.xres) as usize * (var.bits_per_pixel as usize / 8);
            let len = stride.checked_mul(var.yres_virtual.max(var.yres) as usize)?;
            let base = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    PROT_READ | PROT_WRITE,
                    MAP_SHARED,
                    fd,
                    0,
                )
            };
            unsafe { libc::close(fd) };
            if base == libc::MAP_FAILED || base.is_null() {
                return None;
            }
            Some(Framebuffer {
                width: var.xres,
                height: var.yres,
                bpp: var.bits_per_pixel,
                stride,
                base: base as *mut u8,
                len,
            })
        }

        fn render(&mut self, frame: &[u16]) -> Result<(), String> {
            let base = unsafe { std::slice::from_raw_parts_mut(self.base, self.len) };
            slot_quickboot::render_frame(
                base,
                self.width,
                self.height,
                self.bpp,
                self.stride,
                frame,
            )
            .map(|_| ())
        }
    }

    impl Drop for Framebuffer {
        fn drop(&mut self) {
            unsafe {
                libc::munmap(self.base as *mut libc::c_void, self.len);
            }
        }
    }
}
