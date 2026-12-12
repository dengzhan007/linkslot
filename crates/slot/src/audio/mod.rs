mod alsa;
#[cfg(feature = "host")]
mod host;
mod pacer;
mod ring;
mod sfx;
mod silence;
mod sink;
mod stub;
pub mod volume;

pub use alsa::AlsaSink;
#[cfg(feature = "host")]
pub use host::HostAudio;
pub use pacer::Pacer;
pub use ring::{ring_capacity, Ring};
pub use sfx::Sfx;
pub use silence::Silence;
pub use sink::{AudioError, AudioSink};
pub use stub::StubSink;

pub const OUTPUT_HZ: u32 = 48_000;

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
}

impl AudioSink for DeferredSink {
    fn open(&mut self, _sample_rate: u32) -> Result<(), AudioError> {
        Ok(())
    }

    fn ring(&self) -> std::sync::Arc<Ring> {
        self.ring.clone()
    }
}

/// Hand the caller a ring-only sink and start opening the real device on a
/// worker, which keeps it alive for the rest of the process.
///
/// Keeping the open off the boot thread means a slow ALSA start can never
/// delay the menu; the fallback (spawn failed) opens synchronously as before.
pub fn deferred_opened_sink() -> Box<dyn AudioSink> {
    let mut sink = open_sink();
    let ring = sink.ring();
    let spawned = std::thread::Builder::new()
        .name("slot-audio-open".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            if let Err(e) = sink.open(OUTPUT_HZ) {
                eprintln!("slot: audio: {e}");
                return;
            }
            eprintln!(
                "slot: audio: opened in {:.0} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
            // The sink owns the playback thread; parking keeps its Drop away.
            loop {
                std::thread::park();
            }
        });
    if spawned.is_err() {
        return opened_sink();
    }
    Box::new(DeferredSink { ring })
}

#[cfg(feature = "host")]
pub fn open_sink() -> Box<dyn AudioSink> {
    if std::env::var("SLOT_SILENT").as_deref() == Ok("1") {
        return Box::new(StubSink::draining());
    }
    Box::new(HostAudio::new())
}

#[cfg(not(feature = "host"))]
pub fn open_sink() -> Box<dyn AudioSink> {
    Box::new(AlsaSink::new())
}
