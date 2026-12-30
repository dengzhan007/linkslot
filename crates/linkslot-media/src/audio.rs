//! Helper-side audio decoding copied verbatim from the original in-process
//! BGM and switch-SFX decoders so reference outputs match sample-for-sample.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

const SWITCH_SFX_HZ: u32 = 48_000;
const MAX_CLIP_SECS: f32 = 2.0;

pub struct TrackDecoder {
    pub format: Box<dyn FormatReader>,
    pub decoder: Box<dyn Decoder>,
    pub track_id: u32,
    pub src_rate: u32,
    pub channels: usize,
    /// Interleaved stereo `f32` samples at `src_rate` ready for resampling.
    src_buf: Vec<f32>,
    /// Fractional frame cursor inside `src_buf` (in stereo frames).
    src_pos: f64,
}

impl TrackDecoder {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open: {e}"))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("probe: {e}"))?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| "no audio track".to_string())?;
        let track_id = track.id;
        let src_rate = track.codec_params.sample_rate.unwrap_or(44_100);
        let channels = track
            .codec_params
            .channels
            .map(|c| c.count())
            .unwrap_or(2)
            .max(1);
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("decoder: {e}"))?;
        Ok(Self {
            format,
            decoder,
            track_id,
            src_rate,
            channels,
            src_buf: Vec::new(),
            src_pos: 0.0,
        })
    }

    /// Decode and resample up to `frames` stereo frames at `out_rate` into `out` (interleaved L/R).
    /// Returns the number of stereo frames written (0 means EOF).
    pub fn read_stereo(&mut self, out_rate: u32, frames: usize, out: &mut Vec<f32>) -> usize {
        out.clear();
        let step = self.src_rate as f64 / out_rate.max(1) as f64;
        while out.len() / 2 < frames {
            let avail_frames = self.src_buf.len() / 2;
            let idx = self.src_pos as usize;
            if idx + 1 < avail_frames {
                let frac = (self.src_pos - idx as f64) as f32;
                let a = idx * 2;
                let b = (idx + 1) * 2;
                let l = self.src_buf[a] + (self.src_buf[b] - self.src_buf[a]) * frac;
                let r = self.src_buf[a + 1] + (self.src_buf[b + 1] - self.src_buf[a + 1]) * frac;
                out.push(l);
                out.push(r);
                self.src_pos += step;
                continue;
            }
            // Discard already-consumed frames before decoding the next packet.
            if idx > 0 && idx < avail_frames {
                self.src_buf.drain(..idx * 2);
                self.src_pos -= idx as f64;
            } else if idx >= avail_frames {
                self.src_buf.clear();
                self.src_pos = 0.0;
            }
            if !self.decode_next_packet() {
                // Flush the very last sample if one remains.
                if self.src_buf.len() >= 2 && (self.src_pos as usize) == 0 {
                    out.push(self.src_buf[0]);
                    out.push(self.src_buf[1]);
                    self.src_buf.clear();
                }
                break;
            }
        }
        out.len() / 2
    }

    fn decode_next_packet(&mut self) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(_)) => return false,
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => return false,
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    let ch = spec.channels.count().max(1);
                    self.src_rate = spec.rate;
                    self.channels = ch;
                    let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                    sbuf.copy_interleaved_ref(decoded);
                    let samples = sbuf.samples();
                    if ch == 1 {
                        self.src_buf.reserve(samples.len() * 2);
                        for &v in samples {
                            self.src_buf.push(v);
                            self.src_buf.push(v);
                        }
                    } else if ch == 2 {
                        self.src_buf.extend_from_slice(samples);
                    } else {
                        self.src_buf.reserve((samples.len() / ch) * 2);
                        for frame in samples.chunks_exact(ch) {
                            self.src_buf.push(frame[0]);
                            self.src_buf.push(frame[1]);
                        }
                    }
                    if !self.src_buf.is_empty() {
                        return true;
                    }
                }
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(_) => return false,
            }
        }
    }
}


pub fn decode_custom_audio(bytes: &[u8], hint_ext: Option<&str>) -> Result<Vec<i16>, String> {
    let cursor = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = hint_ext {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("无法识别音频格式（仅支持 WAV/OGG/MP3）：{e}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "音频文件缺少音轨".to_string())?;
    let track_id = track.id;
    let src_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| "音频文件缺少采样率信息".to_string())?;
    let channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(1)
        .max(1);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("不支持的音频编码：{e}"))?;

    let max_src_frames = (src_rate as f32 * MAX_CLIP_SECS) as usize;
    let mut mono_src: Vec<f32> = Vec::new();

    loop {
        if mono_src.len() >= max_src_frames {
            break;
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => break,
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let spec = *decoded.spec();
        let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sbuf.copy_interleaved_ref(decoded);
        let samples = sbuf.samples();
        let ch = spec.channels.count().max(channels);
        for frame in samples.chunks_exact(ch) {
            let sum: f32 = frame.iter().copied().sum();
            mono_src.push(sum / ch as f32);
            if mono_src.len() >= max_src_frames {
                break;
            }
        }
    }

    if mono_src.is_empty() {
        return Err("音频文件未包含有效采样".to_string());
    }

    // Resample to 48 kHz.
    let resampled: Vec<f32> = if src_rate == SWITCH_SFX_HZ {
        mono_src
    } else {
        let ratio = SWITCH_SFX_HZ as f32 / src_rate as f32;
        let out_len = ((mono_src.len() as f32 * ratio).round() as usize).max(1);
        let last = mono_src.len() - 1;
        (0..out_len)
            .map(|i| {
                let x = i as f32 / ratio;
                let a = (x as usize).min(last);
                let b = (a + 1).min(last);
                let f = x - a as f32;
                mono_src[a] * (1.0 - f) + mono_src[b] * f
            })
            .collect()
    };

    // Gentle 15 ms tail fade-out so trimmed clips never pop.
    let mut buf = resampled;
    let fade = (SWITCH_SFX_HZ as usize * 15 / 1000).min(buf.len());
    let start = buf.len() - fade;
    for (i, s) in buf[start..].iter_mut().enumerate() {
        let t = 1.0 - (i as f32 / fade.max(1) as f32);
        *s *= t;
    }

    Ok(buf
        .into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect())
}


#[cfg(test)]
mod tests {
    use super::*;

    fn wav_48k_mono_const(samples: usize, value: i16) -> Vec<u8> {
        let data_len = (samples * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&48_000u32.to_le_bytes());
        out.extend_from_slice(&96_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for _ in 0..samples {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    #[test]
    fn bgm_decoder_streams_stereo_f32_chunks_including_tail() {
        let dir = std::env::temp_dir().join(format!("linkslot-media-audio-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("const.wav");
        std::fs::write(&path, wav_48k_mono_const(1024, 8192)).unwrap();
        let mut decoder = TrackDecoder::open(&path).unwrap();
        let mut out = Vec::new();
        let first = decoder.read_stereo(48_000, 512, &mut out);
        assert_eq!(first, 512);
        assert_eq!(out.len(), 1024);
        assert!((out[0] - 0.25).abs() < 0.002, "first {0}", out[0]);
        assert!((out[1] - 0.25).abs() < 0.002);
        let second = decoder.read_stereo(48_000, 512, &mut out);
        assert_eq!(second, 512);
        assert_eq!(decoder.read_stereo(48_000, 512, &mut out), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_sfx_decode_returns_mono_48k_and_rejects_junk() {
        let wav = wav_48k_mono_const(1024, 8192);
        let pcm = decode_custom_audio(&wav, Some("wav")).unwrap();
        assert!(!pcm.is_empty());
        assert!((i32::from(pcm[0]) - 8192).abs() < 20, "first {}", pcm[0]);
        assert!(i32::from(*pcm.last().unwrap()).abs() < 400, "tail fade must attenuate");
        assert!(decode_custom_audio(b"not audio", Some("mp3")).is_err());
    }
}
