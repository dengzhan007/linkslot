//! Host-mode cartridge-switch sound effects.
//!
//! The handheld plays a short cartridge-switch sound while browsing a shelf
//! (`linkSlot/Config/switch_sfx.json`: `cart_tick`, `cart_slide`, `cart_blip`
//! or `off`).  linkDock mirrors that choice and the handheld's volume so
//! moving the selection on the TV plays the same tick through the H700's
//! HDMI card, with no dependency on linkSlot running at the same time.
//!
//! The three built-in waveforms are kept in sync with linkSlot's
//! `crates/slot/src/audio/switch_sfx.rs`.

#![cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]

use std::fs;
use std::path::Path;

const SWITCH_SFX_HZ: u32 = 48_000;
const SWITCH_SFX_REL: &str = "linkSlot/Config/switch_sfx.json";
const SLOT_STATE_REL: &str = "linkSlot/Config/slot.state";
const DEFAULT_SWITCH_VOLUME: u8 = 75;
const DEFAULT_OUTPUT_VOLUME: u8 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartSfxKind {
    Tick,
    Slide,
    Blip,
}

impl CartSfxKind {
    pub fn name(self) -> &'static str {
        match self {
            CartSfxKind::Tick => "cart_tick",
            CartSfxKind::Slide => "cart_slide",
            CartSfxKind::Blip => "cart_blip",
        }
    }

    fn synth(self) -> Vec<i16> {
        match self {
            CartSfxKind::Tick => normalize_to_i16(synth_cart_tick(), 0.42),
            CartSfxKind::Slide => normalize_to_i16(synth_cart_slide(), 0.44),
            CartSfxKind::Blip => normalize_to_i16(synth_cart_blip(), 0.26),
        }
    }
}

#[derive(serde::Deserialize, Default)]
struct SwitchSfxFile {
    #[serde(default)]
    cart_sfx: Option<String>,
    #[serde(default)]
    volume: Option<u8>,
}

/// Resolve linkSlot's persisted cartridge-switch choice and effective gain.
///
/// `gain` follows linkSlot's two-stage mix: the switch-SFX volume is linear,
/// while linkSlot's output volume is squared (`volume::gain`).  A muted
/// output silences the effect.
fn parse_settings(switch_json: Option<&str>, slot_state: Option<&str>) -> (Option<CartSfxKind>, f32) {
    let cfg: SwitchSfxFile = switch_json
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let kind = match cfg
        .cart_sfx
        .as_deref()
        .unwrap_or("cart_tick")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "cart_slide" => Some(CartSfxKind::Slide),
        "cart_blip" => Some(CartSfxKind::Blip),
        "off" => None,
        _ => Some(CartSfxKind::Tick),
    };

    let mut output_volume = DEFAULT_OUTPUT_VOLUME;
    let mut muted = false;
    if let Some(text) = slot_state {
        for line in text.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("volume=") {
                if let Ok(volume) = value.trim().parse::<u8>() {
                    output_volume = volume.min(100);
                }
            } else if let Some(value) = line.strip_prefix("muted=") {
                let value = value.trim();
                muted = value == "1" || value.eq_ignore_ascii_case("true");
            }
        }
    }
    if muted {
        output_volume = 0;
    }

    let switch_gain = cfg.volume.unwrap_or(DEFAULT_SWITCH_VOLUME).clamp(1, 100) as f32 / 100.0;
    let out = output_volume as f32 / 100.0;
    (kind, switch_gain * out * out)
}

pub struct CartSfxPlayer {
    kind: Option<CartSfxKind>,
    gain: f32,
    #[cfg(target_os = "linux")]
    tx: Option<std::sync::mpsc::Sender<CartSfxKind>>,
}

impl CartSfxPlayer {
    pub fn load(root: &Path) -> Self {
        let switch_json = fs::read_to_string(root.join(SWITCH_SFX_REL)).ok();
        let slot_state = fs::read_to_string(root.join(SLOT_STATE_REL)).ok();
        let (kind, gain) = parse_settings(switch_json.as_deref(), slot_state.as_deref());
        #[cfg(target_os = "linux")]
        let tx = if kind.is_some() && gain > 0.0 {
            spawn_worker(gain)
        } else {
            None
        };
        CartSfxPlayer {
            kind,
            gain,
            #[cfg(target_os = "linux")]
            tx,
        }
    }

    pub fn kind_name(&self) -> Option<&'static str> {
        self.kind.map(CartSfxKind::name)
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    pub fn is_audible(&self) -> bool {
        self.kind.is_some() && self.gain > 0.0
    }

    pub fn play(&self) {
        if self.is_audible() {
            #[cfg(target_os = "linux")]
            if let (Some(tx), Some(kind)) = (&self.tx, self.kind) {
                let _ = tx.send(kind);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn render_cart_stereo(kind: CartSfxKind, gain: f32) -> Vec<i16> {
    let mono = kind.synth();
    let gain = gain.clamp(0.0, 1.0);
    let mut out = Vec::with_capacity(mono.len() * 2);
    for sample in mono {
        let value = (sample as f32 * gain).clamp(-32768.0, 32767.0) as i16;
        out.push(value);
        out.push(value);
    }
    out
}

#[cfg(target_os = "linux")]
fn spawn_worker(gain: f32) -> Option<std::sync::mpsc::Sender<CartSfxKind>> {
    use std::sync::mpsc;
    use std::thread;

    let (tx, rx) = mpsc::channel::<CartSfxKind>();
    let spawned = thread::Builder::new()
        .name("linkdock-audio".into())
        .spawn(move || {
            let mut out = match AlsaOut::open() {
                Ok(out) => out,
                Err(err) => {
                    eprintln!("linkdock: audio: {err}");
                    return;
                }
            };
            while let Ok(kind) = rx.recv() {
                let samples = render_cart_stereo(kind, gain);
                if let Err(err) = out.write(&samples) {
                    eprintln!("linkdock: audio: write failed: {err}");
                    match AlsaOut::open() {
                        Ok(reopened) => out = reopened,
                        Err(open_err) => {
                            eprintln!("linkdock: audio: {open_err}");
                            return;
                        }
                    }
                }
            }
        });
    match spawned {
        Ok(_) => Some(tx),
        Err(err) => {
            eprintln!("linkdock: audio: cannot start playback thread: {err}");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Linux ALSA output (dynamic load, same device chain linkSlot uses for host games)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod alsa_out {
    use libloading::Library;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
    use std::ptr;

    const SND_PCM_STREAM_PLAYBACK: c_int = 0;
    const SND_PCM_FORMAT_S16_LE: c_int = 2;
    const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
    const CHANNELS: c_uint = 2;
    const LATENCY_US: c_uint = 40_000;
    const OUTPUT_HZ: u32 = 48_000;
    const DEVICES: [&str; 6] = [
        "plughw:CARD=ahubhdmi,DEV=0",
        "plughw:ahubhdmi",
        "plug:default",
        "default",
        "plughw:0,0",
        "hw:0,0",
    ];

    type PcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
    type PcmSetParams =
        unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
    type PcmWritei = unsafe extern "C" fn(*mut c_void, *const c_void, u64) -> i64;
    type PcmRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
    type PcmDrop = unsafe extern "C" fn(*mut c_void) -> c_int;
    type PcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;
    type StrError = unsafe extern "C" fn(c_int) -> *const c_char;

    pub struct AlsaOut {
        writei: PcmWritei,
        recover: PcmRecover,
        drop: PcmDrop,
        close: PcmClose,
        strerror: StrError,
        pcm: *mut c_void,
        _lib: Library,
    }

    impl AlsaOut {
        pub fn open() -> Result<Self, String> {
            let lib = unsafe { Library::new("libasound.so.2") }
                .or_else(|_| unsafe { Library::new("libasound.so") })
                .map_err(|err| format!("libasound unavailable: {err}"))?;
            let set_params: libloading::Symbol<PcmSetParams> = unsafe {
                lib.get(b"snd_pcm_set_params\0")
                    .map_err(|err| format!("snd_pcm_set_params: {err}"))?
            };
            let open: libloading::Symbol<PcmOpen> = unsafe {
                lib.get(b"snd_pcm_open\0")
                    .map_err(|err| format!("snd_pcm_open: {err}"))?
            };
            let writei: libloading::Symbol<PcmWritei> = unsafe {
                lib.get(b"snd_pcm_writei\0")
                    .map_err(|err| format!("snd_pcm_writei: {err}"))?
            };
            let recover: libloading::Symbol<PcmRecover> = unsafe {
                lib.get(b"snd_pcm_recover\0")
                    .map_err(|err| format!("snd_pcm_recover: {err}"))?
            };
            let drop_pcm: libloading::Symbol<PcmDrop> = unsafe {
                lib.get(b"snd_pcm_drop\0")
                    .map_err(|err| format!("snd_pcm_drop: {err}"))?
            };
            let close: libloading::Symbol<PcmClose> = unsafe {
                lib.get(b"snd_pcm_close\0")
                    .map_err(|err| format!("snd_pcm_close: {err}"))?
            };
            let strerror: libloading::Symbol<StrError> = unsafe {
                lib.get(b"snd_strerror\0")
                    .map_err(|err| format!("snd_strerror: {err}"))?
            };
            let (set_params, open, writei, recover, drop_pcm, close, strerror) = (
                *set_params,
                *open,
                *writei,
                *recover,
                *drop_pcm,
                *close,
                *strerror,
            );
            let message = |err: c_int| -> String {
                let text = unsafe { strerror(err) };
                if text.is_null() {
                    format!("error {err}")
                } else {
                    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
                }
            };
            let mut last = "no audio device".to_string();
            // HDMI card ids differ between kernels: PaperPlane's sunxi_v2
            // machine driver registers `HDMI` (soundcard-mach,name), while
            // older images shipped `ahubhdmi`.  Prefer whatever
            // /proc/asound/cards actually lists as HDMI, then the fallbacks.
            let mut candidates: Vec<String> = Vec::new();
            let proc_text = std::fs::read_to_string("/proc/asound/cards").unwrap_or_default();
            for id in crate::hw::hdmi_audio::hdmi_card_ids_from_proc(&proc_text) {
                for name in [format!("plughw:CARD={id},DEV=0"), format!("plughw:{id}")] {
                    if !candidates.contains(&name) {
                        candidates.push(name);
                    }
                }
            }
            for name in DEVICES {
                let name = name.to_string();
                if !candidates.contains(&name) {
                    candidates.push(name);
                }
            }
            for name in &candidates {
                let name = name.as_str();
                let Ok(cname) = CString::new(name) else {
                    continue;
                };
                let mut pcm: *mut c_void = ptr::null_mut();
                let err = unsafe { open(&mut pcm, cname.as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) };
                if err < 0 || pcm.is_null() {
                    last = format!("{name}: {}", message(err));
                    continue;
                }
                let err = unsafe {
                    set_params(
                        pcm,
                        SND_PCM_FORMAT_S16_LE,
                        SND_PCM_ACCESS_RW_INTERLEAVED,
                        CHANNELS,
                        OUTPUT_HZ,
                        1,
                        LATENCY_US,
                    )
                };
                if err < 0 {
                    unsafe { close(pcm) };
                    last = format!("{name}: {}", message(err));
                    continue;
                }
                eprintln!("linkdock: audio: cart sfx output {name} at {OUTPUT_HZ} Hz");
                return Ok(AlsaOut {
                    writei,
                    recover,
                    drop: drop_pcm,
                    close,
                    strerror,
                    pcm,
                    _lib: lib,
                });
            }
            Err(last)
        }

        pub fn write(&mut self, stereo: &[i16]) -> Result<(), String> {
            let total = stereo.len() / 2;
            let mut written = 0usize;
            while written < total {
                let frames = unsafe {
                    (self.writei)(
                        self.pcm,
                        stereo[written * 2..].as_ptr() as *const c_void,
                        (total - written) as u64,
                    )
                };
                if frames < 0 {
                    let err = unsafe { (self.recover)(self.pcm, frames as c_int, 1) };
                    if err < 0 {
                        return Err(self.message(err));
                    }
                    continue;
                }
                if frames == 0 {
                    return Err("audio device wrote zero frames".to_string());
                }
                written += frames as usize;
            }
            Ok(())
        }

        fn message(&self, err: c_int) -> String {
            let text = unsafe { (self.strerror)(err) };
            if text.is_null() {
                format!("error {err}")
            } else {
                unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
            }
        }
    }

    impl Drop for AlsaOut {
        fn drop(&mut self) {
            if !self.pcm.is_null() {
                unsafe {
                    (self.drop)(self.pcm);
                    (self.close)(self.pcm);
                }
                self.pcm = ptr::null_mut();
            }
        }
    }
}

#[cfg(target_os = "linux")]
use alsa_out::AlsaOut;

// ---------------------------------------------------------------------------
// Procedural synthesis (mirrors linkSlot's cartridge-switch sounds)
// ---------------------------------------------------------------------------

use std::f32::consts::TAU;

/// Deterministic LCG noise in [-1, 1] so synthesized clicks are reproducible.
struct Noise(u32);
impl Noise {
    fn new(seed: u32) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        let u = (self.0 >> 8) as f32 / ((1u32 << 24) as f32);
        u * 2.0 - 1.0
    }
}

/// Simple 1-pole low-pass filter.
fn lowpass(buf: &mut [f32], cutoff_hz: f32) {
    let rc = 1.0 / (TAU * cutoff_hz);
    let dt = 1.0 / SWITCH_SFX_HZ as f32;
    let alpha = dt / (rc + dt);
    let mut y = 0.0f32;
    for s in buf.iter_mut() {
        y += alpha * (*s - y);
        *s = y;
    }
}

/// Simple 1-pole high-pass filter.
fn highpass(buf: &mut [f32], cutoff_hz: f32) {
    let rc = 1.0 / (TAU * cutoff_hz);
    let dt = 1.0 / SWITCH_SFX_HZ as f32;
    let alpha = rc / (rc + dt);
    let mut prev_x = 0.0f32;
    let mut prev_y = 0.0f32;
    for s in buf.iter_mut() {
        let x = *s;
        let y = alpha * (prev_y + x - prev_x);
        prev_x = x;
        prev_y = y;
        *s = y;
    }
}

fn pulse_wave(phase: f32, duty: f32) -> f32 {
    if phase.fract() < duty {
        1.0
    } else {
        -1.0
    }
}

fn triangle_wave(phase: f32) -> f32 {
    let p = phase.fract();
    if p < 0.25 {
        4.0 * p
    } else if p < 0.75 {
        2.0 - 4.0 * p
    } else {
        4.0 * p - 4.0
    }
}

fn normalize_to_i16(mut buf: Vec<f32>, target_peak: f32) -> Vec<i16> {
    if buf.is_empty() {
        return Vec::new();
    }
    let head = (SWITCH_SFX_HZ as usize / 4000).min(buf.len() / 4);
    for (i, sample) in buf.iter_mut().take(head).enumerate() {
        *sample *= i as f32 / head.max(1) as f32;
    }
    let tail = (SWITCH_SFX_HZ as usize * 25 / 10000).min(buf.len() / 2);
    for i in 0..tail {
        let idx = buf.len() - 1 - i;
        buf[idx] *= i as f32 / tail.max(1) as f32;
    }
    let peak = buf.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    if peak > 1e-6 {
        let scale = target_peak / peak;
        for s in &mut buf {
            *s *= scale;
        }
    }
    buf.into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect()
}

fn remove_dc(buf: &mut [f32]) {
    if buf.is_empty() {
        return;
    }
    let mean = buf.iter().sum::<f32>() / buf.len() as f32;
    for s in buf {
        *s -= mean;
    }
}

/// 轻咔 — single soft ABS/wooden detent tick (~50 ms).
fn synth_cart_tick() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.050) as usize;
    let mut rng = Noise::new(0x51A7_0001);
    let mut click = vec![0.0f32; n];
    for s in &mut click {
        *s = rng.next();
    }
    lowpass(&mut click, 5600.0);
    highpass(&mut click, 1900.0);
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        click[i] *= (-t / 0.0019).exp() * (1.0 - (-t / 0.00024).exp());
        let mut body = 0.0f32;
        for &(freq, tau, amp) in &[
            (520.0f32, 0.0062f32, 0.26f32),
            (1180.0, 0.0044, 0.50),
            (2480.0, 0.0023, 0.34),
            (4200.0, 0.0012, 0.18),
        ] {
            body += amp * (TAU * freq * t).sin() * (-t / tau).exp();
        }
        body += 0.10 * (TAU * 1568.0 * t).sin() * (-t / 0.0075).exp();
        *s = 1.15 * click[i] + 0.85 * body;
    }
    remove_dc(&mut out);
    out
}

/// 轻扫 — soft rising slide of air, then a small seating tick (~102 ms).
fn synth_cart_slide() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.102) as usize;
    let slide_end = 0.046f32;

    let mut rng = Noise::new(0x51A7_0002);
    let mut src = vec![0.0f32; n];
    for s in &mut src {
        *s = rng.next();
    }
    let mut slide = vec![0.0f32; n];
    let (mut low, mut band) = (0.0f32, 0.0f32);
    let damp = 1.0f32 / 1.55f32;
    for i in 0..n {
        let t = i as f32 / sr;
        let u = (t / slide_end).clamp(0.0, 1.0);
        let fc = 850.0 * (3600.0f32 / 850.0).powf(u);
        let f = 2.0 * (std::f32::consts::PI * fc / sr).sin();
        low += f * band;
        let high = src[i] - low - damp * band;
        band += f * high;
        slide[i] = band;
    }

    let mut rng_air = Noise::new(0x51A7_0003);
    let mut air = vec![0.0f32; n];
    for s in &mut air {
        *s = rng_air.next();
    }
    highpass(&mut air, 5200.0);

    let mut rng_tick = Noise::new(0x51A7_0004);
    let mut raw_tick = vec![0.0f32; n];
    for s in &mut raw_tick {
        *s = rng_tick.next();
    }
    lowpass(&mut raw_tick, 6900.0);
    highpass(&mut raw_tick, 2500.0);

    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let u = (t / slide_end).clamp(0.0, 1.0);
        let env = if t < slide_end {
            u.powf(1.45) * (1.0 - u).powf(0.22) * 1.15
        } else {
            0.0
        };
        let slide_sig = (slide[i] + air[i] * 0.12) * env * 1.50;
        let mut tick_sig = 0.0f32;
        let mut body = 0.0f32;
        let tk = t - 0.045;
        if tk >= 0.0 {
            tick_sig = raw_tick[i] * (-tk / 0.00135).exp() * (1.0 - (-tk / 0.00022).exp());
            for &(freq, tau, amp) in &[
                (175.0f32, 0.011f32, 0.30f32),
                (1500.0, 0.0032, 0.46),
                (3050.0, 0.0018, 0.30),
            ] {
                body += amp * (TAU * freq * tk).sin() * (-tk / tau).exp();
            }
        }
        *s = slide_sig + tick_sig * 1.15 + body * 0.75;
    }
    lowpass(&mut out, 7200.0);
    remove_dc(&mut out);
    out
}

/// 复古轻点 — neutral retro chip C6→G6 two-note cursor blip (~70 ms).
fn synth_cart_blip() -> Vec<f32> {
    let sr = SWITCH_SFX_HZ as f32;
    let n = (sr * 0.070) as usize;
    let (f1, f2) = (1046.50f32, 1567.98f32);
    let mut out = vec![0.0f32; n];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let e1 = (1.0 - (-t / 0.0008).exp()) * (-t / 0.017).exp();
        let mut v = (0.85 * triangle_wave(f1 * t) + 0.10 * pulse_wave(f1 * t, 0.50)) * e1 * 0.70;
        let t2 = t - 0.022;
        if t2 >= 0.0 {
            let e2 = (1.0 - (-t2 / 0.0009).exp()) * (-t2 / 0.023).exp();
            v += (0.72 * triangle_wave(f2 * t2) + 0.22 * pulse_wave(f2 * t2, 0.25)) * e2 * 0.78;
        }
        *s = v;
    }
    lowpass(&mut out, 5200.0);
    remove_dc(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_cart_sounds_match_handheld_lengths() {
        assert_eq!(CartSfxKind::Tick.synth().len(), 2400);
        assert_eq!(CartSfxKind::Slide.synth().len(), 4896);
        assert_eq!(CartSfxKind::Blip.synth().len(), 3360);
        assert_ne!(CartSfxKind::Tick.synth(), CartSfxKind::Slide.synth());
    }

    #[test]
    fn default_settings_match_handheld_gain() {
        let (kind, gain) = parse_settings(None, None);
        assert_eq!(kind, Some(CartSfxKind::Tick));
        assert!((gain - 0.75 * 0.60 * 0.60).abs() < 1e-6);
    }

    #[test]
    fn switched_sound_and_off_are_read_from_config() {
        let (kind, gain) = parse_settings(
            Some(r#"{"cart_sfx":"cart_slide","volume":80}"#),
            Some("volume=50\nmuted=0\n"),
        );
        assert_eq!(kind, Some(CartSfxKind::Slide));
        assert!((gain - 0.80 * 0.50 * 0.50).abs() < 1e-6);

        let (off, _) = parse_settings(Some(r#"{"cart_sfx":"off"}"#), None);
        assert_eq!(off, None);
        let (_, muted_gain) = parse_settings(
            Some(r#"{"cart_sfx":"cart_blip","volume":75}"#),
            Some("volume=80\nmuted=1\n"),
        );
        assert_eq!(muted_gain, 0.0);
    }
}