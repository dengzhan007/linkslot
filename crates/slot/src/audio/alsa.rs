use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use libloading::Library;

use super::pacer::Pacer;
use super::ring::Ring;
use super::silence::Silence;
use super::sink::{AudioError, AudioSink};

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
const CHANNELS: c_uint = 2;

const LATENCY_US: c_uint = 40_000;

const PERIOD_FRAMES: usize = 512;

// Keep the codec/amp open across a browsing session: closing three seconds
// after the last UI sound and reopening on the next one cycled the amplifier
// constantly (and clicked).  Game audio never stays silent this long.
const RELEASE_AFTER: Duration = Duration::from_secs(15);

const DEVICES: [&str; 4] = ["plug:default", "default", "plughw:0,0", "hw:0,0"];

/// The H700's HDMI sound card on BaseOS, tried first while the picture is on
/// a TV.  Mainline kernels (PaperPlane) name the card differently, so
/// `/proc/asound/cards` is consulted first and these stay as fallbacks.
const HDMI_DEVICES: [&str; 2] = ["plughw:CARD=ahubhdmi,DEV=0", "plughw:ahubhdmi"];

/// Set when linkSlot is launched for a host-mode game on HDMI; the process
/// then tries the HDMI card before falling back to the normal device chain.
pub const HDMI_ENV: &str = "SLOT_AUDIO_HDMI";

/// Card ids whose id or description mentions HDMI in `/proc/asound/cards`.
///
/// The file's card lines look like ` 1 [sun50ihdmi     ]: simple-card - ...`:
/// the number precedes the bracketed id, and the description follows the
/// colon after the closing bracket.
pub fn hdmi_cards_from_proc(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some(open) = line.find('[') else {
            continue;
        };
        let Some(close) = line[open..].find(']') else {
            continue;
        };
        let before = line[..open].trim();
        if before.is_empty() || !before.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let id = line[open + 1..open + close].trim().to_string();
        if id.is_empty() {
            continue;
        }
        let rest = line[open + close + 1..]
            .trim_start()
            .trim_start_matches(':')
            .trim();
        let hay = format!("{id} {rest}").to_ascii_lowercase();
        if hay.contains("hdmi") && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn hdmi_devices() -> Vec<String> {
    let text = std::fs::read_to_string("/proc/asound/cards").unwrap_or_default();
    let mut names = Vec::new();
    for id in hdmi_cards_from_proc(&text) {
        names.push(format!("plughw:CARD={id},DEV=0"));
        names.push(format!("plughw:{id}"));
    }
    for fixed in HDMI_DEVICES {
        names.push(fixed.to_string());
    }
    names
}

fn fallback_devices(hdmi: bool) -> Vec<String> {
    let mut names = Vec::new();
    if hdmi {
        names.extend(hdmi_devices());
    }
    names.extend(DEVICES.iter().map(|s| s.to_string()));
    names
}

type PcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type PcmSetParams =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type PcmWritei = unsafe extern "C" fn(*mut c_void, *const c_void, u64) -> i64;
type PcmRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type PcmDrop = unsafe extern "C" fn(*mut c_void) -> c_int;
type PcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;
type StrError = unsafe extern "C" fn(c_int) -> *const c_char;
type ConfigFree = unsafe extern "C" fn() -> c_int;

struct Alsa {
    open: PcmOpen,
    set_params: PcmSetParams,
    writei: PcmWritei,
    recover: PcmRecover,
    drop: PcmDrop,
    close: PcmClose,
    strerror: StrError,
    /// Ask alsa-lib to forget its cached config tree so a freshly written
    /// `.asoundrc` (the Bluetooth route) is read by the next `snd_pcm_open`.
    config_free: Option<ConfigFree>,
    _lib: Library,
}

impl Alsa {
    fn load() -> Result<Self, AudioError> {
        let lib = unsafe { Library::new("libasound.so.2") }
            .or_else(|_| unsafe { Library::new("libasound.so") })
            .map_err(|e| AudioError::Device(format!("libasound: {e}")))?;
        macro_rules! get {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes())
                    .map_err(|e| AudioError::Device(format!("{}: {e}", $name)))?
            };
        }
        let config_free: Option<ConfigFree> = unsafe {
            lib.get(b"snd_config_update_free_global\0")
                .ok()
                .map(|symbol| *symbol)
        };
        unsafe {
            Ok(Alsa {
                open: get!("snd_pcm_open"),
                set_params: get!("snd_pcm_set_params"),
                writei: get!("snd_pcm_writei"),
                recover: get!("snd_pcm_recover"),
                drop: get!("snd_pcm_drop"),
                close: get!("snd_pcm_close"),
                strerror: get!("snd_strerror"),
                config_free,
                _lib: lib,
            })
        }
    }

    fn message(&self, err: c_int) -> String {
        let text = unsafe { (self.strerror)(err) };
        match text.is_null() {
            true => format!("error {err}"),
            false => unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned(),
        }
    }

    fn open_pcm(&self, rate: u32) -> Result<*mut c_void, AudioError> {
        crate::boot_intro::wait_anim_done(Duration::from_secs(7));
        // The Bluetooth route rewrites $HOME/.asoundrc between opens; drop the
        // cached tree so this open sees it. Safe here: every close() has
        // already joined the previous playback thread.
        if let Some(free) = self.config_free {
            unsafe { free() };
        }
        let mut last = AudioError::NoDevice;
        let hdmi = std::env::var_os(HDMI_ENV).is_some();
        for name in fallback_devices(hdmi) {
            let Ok(cname) = CString::new(name.as_str()) else {
                continue;
            };
            let mut pcm: *mut c_void = std::ptr::null_mut();
            let err = unsafe { (self.open)(&mut pcm, cname.as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) };
            if err < 0 || pcm.is_null() {
                last = AudioError::Device(format!("{name}: {}", self.message(err)));
                continue;
            }
            let err = unsafe {
                (self.set_params)(
                    pcm,
                    SND_PCM_FORMAT_S16_LE,
                    SND_PCM_ACCESS_RW_INTERLEAVED,
                    CHANNELS,
                    rate,
                    1,
                    LATENCY_US,
                )
            };
            if err < 0 {
                unsafe { (self.close)(pcm) };
                last = AudioError::Config(format!("{name}: {}", self.message(err)));
                continue;
            }
            eprintln!("slot: audio {name} at {rate} Hz");
            return Ok(pcm);
        }
        Err(last)
    }
}

pub struct AlsaSink {
    ring: Arc<Ring>,
    device: Option<Device>,
}

struct Device {
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

impl AlsaSink {
    pub fn new() -> Self {
        AlsaSink {
            ring: Arc::new(Ring::new(0)),
            device: None,
        }
    }

    fn close(&mut self) {
        if let Some(d) = self.device.take() {
            d.stop.store(true, Ordering::Relaxed);
            let _ = d.join.join();
        }
    }
}

impl Default for AlsaSink {
    fn default() -> Self {
        AlsaSink::new()
    }
}

impl Drop for AlsaSink {
    fn drop(&mut self) {
        self.close();
    }
}

impl AudioSink for AlsaSink {
    fn open(&mut self, sample_rate: u32) -> Result<(), AudioError> {
        self.close();
        let ring = self.ring.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("slot-audio".into())
            .spawn(move || match play(&ring, sample_rate) {
                Ok(mut device) => {
                    let _ = ready_tx.send(Ok(()));
                    device.run(&ring, &flag);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| AudioError::Device(e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => {
                self.device = Some(Device { stop, join });
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(AudioError::Device("output thread stopped".into()))
            }
        }
    }

    fn ring(&self) -> Arc<Ring> {
        self.ring.clone()
    }
}

struct Playback {
    alsa: Alsa,
    pcm: Option<*mut c_void>,
    rate: u32,
    failing: bool,
}

fn play(ring: &Arc<Ring>, sample_rate: u32) -> Result<Playback, AudioError> {
    let alsa = Alsa::load()?;
    ring.reopen(sample_rate);
    Ok(Playback {
        alsa,
        pcm: None,
        rate: sample_rate,
        failing: false,
    })
}

impl Playback {
    fn run(&mut self, ring: &Ring, stop: &AtomicBool) {
        let mut buf = vec![0i16; PERIOD_FRAMES * CHANNELS as usize];
        let span = Duration::from_secs_f64(PERIOD_FRAMES as f64 / self.rate as f64);
        let mut silence = Silence::quiet(RELEASE_AFTER);
        let mut pace = Pacer::new(span);
        while !stop.load(Ordering::Relaxed) {
            ring.fill(&mut buf);
            let hold = silence.hear(&buf, span);
            match (self.pcm, hold) {
                (Some(_), false) => {
                    self.release();
                    eprintln!("slot: audio released after silence");
                }
                (None, true) => match self.alsa.open_pcm(self.rate) {
                    Ok(pcm) => {
                        eprintln!("slot: audio reopened at {:.1} ms", crate::boot_time::ms());
                        self.pcm = Some(pcm);
                        self.failing = false;
                    }
                    Err(e) => {
                        if !self.failing {
                            eprintln!("slot: audio: {e}, retrying");
                            self.failing = true;
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                },
                _ => {}
            }
            match self.pcm {
                Some(pcm) => {
                    pace.reset();
                    if !self.write(pcm, &buf) {
                        // A Bluetooth transport can disappear between writes.
                        // Drop the PCM and let the top of the loop open the
                        // fallback chain again (bluealsa, then speaker) instead
                        // of killing the audio thread for the whole session.
                        self.release();
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
                None => std::thread::sleep(pace.wait(Instant::now())),
            }
        }
    }

    fn write(&self, pcm: *mut c_void, buf: &[i16]) -> bool {
        let mut written = 0;
        while written < PERIOD_FRAMES {
            let at = written * CHANNELS as usize;
            let frames = unsafe {
                (self.alsa.writei)(
                    pcm,
                    buf[at..].as_ptr() as *const c_void,
                    (PERIOD_FRAMES - written) as u64,
                )
            };
            if frames < 0 {
                let err = unsafe { (self.alsa.recover)(pcm, frames as c_int, 1) };
                if err < 0 {
                    eprintln!("slot: audio: {}", self.alsa.message(err));
                    return false;
                }
                continue;
            }
            written += frames as usize;
        }
        true
    }

    fn release(&mut self) {
        if let Some(pcm) = self.pcm.take() {
            unsafe {
                (self.alsa.drop)(pcm);
                (self.alsa.close)(pcm);
            }
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_mode_prefers_hdmi_before_the_default_devices() {
        let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let normal = fallback_devices(false);
        assert_eq!(normal, strings(&DEVICES));

        let host = fallback_devices(true);
        let defaults = strings(&DEVICES);
        let static_hdmi = strings(&HDMI_DEVICES);
        let split = host.len() - defaults.len();
        assert_eq!(&host[split..], &defaults[..]);
        let hdmi_prefix = &host[..split];
        assert!(
            hdmi_prefix.len() >= static_hdmi.len(),
            "HDMI prefix {hdmi_prefix:?} misses the static fallbacks"
        );
        assert_eq!(
            &hdmi_prefix[hdmi_prefix.len() - static_hdmi.len()..],
            &static_hdmi[..],
            "the static BaseOS HDMI names must precede the defaults"
        );
    }

    #[test]
    fn hdmi_cards_are_discovered_from_proc_asound_cards() {
        // BaseOS names the card ahubhdmi; mainline uses the DT name.
        let baseos = " 0 [ahubhdmi        ]: simple-card - HDMI\n                       \n";
        assert_eq!(hdmi_cards_from_proc(baseos), vec!["ahubhdmi"]);
        let mainline = " 0 [sun50iaudio     ]: simple-card - sun50i-audio\n 1 [sun50ihdmi      ]: simple-card - HDMI\n";
        assert_eq!(hdmi_cards_from_proc(mainline), vec!["sun50ihdmi"]);
        let none = " 0 [sun50iaudio     ]: simple-card - sun50i-audio\n";
        assert!(hdmi_cards_from_proc(none).is_empty());
        assert!(hdmi_cards_from_proc("").is_empty());
        // Description-only matches count too.
        let described = " 2 [audiocodec      ]: simple-card - H700 HDMI audio\n";
        assert_eq!(hdmi_cards_from_proc(described), vec!["audiocodec"]);
        // Continuation lines without a card number are ignored.
        let cont = "                      HDMI something\n";
        assert!(hdmi_cards_from_proc(cont).is_empty());
    }
}
