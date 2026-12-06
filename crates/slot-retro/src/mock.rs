use std::path::Path;

use crate::core::{AvInfo, ButtonMask, CoreError, RetroCore, GBA_H, GBA_W};

const FPS: f64 = 59.7275;
const SAMPLE_RATE: f64 = 32768.0;
const TONE_HZ: f64 = 440.0;
const AMPLITUDE: f64 = 6000.0;
const SRAM_LEN: usize = 8 * 1024;

fn samples_at(frame: u64) -> u64 {
    (frame as f64 * SAMPLE_RATE / FPS) as u64
}

pub struct MockCore {
    frame: u64,
    video: Vec<u8>,
    audio: Vec<i16>,
    sram: Option<Vec<u8>>,
    skip_next: bool,
    /// What `rotation()` answers; `None` mimics a core that never asks.
    rotation: Option<u32>,
    /// The masks the last frame was run with, so tests can see four ports.
    last_pads: [ButtonMask; 4],
    /// Bytes `serialize` produces.  The real mGBA pair state is ~1 MB; a test
    /// that moves it through a real socket needs more than the default 8 bytes.
    state_bytes: usize,
}

impl Default for MockCore {
    fn default() -> Self {
        Self::new()
    }
}

impl MockCore {
    pub fn new() -> Self {
        let mut c = MockCore {
            frame: 0,
            video: vec![0; (GBA_W * GBA_H * 4) as usize],
            audio: Vec::new(),
            sram: None,
            skip_next: false,
            rotation: None,
            last_pads: [ButtonMask::default(); 4],
            state_bytes: 8,
        };
        c.render();
        c
    }

    /// Pretend the core asked the frontend for this rotation at load.
    pub fn with_rotation(mut self, rotation: u32) -> Self {
        self.rotation = Some(rotation);
        self
    }

    /// How many bytes this core's save state occupies.  The mGBA two-console
    /// pair is ~1 MB, which crosses the transport in 60002-byte frames.
    pub fn with_state_bytes(mut self, bytes: usize) -> Self {
        self.state_bytes = bytes.max(8);
        self
    }

    /// The four masks the last frame was run with.
    pub fn last_pads(&self) -> [ButtonMask; 4] {
        self.last_pads
    }

    /// Frames this mock has run since it was created or loaded.
    pub fn frames(&self) -> u64 {
        self.frame
    }

    fn render(&mut self) {
        let t = self.frame as u32;
        let mut i = 0;
        for y in 0..GBA_H {
            let g = (y * 255 / (GBA_H - 1)) as u8;
            for x in 0..GBA_W {
                let r = x.wrapping_add(t) as u8;
                let b = if (x.wrapping_add(y).wrapping_add(t) / 8) % 2 == 0 {
                    0
                } else {
                    255
                };
                self.video[i] = b;
                self.video[i + 1] = g;
                self.video[i + 2] = r;
                self.video[i + 3] = 0;
                i += 4;
            }
        }
    }
}

impl RetroCore for MockCore {
    fn load(&mut self, _rom: &Path) -> Result<(), CoreError> {
        self.frame = 0;
        self.audio.clear();
        self.sram = Some(vec![0; SRAM_LEN]);
        self.render();
        Ok(())
    }

    fn run_frame(&mut self, input: ButtonMask) {
        self.run_frame_pads([
            input,
            ButtonMask::default(),
            ButtonMask::default(),
            ButtonMask::default(),
        ]);
    }

    fn run_frame_pads(&mut self, pads: [ButtonMask; 4]) {
        self.last_pads = pads;
        let start = samples_at(self.frame);
        self.frame += 1;
        let end = samples_at(self.frame);
        self.audio.reserve(((end - start) * 2) as usize);
        for n in start..end {
            let v = (std::f64::consts::TAU * TONE_HZ * n as f64 / SAMPLE_RATE).sin() * AMPLITUDE;
            let s = v as i16;
            self.audio.push(s);
            self.audio.push(s);
        }
        if !self.skip_next {
            self.render();
        }
    }

    fn set_frame_skip(&mut self, skip: bool) {
        self.skip_next = skip;
    }

    fn video_xrgb8888(&self) -> &[u8] {
        &self.video
    }

    /// The pattern is painted at 240x160, so that is the canvas the frontend
    /// must scale from; the trait default would say the same but an explicit
    /// answer keeps the mock honest if GBA_W ever moves.
    fn frame_size(&self) -> (u32, u32) {
        (GBA_W, GBA_H)
    }

    fn rotation(&self) -> Option<u32> {
        self.rotation
    }

    fn take_audio(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.audio)
    }

    fn serialize(&mut self) -> Result<Vec<u8>, CoreError> {
        let mut state = vec![0u8; self.state_bytes];
        state[..8].copy_from_slice(&self.frame.to_le_bytes());
        Ok(state)
    }

    fn unserialize(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let bytes: [u8; 8] = data
            .get(..8)
            .and_then(|head| head.try_into().ok())
            .filter(|_| data.len() == self.state_bytes)
            .ok_or_else(|| {
                CoreError::State(format!(
                    "expected {} bytes, got {}",
                    self.state_bytes,
                    data.len()
                ))
            })?;
        self.frame = u64::from_le_bytes(bytes);
        self.audio.clear();
        self.render();
        Ok(())
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        self.sram.clone()
    }

    fn load_save_ram(&mut self, data: &[u8]) -> Result<(), CoreError> {
        match &mut self.sram {
            Some(s) if s.len() == data.len() => {
                s.copy_from_slice(data);
                Ok(())
            }
            Some(s) => Err(CoreError::State(format!(
                "save ram is {} bytes, got {}",
                s.len(),
                data.len()
            ))),
            None => Err(CoreError::State("no rom loaded".into())),
        }
    }

    fn av_info(&self) -> AvInfo {
        AvInfo {
            fps: FPS,
            sample_rate: SAMPLE_RATE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_frame_pads_keeps_every_port() {
        let mut core = MockCore::new();
        let pads = [
            ButtonMask(ButtonMask::A),
            ButtonMask(ButtonMask::B),
            ButtonMask(ButtonMask::START),
            ButtonMask(ButtonMask::SELECT),
        ];
        core.run_frame_pads(pads);
        assert_eq!(core.last_pads(), pads);
    }

    #[test]
    fn a_single_pad_frame_zeroes_the_other_ports() {
        let mut core = MockCore::new();
        core.run_frame(ButtonMask(ButtonMask::A));
        assert_eq!(
            core.last_pads(),
            [
                ButtonMask(ButtonMask::A),
                ButtonMask::default(),
                ButtonMask::default(),
                ButtonMask::default(),
            ]
        );
    }
}
