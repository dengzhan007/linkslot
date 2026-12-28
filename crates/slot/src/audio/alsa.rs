use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr, CString};
use std::path::PathBuf;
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

const EAGAIN: c_int = 11;
const WRITE_STALL_TIMEOUT: Duration = Duration::from_millis(450);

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

const SND_CTL_ELEM_IFACE_MIXER: c_int = 2;
const SND_CTL_ELEM_TYPE_BOOLEAN: c_int = 1;
const SND_CTL_ELEM_TYPE_INTEGER: c_int = 2;

/// H700 mainline (`sun4i-codec` / `sun50i-h616-codec`) mixer controls that
/// PaperPlaneOS leaves unconfigured until the frontend runs. Written in the
/// same order as `paperplane-menu`'s `pp_h700_audio_setup()` so ASoC DAPM
/// powers the DAC/Line-Out/Speaker path only after levels are set.
const PAPERPLANE_H700_MIXER_CONTROLS: [(&str, c_long); 5] = [
    ("Line Out Playback Switch", 1),
    ("DAC Playback Volume", 63),
    ("Line Out Playback Volume", 31),
    ("DAC Playback Switch", 1),
    ("Speaker Switch", 1),
];

static LOGGED_CARDS: AtomicBool = AtomicBool::new(false);
static MIXER_INITED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq)]
struct AlsaCard {
    index: u32,
    id: String,
    is_hdmi: bool,
}

fn cards_from_proc(text: &str) -> Vec<AlsaCard> {
    let mut out = Vec::new();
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
        let Ok(index) = before.parse::<u32>() else {
            continue;
        };
        let id = line[open + 1..open + close].trim().to_string();
        if id.is_empty() {
            continue;
        }
        let rest = line[open + close + 1..]
            .trim_start()
            .trim_start_matches(':')
            .trim();
        let hay = format!("{id} {rest}").to_ascii_lowercase();
        let is_hdmi = hay.contains("hdmi");
        out.push(AlsaCard { index, id, is_hdmi });
    }
    out
}

fn format_cards(cards: &[AlsaCard]) -> String {
    if cards.is_empty() {
        return "none".to_string();
    }
    cards
        .iter()
        .map(|c| {
            if c.is_hdmi {
                format!("{}[{}:hdmi]", c.index, c.id)
            } else {
                format!("{}[{}]", c.index, c.id)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Card ids whose id or description mentions HDMI in `/proc/asound/cards`.
///
/// The file's card lines look like ` 1 [sun50ihdmi     ]: simple-card - ...`:
/// the number precedes the bracketed id, and the description follows the
/// colon after the closing bracket.
#[cfg(test)]
pub fn hdmi_cards_from_proc(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for card in cards_from_proc(text) {
        if card.is_hdmi && !out.contains(&card.id) {
            out.push(card.id);
        }
    }
    out
}

fn push_unique(out: &mut Vec<String>, name: String) {
    if !out.contains(&name) {
        out.push(name);
    }
}

fn has_user_asoundrc() -> bool {
    let Some(home) = std::env::var_os("HOME") else {
        return false;
    };
    let path = PathBuf::from(home).join(".asoundrc");
    matches!(std::fs::metadata(path), Ok(m) if m.len() > 0)
}

fn candidate_devices_for(hdmi: bool, cards: &[AlsaCard], has_asoundrc: bool) -> Vec<String> {
    let mut names = Vec::new();
    let non_hdmi: Vec<&AlsaCard> = cards.iter().filter(|c| !c.is_hdmi).collect();
    let card0_is_hdmi = cards.iter().any(|c| c.index == 0 && c.is_hdmi);

    if hdmi {
        for card in cards.iter().filter(|c| c.is_hdmi) {
            push_unique(&mut names, format!("plughw:CARD={},DEV=0", card.id));
            push_unique(&mut names, format!("plughw:{}", card.id));
        }
        for fixed in HDMI_DEVICES {
            push_unique(&mut names, fixed.to_string());
        }
        for dev in DEVICES {
            push_unique(&mut names, dev.to_string());
        }
        for card in &non_hdmi {
            push_unique(&mut names, format!("plughw:CARD={},DEV=0", card.id));
            push_unique(&mut names, format!("plughw:{},0", card.index));
        }
        return names;
    }

    // On mainline H700 kernels (PaperPlane), HDMI audio can probe as card 0
    // while the internal speaker codec is card 1. Opening `plug:default` then
    // succeeds against card 0 and stalls forever in `snd_pcm_writei` when no
    // HDMI sink is attached. Prefer non-HDMI hardware cards first unless the
    // user has a custom ~/.asoundrc (e.g. Bluetooth audio).
    if card0_is_hdmi && !has_asoundrc && !non_hdmi.is_empty() {
        for card in &non_hdmi {
            push_unique(&mut names, format!("plughw:CARD={},DEV=0", card.id));
            push_unique(&mut names, format!("plughw:{},0", card.index));
        }
        for dev in DEVICES {
            push_unique(&mut names, dev.to_string());
        }
        return names;
    }

    for dev in DEVICES {
        push_unique(&mut names, dev.to_string());
    }
    for card in &non_hdmi {
        push_unique(&mut names, format!("plughw:CARD={},DEV=0", card.id));
        push_unique(&mut names, format!("plughw:{},0", card.index));
    }
    names
}

type PcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type PcmSetParams =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type PcmWritei = unsafe extern "C" fn(*mut c_void, *const c_void, u64) -> i64;
type PcmRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type PcmWait = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type PcmNonblock = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type PcmDrop = unsafe extern "C" fn(*mut c_void) -> c_int;
type PcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;
type StrError = unsafe extern "C" fn(c_int) -> *const c_char;
type ConfigFree = unsafe extern "C" fn() -> c_int;

struct Alsa {
    open: PcmOpen,
    set_params: PcmSetParams,
    writei: PcmWritei,
    recover: PcmRecover,
    wait: Option<PcmWait>,
    nonblock: Option<PcmNonblock>,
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
        let wait: Option<PcmWait> = unsafe { lib.get(b"snd_pcm_wait\0").ok().map(|s| *s) };
        let nonblock: Option<PcmNonblock> =
            unsafe { lib.get(b"snd_pcm_nonblock\0").ok().map(|s| *s) };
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
                wait,
                nonblock,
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

    fn open_pcm(&self, rate: u32, skip: &[String]) -> Result<(*mut c_void, String), AudioError> {
        crate::boot_intro::wait_anim_done(Duration::from_secs(7));
        // The Bluetooth route rewrites $HOME/.asoundrc between opens; drop the
        // cached tree so this open sees it. Safe here: every close() has
        // already joined the previous playback thread.
        if let Some(free) = self.config_free {
            unsafe { free() };
        }
        let mut last = AudioError::NoDevice;
        let hdmi = std::env::var_os(HDMI_ENV).is_some();
        let proc_text = std::fs::read_to_string("/proc/asound/cards").unwrap_or_default();
        let cards = cards_from_proc(&proc_text);
        let has_asoundrc = has_user_asoundrc();
        if !LOGGED_CARDS.swap(true, Ordering::Relaxed) {
            eprintln!(
                "slot: audio cards: {} (asoundrc={has_asoundrc})",
                format_cards(&cards)
            );
        }
        self.init_paperplane_mixer(&cards);
        for name in candidate_devices_for(hdmi, &cards, has_asoundrc) {
            if skip.contains(&name) {
                continue;
            }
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
            if let Some(nonblock) = self.nonblock {
                let _ = unsafe { nonblock(pcm, 1) };
            }
            eprintln!("slot: audio {name} at {rate} Hz");
            return Ok((pcm, name));
        }
        Err(last)
    }

    fn init_paperplane_mixer(&self, cards: &[AlsaCard]) {
        if !slot_device::paperplane::is_paperplane() {
            return;
        }
        if MIXER_INITED.swap(true, Ordering::Relaxed) {
            let _ = self.write_paperplane_mixer_controls(cards, &[("Speaker Switch", 1)]);
            return;
        }
        if let Some((ctl_name, ok_count)) =
            self.write_paperplane_mixer_controls(cards, &PAPERPLANE_H700_MIXER_CONTROLS)
        {
            eprintln!(
                "slot: audio mixer {ctl_name} initialized ({ok_count}/{} controls)",
                PAPERPLANE_H700_MIXER_CONTROLS.len()
            );
        }
    }

    /// Mute the H700 mainline speaker PA before closing the PCM so `sun4i-codec`
    /// DAPM tearing down the DAC/Line-Out bias does not pop the speaker.
    fn mute_paperplane_speaker(&self) {
        if !slot_device::paperplane::is_paperplane() || !MIXER_INITED.load(Ordering::Relaxed) {
            return;
        }
        let proc_text = std::fs::read_to_string("/proc/asound/cards").unwrap_or_default();
        let cards = cards_from_proc(&proc_text);
        if let Some((_, ok_count)) =
            self.write_paperplane_mixer_controls(&cards, &[("Speaker Switch", 0)])
        {
            if ok_count > 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }

    fn write_paperplane_mixer_controls(
        &self,
        cards: &[AlsaCard],
        controls: &[(&str, c_long)],
    ) -> Option<(String, usize)> {
        type CtlOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int) -> c_int;
        type CtlClose = unsafe extern "C" fn(*mut c_void) -> c_int;
        type SizeOf = unsafe extern "C" fn() -> usize;
        type ElemIdSetIface = unsafe extern "C" fn(*mut c_void, c_int);
        type ElemIdSetName = unsafe extern "C" fn(*mut c_void, *const c_char);
        type ElemInfoSetId = unsafe extern "C" fn(*mut c_void, *const c_void);
        type ElemInfo = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
        type ElemInfoGetCount = unsafe extern "C" fn(*const c_void) -> c_uint;
        type ElemInfoGetType = unsafe extern "C" fn(*const c_void) -> c_int;
        type ElemInfoGetMax = unsafe extern "C" fn(*const c_void) -> c_long;
        type ElemValueSetId = unsafe extern "C" fn(*mut c_void, *const c_void);
        type ElemValueSetBool = unsafe extern "C" fn(*mut c_void, c_uint, c_long);
        type ElemValueSetInt = unsafe extern "C" fn(*mut c_void, c_uint, c_long);
        type ElemWrite = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;

        macro_rules! opt_sym {
            ($ty:ty, $name:literal) => {
                match unsafe { self._lib.get::<$ty>(concat!($name, "\0").as_bytes()) } {
                    Ok(s) => *s,
                    Err(_) => return None,
                }
            };
        }

        let ctl_open = opt_sym!(CtlOpen, "snd_ctl_open");
        let ctl_close = opt_sym!(CtlClose, "snd_ctl_close");
        let id_sizeof = opt_sym!(SizeOf, "snd_ctl_elem_id_sizeof");
        let id_set_iface = opt_sym!(ElemIdSetIface, "snd_ctl_elem_id_set_interface");
        let id_set_name = opt_sym!(ElemIdSetName, "snd_ctl_elem_id_set_name");
        let info_sizeof = opt_sym!(SizeOf, "snd_ctl_elem_info_sizeof");
        let info_set_id = opt_sym!(ElemInfoSetId, "snd_ctl_elem_info_set_id");
        let elem_info = opt_sym!(ElemInfo, "snd_ctl_elem_info");
        let info_get_count = opt_sym!(ElemInfoGetCount, "snd_ctl_elem_info_get_count");
        let info_get_type = opt_sym!(ElemInfoGetType, "snd_ctl_elem_info_get_type");
        let info_get_max = opt_sym!(ElemInfoGetMax, "snd_ctl_elem_info_get_max");
        let val_sizeof = opt_sym!(SizeOf, "snd_ctl_elem_value_sizeof");
        let val_set_id = opt_sym!(ElemValueSetId, "snd_ctl_elem_value_set_id");
        let val_set_bool = opt_sym!(ElemValueSetBool, "snd_ctl_elem_value_set_boolean");
        let val_set_int = opt_sym!(ElemValueSetInt, "snd_ctl_elem_value_set_integer");
        let elem_write = opt_sym!(ElemWrite, "snd_ctl_elem_write");

        let card_idx = cards
            .iter()
            .find(|c| !c.is_hdmi)
            .map(|c| c.index)
            .unwrap_or(0);
        let ctl_name = format!("hw:{card_idx}");
        let c_ctl_name = CString::new(ctl_name.as_str()).ok()?;
        let mut ctl: *mut c_void = std::ptr::null_mut();
        let rc = unsafe { ctl_open(&mut ctl, c_ctl_name.as_ptr(), 0) };
        if rc < 0 || ctl.is_null() {
            eprintln!(
                "slot: audio mixer open {ctl_name} failed: {}",
                self.message(rc)
            );
            return None;
        }

        let id_len = unsafe { id_sizeof() }.div_ceil(8).max(1);
        let info_len = unsafe { info_sizeof() }.div_ceil(8).max(1);
        let val_len = unsafe { val_sizeof() }.div_ceil(8).max(1);
        let mut ok_count = 0usize;

        for &(name, target) in controls {
            let Ok(cname) = CString::new(name) else {
                continue;
            };
            let mut id_buf = vec![0u64; id_len];
            let mut info_buf = vec![0u64; info_len];
            let mut val_buf = vec![0u64; val_len];
            let id_ptr = id_buf.as_mut_ptr() as *mut c_void;
            let info_ptr = info_buf.as_mut_ptr() as *mut c_void;
            let val_ptr = val_buf.as_mut_ptr() as *mut c_void;
            unsafe {
                id_set_iface(id_ptr, SND_CTL_ELEM_IFACE_MIXER);
                id_set_name(id_ptr, cname.as_ptr());
                info_set_id(info_ptr, id_ptr);
                if elem_info(ctl, info_ptr) < 0 {
                    continue;
                }
                let count = info_get_count(info_ptr).clamp(1, 8);
                let kind = info_get_type(info_ptr);
                val_set_id(val_ptr, id_ptr);
                match kind {
                    SND_CTL_ELEM_TYPE_BOOLEAN => {
                        let v = if target != 0 { 1 } else { 0 };
                        for i in 0..count {
                            val_set_bool(val_ptr, i, v);
                        }
                    }
                    SND_CTL_ELEM_TYPE_INTEGER => {
                        let max_v = info_get_max(info_ptr);
                        let v = if max_v > 0 { target.min(max_v) } else { target };
                        for i in 0..count {
                            val_set_int(val_ptr, i, v);
                        }
                    }
                    _ => continue,
                }
                let wrc = elem_write(ctl, val_ptr);
                if wrc >= 0 {
                    ok_count += 1;
                } else {
                    eprintln!(
                        "slot: audio mixer {name} write failed: {}",
                        self.message(wrc)
                    );
                }
            }
        }
        unsafe { ctl_close(ctl) };
        Some((ctl_name, ok_count))
    }
}

pub struct AlsaSink {
    ring: Arc<Ring>,
    device: Option<Device>,
    preopen: bool,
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
            preopen: false,
        }
    }

    /// Open the ALSA PCM immediately once the playback thread starts rather
    /// than waiting for the first non-silent audio frame. Used on Fast-Resume
    /// so `open_pcm` (~220 ms) completes before the game's first frame instead
    /// of blocking the ring consumer and causing ~7000 dropped samples.
    pub fn new_preopen() -> Self {
        AlsaSink {
            ring: Arc::new(Ring::new(0)),
            device: None,
            preopen: true,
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
        let preopen = self.preopen;
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("slot-audio".into())
            .spawn(move || match play(&ring, sample_rate, preopen) {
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

enum WriteOutcome {
    Ok,
    Stalled,
    Error,
    Stopped,
}

struct Playback {
    alsa: Alsa,
    pcm: Option<*mut c_void>,
    pcm_name: Option<String>,
    stalled: Vec<String>,
    rate: u32,
    preopen: bool,
    failing: bool,
    fail_streak: u32,
}

fn play(ring: &Arc<Ring>, sample_rate: u32, preopen: bool) -> Result<Playback, AudioError> {
    let alsa = Alsa::load()?;
    ring.reopen(sample_rate);
    Ok(Playback {
        alsa,
        pcm: None,
        pcm_name: None,
        stalled: Vec::new(),
        rate: sample_rate,
        preopen,
        failing: false,
        fail_streak: 0,
    })
}

impl Playback {
    fn run(&mut self, ring: &Ring, stop: &AtomicBool) {
        let mut buf = vec![0i16; PERIOD_FRAMES * CHANNELS as usize];
        let span = Duration::from_secs_f64(PERIOD_FRAMES as f64 / self.rate as f64);
        let mut silence = if self.preopen {
            Silence::new(RELEASE_AFTER)
        } else {
            Silence::quiet(RELEASE_AFTER)
        };
        let mut pace = Pacer::new(span);
        while !stop.load(Ordering::Relaxed) {
            ring.fill(&mut buf);
            let hold = silence.hear(&buf, span);
            match (self.pcm, hold) {
                (Some(_), false) => {
                    self.release();
                    eprintln!("slot: audio released after silence");
                }
                (None, true) => match self.alsa.open_pcm(self.rate, &self.stalled) {
                    Ok((pcm, name)) => {
                        eprintln!("slot: audio reopened at {:.1} ms", crate::boot_time::ms());
                        self.pcm = Some(pcm);
                        self.pcm_name = Some(name);
                        self.failing = false;
                    }
                    Err(e) => {
                        if !self.stalled.is_empty() {
                            self.stalled.clear();
                        }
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
                    match self.write(pcm, &buf, stop) {
                        WriteOutcome::Ok => {
                            self.fail_streak = 0;
                        }
                        WriteOutcome::Stopped => break,
                        WriteOutcome::Stalled => {
                            if let Some(name) = self.pcm_name.take() {
                                eprintln!(
                                    "slot: audio: write stalled on {name}, switching device"
                                );
                                if !self.stalled.contains(&name) {
                                    self.stalled.push(name);
                                }
                            }
                            MIXER_INITED.store(false, Ordering::Relaxed);
                            self.release();
                        }
                        WriteOutcome::Error => {
                            // A Bluetooth transport can disappear between writes.
                            // Drop the PCM and let the top of the loop open the
                            // fallback chain again (bluealsa, then speaker) instead
                            // of killing the audio thread for the whole session.
                            MIXER_INITED.store(false, Ordering::Relaxed);
                            self.release();
                            let backoff_ms = 200u64 << self.fail_streak.min(3);
                            self.fail_streak = self.fail_streak.saturating_add(1);
                            std::thread::sleep(Duration::from_millis(backoff_ms));
                        }
                    }
                }
                None => std::thread::sleep(pace.wait(Instant::now())),
            }
        }
    }

    fn write(&self, pcm: *mut c_void, buf: &[i16], stop: &AtomicBool) -> WriteOutcome {
        let mut written = 0;
        let mut last_progress = Instant::now();
        while written < PERIOD_FRAMES {
            if stop.load(Ordering::Relaxed) {
                return WriteOutcome::Stopped;
            }
            let at = written * CHANNELS as usize;
            let frames = unsafe {
                (self.alsa.writei)(
                    pcm,
                    buf[at..].as_ptr() as *const c_void,
                    (PERIOD_FRAMES - written) as u64,
                )
            };
            if frames > 0 {
                written += frames as usize;
                last_progress = Instant::now();
                continue;
            }
            if frames == 0 || frames == -(EAGAIN as i64) {
                if last_progress.elapsed() >= WRITE_STALL_TIMEOUT {
                    return WriteOutcome::Stalled;
                }
                if let Some(wait_fn) = self.alsa.wait {
                    let rc = unsafe { wait_fn(pcm, 100) };
                    if rc < 0 {
                        let err = unsafe { (self.alsa.recover)(pcm, rc, 1) };
                        if err < 0 {
                            eprintln!("slot: audio: {}", self.alsa.message(err));
                            return WriteOutcome::Error;
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
                continue;
            }
            let err = unsafe { (self.alsa.recover)(pcm, frames as c_int, 1) };
            if err < 0 {
                eprintln!("slot: audio: {}", self.alsa.message(err));
                return WriteOutcome::Error;
            }
        }
        WriteOutcome::Ok
    }

    fn release(&mut self) {
        self.pcm_name = None;
        if let Some(pcm) = self.pcm.take() {
            self.alsa.mute_paperplane_speaker();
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
        let normal = candidate_devices_for(false, &[], false);
        assert_eq!(normal, strings(&DEVICES));

        let host = candidate_devices_for(true, &[], false);
        let defaults = strings(&DEVICES);
        let static_hdmi = strings(&HDMI_DEVICES);
        let split = host.len() - defaults.len();
        assert_eq!(&host[split..], &defaults[..]);
        let hdmi_prefix = &host[..split];
        assert_eq!(hdmi_prefix, &static_hdmi[..]);
    }

    #[test]
    fn non_hdmi_card_is_preferred_when_card0_is_hdmi() {
        let mainline = " 0 [sun50ihdmi      ]: simple-card - HDMI\n 1 [sun50iaudio     ]: simple-card - sun50i-audio\n";
        let cards = cards_from_proc(mainline);
        let candidates = candidate_devices_for(false, &cards, false);
        assert_eq!(candidates[0], "plughw:CARD=sun50iaudio,DEV=0");
        assert_eq!(candidates[1], "plughw:1,0");
        assert!(candidates.contains(&"plug:default".to_string()));

        // A user .asoundrc (e.g. Bluetooth) keeps `plug:default` first.
        let with_asoundrc = candidate_devices_for(false, &cards, true);
        assert_eq!(with_asoundrc[0], "plug:default");
        assert!(with_asoundrc.contains(&"plughw:CARD=sun50iaudio,DEV=0".to_string()));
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
