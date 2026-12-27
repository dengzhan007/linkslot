//! `slot-bootanim`: PaperPlane's GBA BIOS boot animation player.
//!
//! Run from `/frontend/linkslot/start.sh` before the frontend when
//! `boot_intro.conf` selects `mode=gba_bios`.  Decodes the SBAN frames onto
//! `/dev/fb0` (DRM fbdev emulation on PaperPlane's mainline kernel) and plays
//! the 48 kHz WAV through ALSA, then exits so the frontend takes over the
//! final frame.  Exits at once (status 0) when the animation is disabled or
//! unavailable, so it can never hold up the boot.
//!
//!   slot-bootanim [--root CARD_ROOT] [--fb /dev/fb0] [--info]

use std::path::PathBuf;
use std::process::ExitCode;

use slot_bootanim::{
    conf_value, parse_anim, parse_wav, should_play, volume_percent, ANIM_REL, CONF_REL, STATE_REL,
    WAV_REL,
};

struct Args {
    root: PathBuf,
    /// Framebuffer node used by the Unix player; parsed on every platform.
    #[cfg_attr(not(unix), allow(dead_code))]
    fb: String,
    info: bool,
}

fn parse_args() -> Args {
    let mut root = std::env::var_os("SLOT_ROOT")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| PathBuf::from("/mnt/sdcard"));
    let mut fb = "/dev/fb0".to_string();
    let mut info = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => {
                if let Some(v) = args.next() {
                    root = PathBuf::from(v);
                }
            }
            "--fb" => {
                if let Some(v) = args.next() {
                    fb = v;
                }
            }
            "--info" => info = true,
            _ => {}
        }
    }
    Args { root, fb, info }
}

fn main() -> ExitCode {
    let args = parse_args();
    let conf = std::fs::read_to_string(args.root.join(CONF_REL)).unwrap_or_default();
    let state = std::fs::read_to_string(args.root.join(STATE_REL)).ok();
    if !should_play(&conf, state.as_deref()) {
        if args.info {
            println!("disabled (mode={})", conf_value(&conf, "mode").unwrap_or("static"));
        }
        return ExitCode::SUCCESS;
    }
    let anim_data = match std::fs::read(args.root.join(ANIM_REL)) {
        Ok(data) => data,
        Err(e) => {
            if args.info {
                println!("no animation: {e}");
            }
            return ExitCode::SUCCESS;
        }
    };
    let anim = match parse_anim(&anim_data) {
        Ok(anim) => anim,
        Err(e) => {
            eprintln!("slot-bootanim: {e}");
            return ExitCode::SUCCESS;
        }
    };
    let wav_data = std::fs::read(args.root.join(WAV_REL)).unwrap_or_default();
    let wav = parse_wav(&wav_data).ok();
    let volume = volume_percent(&conf, state.as_deref());
    if args.info {
        println!(
            "frames={} fps={} duration_ms={} wav={} volume={}",
            anim.header.frame_count,
            anim.header.fps,
            anim.header.frame_count as u32 * 1000 / anim.header.fps.max(1) as u32,
            wav.as_ref()
                .map(|w| format!("{}Hz/{}ch/{}bit/{}B", w.sample_rate, w.channels, w.bits, w.data_len))
                .unwrap_or_else(|| "none".into()),
            volume
        );
        return ExitCode::SUCCESS;
    }
    #[cfg(unix)]
    {
        // On PaperPlane, `slot` itself renders the GBA BIOS animation with full
        // shader/color-correction/mask/aspect-fit fill and AlsaSink audio.
        // Older rootfs images whose `start.sh` still invokes `slot-bootanim`
        // only need `bootanim.played` marked to suppress the static quickboot
        // splash before handing off immediately to `slot`.
        if std::env::var_os("PAPERPLANE_RUN").is_some()
            || std::env::var("SLOT_PLATFORM")
                .is_ok_and(|v| v.eq_ignore_ascii_case("paperplane"))
        {
            mark_bootanim_played();
            return ExitCode::SUCCESS;
        }
        unix_play::play(&args.fb, &anim_data, &anim, &wav_data, wav.as_ref(), volume);
    }
    ExitCode::SUCCESS
}

/// Tell start.sh that this boot really put the BIOS animation on fb0, so it
/// must not layer slot-quickboot over the held final frame.  Disabled,
/// missing-resource and failed-fb runs return before this is ever called.
#[cfg(unix)]
fn mark_bootanim_played() {
    let Some(dir) = std::env::var_os("SLOT_QUICKBOOT_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    if !dir.is_absolute() || !dir.is_dir() {
        return;
    }
    let _ = std::fs::write(
        dir.join("bootanim.played"),
        format!("v=1 pid={}\n", std::process::id()),
    );
}

#[cfg(unix)]
mod unix_play {
    use std::ffi::{c_int, c_uint, c_void, CString};
    use std::time::{Duration, Instant};

    use slot_bootanim::{decode_frame, fit_rect, Anim, Wav, GBA_H, GBA_W};

    const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
    const PROT_READ: c_int = 1;
    const PROT_WRITE: c_int = 2;
    const MAP_SHARED: c_int = 1;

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
            if rc != 0 || var.xres == 0 || var.yres == 0 || var.bits_per_pixel < 16 {
                unsafe { libc::close(fd) };
                return None;
            }
            let stride = var.xres_virtual.max(var.xres) as usize * (var.bits_per_pixel as usize / 8);
            let len = stride * var.yres_virtual.max(var.yres) as usize;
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
                base: base as *mut u8,
                len,
            })
        }

        fn clear(&mut self) {
            unsafe { std::ptr::write_bytes(self.base, 0, self.len) };
        }

        fn blit(&mut self, frame: &[u16], fx: u32, fy: u32, fw: u32, fh: u32) {
            let bpp = self.bpp / 8;
            if bpp < 2 || bpp > 4 {
                return;
            }
            let row = self.width as usize * bpp as usize;
            for dy in 0..fh {
                let sy = (dy * GBA_H / fh) as usize;
                let y = fy + dy;
                if y >= self.height {
                    break;
                }
                let dst_row = unsafe { self.base.add(y as usize * row) };
                for dx in 0..fw {
                    let sx = (dx * GBA_W / fw) as usize;
                    let x = fx + dx;
                    if x >= self.width {
                        break;
                    }
                    let px = frame[sy * GBA_W as usize + sx];
                    let r5 = ((px >> 11) & 0x1f) as u32;
                    let g6 = ((px >> 5) & 0x3f) as u32;
                    let b5 = (px & 0x1f) as u32;
                    let r = (r5 << 3) | (r5 >> 2);
                    let g = (g6 << 2) | (g6 >> 4);
                    let b = (b5 << 3) | (b5 >> 2);
                    let off = x as usize * bpp as usize;
                    unsafe {
                        match bpp {
                            2 => std::ptr::write_unaligned(dst_row.add(off) as *mut u16, px),
                            3 => {
                                *dst_row.add(off) = b as u8;
                                *dst_row.add(off + 1) = g as u8;
                                *dst_row.add(off + 2) = r as u8;
                            }
                            _ => std::ptr::write_unaligned(
                                dst_row.add(off) as *mut u32,
                                (r << 16) | (g << 8) | b,
                            ),
                        }
                    }
                }
            }
        }
    }

    impl Drop for Framebuffer {
        fn drop(&mut self) {
            unsafe { libc::munmap(self.base as *mut c_void, self.len) };
        }
    }

    pub fn play(fb_path: &str, anim_data: &[u8], anim: &Anim, wav_data: &[u8], wav: Option<&Wav>, volume: u8) {
        let Some(mut fb) = Framebuffer::open(fb_path) else {
            return;
        };
        fb.clear();
        let (fx, fy, fw, fh) = fit_rect(GBA_W, GBA_H, fb.width, fb.height);
        let audio = if volume > 0 {
            wav.and_then(|w| {
                let pcm = wav_data.get(w.data_offset..w.data_offset + w.data_len)?.to_vec();
                let rate = w.sample_rate;
                let channels = w.channels;
                Some(std::thread::spawn(move || play_audio(&pcm, rate, channels, volume)))
            })
        } else {
            None
        };
        let fps = anim.header.fps.max(1) as u64;
        let period = Duration::from_micros(1_000_000 / fps);
        let start = Instant::now();
        let mut pixels = Vec::new();
        let mut marked_played = false;
        for (index, &(a, b)) in anim.frames.iter().enumerate() {
            let Some(rle) = anim_data.get(a..b) else {
                break;
            };
            if decode_frame(rle, &mut pixels).is_err() {
                break;
            }
            fb.blit(&pixels, fx, fy, fw, fh);
            if !marked_played && matches!(fb.bpp, 16 | 24 | 32) {
                marked_played = true;
                crate::mark_bootanim_played();
            }
            let target = start + period * (index as u32 + 1);
            if let Some(left) = target.checked_duration_since(Instant::now()) {
                std::thread::sleep(left);
            }
        }
        // Hold the final frame (the BIOS fades to white) until the chime tail
        // has finished, then let the frontend take over the framebuffer.
        if let Some(handle) = audio {
            let _ = handle.join();
        } else if let Some(w) = wav {
            let bytes_per_frame = (w.channels.max(1) as u64) * (w.bits.max(8) as u64 / 8);
            let frames = w.data_len as u64 / bytes_per_frame.max(1);
            let total = Duration::from_secs_f64(frames as f64 / w.sample_rate.max(1) as f64);
            if let Some(left) = (start + total).checked_duration_since(Instant::now()) {
                std::thread::sleep(left);
            }
        }
    }

    const SND_PCM_STREAM_PLAYBACK: c_int = 0;
    const SND_PCM_FORMAT_S16_LE: c_int = 2;
    const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;

    type PcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const libc::c_char, c_int, c_int) -> c_int;
    type PcmSetParams = unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
    type PcmWritei = unsafe extern "C" fn(*mut c_void, *const c_void, libc::c_ulong) -> libc::c_long;
    type PcmRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
    type PcmDrain = unsafe extern "C" fn(*mut c_void) -> c_int;
    type PcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;

    /// Play interleaved s16le PCM through ALSA (`plug:default` then `default`).
    /// Any failure is silent: the animation still plays without sound.
    pub fn play_audio(pcm: &[u8], rate: u32, channels: u16, volume: u8) {
        let Ok(lib) = (unsafe { libloading::Library::new("libasound.so.2") })
            .or_else(|_| unsafe { libloading::Library::new("libasound.so") })
        else {
            return;
        };
        let sym = |name: &str| -> Option<*const c_void> {
            unsafe { lib.get::<*const c_void>(name.as_bytes()).ok().map(|s| *s) }
        };
        let (Some(open), Some(set_params), Some(writei), Some(recover), Some(drain), Some(close)) = (
            sym("snd_pcm_open\0"),
            sym("snd_pcm_set_params\0"),
            sym("snd_pcm_writei\0"),
            sym("snd_pcm_recover\0"),
            sym("snd_pcm_drain\0"),
            sym("snd_pcm_close\0"),
        ) else {
            return;
        };
        let open: PcmOpen = unsafe { std::mem::transmute(open) };
        let set_params: PcmSetParams = unsafe { std::mem::transmute(set_params) };
        let writei: PcmWritei = unsafe { std::mem::transmute(writei) };
        let recover: PcmRecover = unsafe { std::mem::transmute(recover) };
        let drain: PcmDrain = unsafe { std::mem::transmute(drain) };
        let close: PcmClose = unsafe { std::mem::transmute(close) };

        let channels = channels.max(1) as u32;
        let frame_bytes = (channels * 2) as usize;
        let mut pcm_out = pcm.to_vec();
        if volume < 100 {
            let gain = volume as i32;
            for chunk in pcm_out.chunks_exact_mut(2) {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
                let v = (s * gain / 100).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                chunk.copy_from_slice(&v.to_le_bytes());
            }
        }
        for name in ["plug:default", "default"] {
            let Ok(cname) = CString::new(name) else {
                continue;
            };
            let mut handle: *mut c_void = std::ptr::null_mut();
            if unsafe { open(&mut handle, cname.as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) } < 0 || handle.is_null() {
                continue;
            }
            if unsafe {
                set_params(
                    handle,
                    SND_PCM_FORMAT_S16_LE,
                    SND_PCM_ACCESS_RW_INTERLEAVED,
                    channels,
                    rate,
                    1,
                    60_000,
                )
            } < 0
            {
                unsafe { close(handle) };
                continue;
            }
            let frames_per_chunk = 1024usize;
            let chunk_bytes = frames_per_chunk * frame_bytes;
            let mut offset = 0usize;
            while offset < pcm_out.len() {
                let end = (offset + chunk_bytes).min(pcm_out.len());
                let bytes = &pcm_out[offset..end];
                let frames = (bytes.len() / frame_bytes).max(1);
                let n = unsafe { writei(handle, bytes.as_ptr() as *const c_void, frames as libc::c_ulong) };
                if n < 0 {
                    if unsafe { recover(handle, n as c_int, 1) } < 0 {
                        break;
                    }
                }
                offset = end;
            }
            unsafe {
                drain(handle);
                close(handle);
            }
            return;
        }
    }
}
