mod alsa;
mod bgm;
#[cfg(feature = "host")]
mod host;
mod pacer;
mod ring;
mod sfx;
mod silence;
mod sink;
mod stub;
pub use slot_card_ops::switch_sfx;
pub mod volume;

pub use alsa::{AlsaSink, HDMI_ENV};
pub use bgm::{
    is_supported_audio, probe_bgm_file, scan_bgm_dir, scan_bgm_tracks_for_platform,
    unpack_rhythm_sample, BgmDesired, BgmPlayer,
};
#[cfg(feature = "host")]
pub use host::HostAudio;
pub use pacer::Pacer;
pub use ring::{ring_capacity, Ring};
pub use sfx::Sfx;
pub use silence::Silence;
pub use sink::{AudioError, AudioSink};
pub use stub::StubSink;

pub const OUTPUT_HZ: u32 = 48_000;

/// A handle that asks the deferred sink to reopen its ALSA PCM.
///
/// Bluetooth routing writes `$HOME/.asoundrc` from the device script; the
/// already-open PCM keeps pointing at the old device until it is reopened.
/// The handle is cloneable and non-blocking: the worker owns the real sink and
/// performs the (possibly slow) reopen off the UI thread.
#[derive(Clone)]
pub struct AudioControl {
    tx: std::sync::mpsc::Sender<()>,
}

impl AudioControl {
    /// Reopen the output with the current ALSA config. No-op if the worker is
    /// already gone.
    pub fn reopen(&self) {
        let _ = self.tx.send(());
    }
}

/// The Game Boy Advance's core sample rate. The sink itself runs at
/// [`OUTPUT_HZ`]; this is kept for callers that name the core rate directly.
pub const GBA_HZ: u32 = 32_768;

pub fn opened_sink() -> Box<dyn AudioSink> {
    let mut sink = open_sink();
    if let Err(e) = sink.open(OUTPUT_HZ) {
        eprintln!("slot: audio: {e}");
    }
    sink
}

/// A sink whose ring exists immediately, while the device opens on a worker.
///
/// Opening the platform device costs about a second on the H700 (loading the
/// audio library and the PCM).  The boot path only needs the ring — the mixer
/// writes into it — so the device can finish opening in the background.  Until
/// then the ring is silent; nothing is playing that early.
pub struct DeferredSink {
    ring: std::sync::Arc<Ring>,
    control: AudioControl,
}

impl AudioSink for DeferredSink {
    fn open(&mut self, _sample_rate: u32) -> Result<(), AudioError> {
        Ok(())
    }

    fn ring(&self) -> std::sync::Arc<Ring> {
        self.ring.clone()
    }

    fn control(&self) -> Option<AudioControl> {
        Some(self.control.clone())
    }
}

/// Hand the caller a ring-only sink and start opening the real device on a
/// worker, which keeps it alive for the rest of the process.
///
/// Keeping the open off the boot thread means a slow ALSA start can never
/// delay the menu; the fallback (spawn failed) opens synchronously as before.
/// The worker also answers [`AudioControl::reopen`] after a Bluetooth route
/// change.
/// Release handle for [`deferred_opened_sink_gated`].
///
/// While held, the audio worker waits before calling `sink.open(OUTPUT_HZ)` so
/// ALSA initialization does not compete for CPU/I/O before Frame 1 on
/// PaperPlane's direct-to-shelf boot. Dropping the gate also releases it, so
/// the worker can never hang.
pub struct AudioGate {
    tx: Option<std::sync::mpsc::SyncSender<()>>,
}

impl AudioGate {
    pub fn release(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(());
        }
    }
}

impl Drop for AudioGate {
    fn drop(&mut self) {
        self.release();
    }
}

pub fn deferred_opened_sink() -> Box<dyn AudioSink> {
    deferred_opened_sink_inner(None, false)
}

/// Like [`deferred_opened_sink`], but opens the ALSA PCM eagerly on the
/// playback thread instead of waiting for the first non-silent audio frame.
/// Used on Fast-Resume so the ~220 ms PCM open completes while Mesa/ROM load
/// rather than blocking the consumer thread on frame 1.
pub fn deferred_opened_sink_preopen() -> Box<dyn AudioSink> {
    deferred_opened_sink_inner(None, true)
}

/// Like [`deferred_opened_sink`], but holds ALSA `sink.open` until the returned
/// [`AudioGate`] is released (or dropped).  Only used on PaperPlane direct-to-
/// shelf boots where no BIOS boot animation or game audio plays before Frame 1;
/// BaseOS (including the GBA BIOS boot animation) and Fast-Resume keep
/// [`deferred_opened_sink`] so audio is ready immediately.
pub fn deferred_opened_sink_gated() -> (Box<dyn AudioSink>, AudioGate) {
    let (gate_tx, gate_rx) = std::sync::mpsc::sync_channel(1);
    let sink = deferred_opened_sink_inner(Some(gate_rx), false);
    (sink, AudioGate { tx: Some(gate_tx) })
}

fn deferred_opened_sink_inner(
    gate: Option<std::sync::mpsc::Receiver<()>>,
    preopen: bool,
) -> Box<dyn AudioSink> {
    let mut sink = if preopen {
        open_sink_preopen()
    } else {
        open_sink()
    };
    let ring = sink.ring();
    let (tx, rx) = std::sync::mpsc::channel();
    let control = AudioControl { tx };
    let spawned = std::thread::Builder::new()
        .name("slot-audio-open".into())
        .spawn(move || {
            if let Some(gate_rx) = gate {
                let _ = gate_rx.recv();
            }
            let started = std::time::Instant::now();
            if let Err(e) = sink.open(OUTPUT_HZ) {
                eprintln!("slot: audio: {e}");
            } else {
                eprintln!(
                    "slot: audio: opened in {:.0} ms",
                    started.elapsed().as_secs_f64() * 1e3
                );
            }
            // The sink owns the playback thread; the channel keeps its Drop
            // away and lets the UI request a reopen after a route change.
            while rx.recv().is_ok() {
                let started = std::time::Instant::now();
                match sink.open(OUTPUT_HZ) {
                    Ok(()) => eprintln!(
                        "slot: audio: reopened in {:.0} ms",
                        started.elapsed().as_secs_f64() * 1e3
                    ),
                    Err(e) => eprintln!("slot: audio: reopen: {e}"),
                }
            }
        });
    if spawned.is_err() {
        return opened_sink();
    }
    Box::new(DeferredSink { ring, control })
}

#[cfg(feature = "host")]
pub fn open_sink() -> Box<dyn AudioSink> {
    if std::env::var("SLOT_SILENT").as_deref() == Ok("1") {
        return Box::new(StubSink::draining());
    }
    Box::new(HostAudio::new())
}

#[cfg(feature = "host")]
fn open_sink_preopen() -> Box<dyn AudioSink> {
    open_sink()
}

#[cfg(not(feature = "host"))]
pub fn open_sink() -> Box<dyn AudioSink> {
    Box::new(AlsaSink::new())
}

#[cfg(not(feature = "host"))]
fn open_sink_preopen() -> Box<dyn AudioSink> {
    Box::new(AlsaSink::new_preopen())
}
