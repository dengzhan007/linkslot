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
    /// OS-badge liquid wave (20 fps) while waiting for linkSlot's first
    /// committed frame.  Enabled by `start.sh` with `--wave` unless the Web
    /// setting stores `wave_anim=0` (default on; the helper itself stays
    /// static unless the flag is passed).
    wave: bool,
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
        wave: false,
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
            "--wave" => args.wave = true,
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
    if args.info {
        println!(
            "slot-quickboot {} protocol={} frame={}x{} rle_bytes={} lease_ms={} static_baked=1 wave=1",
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

#[cfg(unix)]
mod unix {
    use super::*;
    use slot_quickboot::{
        decision, embedded_frame, wait_for_decision, wave_ramp_q8, WAVE_FRAME_MS, WAVE_PHASES,
    };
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
        let wave_started = Instant::now();
        if args.wave {
            // Let linkSlot's scan / font / upload work win any CPU contention:
            // with the lower priority a late wave frame is simply skipped.
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 5);
            }
        }
        let reason = if args.wave {
            wait_with_wave(&mut fb, &frame, args, wave_started)
        } else {
            wait_for_decision(&args.run_dir, args.lease, POLL, &|| {
                TERMINATED.load(Ordering::Relaxed)
            })
        };
        write_exit(&args.run_dir, reason);
    }

    /// Interleave the 20 fps OS-badge wave with the same 20 ms decision poll
    /// used by `wait_for_decision`.  Every phase is derived from wall-clock
    /// time since the first frame was presented, so a delayed wake skips
    /// straight to the current phase instead of replaying missed frames.
    fn wait_with_wave(
        fb: &mut Framebuffer,
        frame: &[u16],
        args: &Args,
        wave_started: Instant,
    ) -> StopReason {
        let lease_end = Instant::now() + args.lease;
        let mut next_tick_ms = WAVE_FRAME_MS;
        loop {
            if TERMINATED.load(Ordering::Relaxed) {
                return StopReason::Parent;
            }
            if let Some(reason) = decision(&args.run_dir) {
                return reason;
            }
            let now = Instant::now();
            if now >= lease_end {
                return StopReason::Timeout;
            }
            let elapsed_ms = wave_started.elapsed().as_millis() as u64;
            if elapsed_ms >= next_tick_ms {
                let phase = ((elapsed_ms / WAVE_FRAME_MS) % WAVE_PHASES as u64) as usize;
                let _ = fb.render_wave(frame, phase, wave_ramp_q8(elapsed_ms));
                next_tick_ms = (elapsed_ms / WAVE_FRAME_MS + 1) * WAVE_FRAME_MS;
            }
            let until_tick = Duration::from_millis(next_tick_ms.saturating_sub(elapsed_ms));
            let lease_left = lease_end.saturating_duration_since(Instant::now());
            let nap = POLL.min(until_tick).min(lease_left);
            if !nap.is_zero() {
                std::thread::sleep(nap.max(Duration::from_millis(1)));
            }
        }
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

        fn render_wave(&mut self, frame: &[u16], phase: usize, ramp_q8: i32) -> Result<(), String> {
            let base = unsafe { std::slice::from_raw_parts_mut(self.base, self.len) };
            slot_quickboot::render_wave_patch(
                base,
                self.width,
                self.height,
                self.bpp,
                self.stride,
                frame,
                phase,
                ramp_q8,
            )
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
