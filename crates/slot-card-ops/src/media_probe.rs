//! Headless media upload probes shared by the Web routes and the handheld's
//! Web/in-process paths.  With `media-inprocess` the codec crates are used
//! locally; with `media-helper` the work is delegated to `linkslot-media`.

use std::path::Path;

pub fn is_supported_audio(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('.') {
        return false;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "wav" | "ogg" | "mp3")
}

#[cfg(feature = "media-inprocess")]
mod inprocess {
    use super::*;
    use std::fs::File;
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::{FormatOptions, FormatReader};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    /// Decode-only stereo resampler copied from the original BGM decoder.
    struct TrackDecoder {
        format: Box<dyn FormatReader>,
        decoder: Box<dyn Decoder>,
        track_id: u32,
        src_rate: u32,
        channels: usize,
        src_buf: Vec<f32>,
        src_pos: f64,
    }

    impl TrackDecoder {
        fn open(path: &Path) -> Result<Self, String> {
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

        fn read_stereo(&mut self, out_rate: u32, frames: usize, out: &mut Vec<f32>) -> usize {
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
                    let r =
                        self.src_buf[a + 1] + (self.src_buf[b + 1] - self.src_buf[a + 1]) * frac;
                    out.push(l);
                    out.push(r);
                    self.src_pos += step;
                    continue;
                }
                if idx > 0 && idx < avail_frames {
                    self.src_buf.drain(..idx * 2);
                    self.src_pos -= idx as f64;
                } else if idx >= avail_frames {
                    self.src_buf.clear();
                    self.src_pos = 0.0;
                }
                if !self.decode_next_packet() {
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

    pub fn probe_bgm_file(path: &Path) -> Result<(u32, usize), String> {
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !matches!(ext.as_str(), "wav" | "ogg" | "mp3") {
            return Err("仅支持 WAV、OGG、MP3 背景音乐".to_string());
        }
        let mut decoder = TrackDecoder::open(path)?;
        let mut samples = Vec::new();
        let frames = decoder.read_stereo(48_000, 512, &mut samples);
        if frames == 0 || samples.is_empty() {
            return Err("音频文件无法解码出有效声音".to_string());
        }
        Ok((decoder.src_rate, decoder.channels))
    }

    pub fn validate_video_bytes(body: &[u8]) -> Option<String> {
        let other_codec = |body: &[u8]| -> Option<&'static str> {
            for window in body.windows(4) {
                if window == b"hvc1" || window == b"hev1" {
                    return Some("H.265/HEVC");
                }
                if window == b"av01" {
                    return Some("AV1");
                }
                if window == b"vp09" {
                    return Some("VP9");
                }
            }
            None
        };
        let reader = match mp4::Mp4Reader::read_header(std::io::Cursor::new(body), body.len() as u64)
        {
            Ok(reader) => reader,
            Err(_) => {
                if let Some(codec) = other_codec(body) {
                    return Some(format!("视频是 {codec}；掌机只支持 H.264 MP4"));
                }
                return Some("无法解析 MP4，请使用标准 H.264 MP4".to_string());
            }
        };
        let track = match reader
            .tracks()
            .values()
            .find(|track| track.media_type().ok() == Some(mp4::MediaType::H264))
        {
            Some(track) => track,
            None => {
                if let Some(codec) = other_codec(body) {
                    return Some(format!("视频是 {codec}；掌机只支持 H.264 MP4"));
                }
                return Some("视频没有 H.264 视频轨；掌机只支持 H.264 MP4".to_string());
            }
        };
        if track.video_profile().is_err() {
            return Some(
                "H.264 配置不受支持；掌机只支持 8-bit 4:2:0 的 Baseline/Main/High".to_string(),
            );
        }
        let (width, height) = (track.width(), track.height());
        if width == 0 || height == 0 {
            return Some("视频分辨率无效".to_string());
        }
        if width > 640 || height > 480 {
            return Some(format!(
                "掌机只播放最大 640×480 的视频，当前 {width}×{height}；请先压缩"
            ));
        }
        if track.sample_count() == 0 {
            return Some("视频没有可播放的帧".to_string());
        }
        let fps = track.frame_rate();
        if fps > 30.5 {
            return Some(format!(
                "掌机只播放 ≤ 30 fps 的视频，当前约 {fps:.0} fps；请先降帧"
            ));
        }
        None
    }
}

#[cfg(feature = "media-inprocess")]
pub use inprocess::{probe_bgm_file, validate_video_bytes};

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
mod helper_backend {
    use super::*;
    use crate::media_helper::{
        idle_timeout, run_helper, run_helper_input, HelperMessage,
    };

    fn bgm_helper_error(err: String) -> String {
        if err.contains("media helper missing") || err.contains("failed to start") {
            eprintln!("slot: bgm: {err}");
            format!("BGM 解码组件缺失（linkslot-media）：{err}")
        } else {
            err
        }
    }

    pub fn probe_bgm_file(path: &Path) -> Result<(u32, usize), String> {
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !matches!(ext.as_str(), "wav" | "ogg" | "mp3") {
            return Err("仅支持 WAV、OGG、MP3 背景音乐".to_string());
        }
        let abs = std::path::absolute(path).map_err(|e| format!("open: {e}"))?;
        let args: Vec<std::ffi::OsString> = vec![
            "probe-bgm".into(),
            "--path".into(),
            abs.into_os_string(),
        ];
        let mut info: Option<String> = None;
        run_helper(&args, idle_timeout(), |message| {
            if let HelperMessage::ProbeInfo(payload) = message {
                info = Some(payload);
            }
            Ok(true)
        })
        .map_err(bgm_helper_error)?;
        let Some(info) = info else {
            return Err("音频文件无法解码出有效声音".to_string());
        };
        let value: serde_json::Value =
            serde_json::from_str(&info).map_err(|e| format!("probe: {e}"))?;
        let rate = value
            .get("source_rate")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "probe: missing source_rate".to_string())? as u32;
        let channels = value
            .get("channels")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "probe: missing channels".to_string())? as usize;
        Ok((rate, channels))
    }

    pub fn video_helper_error(err: String) -> String {
        if err.contains("media helper missing") || err.contains("failed to start") {
            eprintln!("slot: media: {err}");
            format!("媒体解码组件缺失（linkslot-media）：{err}")
        } else {
            err
        }
    }

    pub fn validate_video_bytes(body: &[u8]) -> Option<String> {
        let args: Vec<std::ffi::OsString> = vec!["probe-video".into(), "--stdin".into()];
        match run_helper_input(&args, body, idle_timeout(), |message| match message {
            HelperMessage::ProbeInfo(_) | HelperMessage::Frame(..) | HelperMessage::Done => Ok(true),
        }) {
            Ok(_) => None,
            Err(err) => Some(video_helper_error(err)),
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn missing_media_helper_keeps_the_stable_error_contract() {
            let bgm = super::bgm_helper_error(
                "media helper missing at /missing/linkslot-media".to_string(),
            );
            assert!(bgm.contains("BGM 解码组件缺失（linkslot-media）"), "{bgm}");
            let video = super::video_helper_error(
                "media helper missing at /missing/linkslot-media".to_string(),
            );
            assert!(video.contains("媒体解码组件缺失（linkslot-media）"), "{video}");
            let real = super::video_helper_error("视频没有 H.264 视频轨".to_string());
            assert_eq!(real, "视频没有 H.264 视频轨");
        }
    }
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
pub use helper_backend::{probe_bgm_file, validate_video_bytes};

#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
pub fn probe_bgm_file(_path: &Path) -> Result<(u32, usize), String> {
    Err("当前构建未启用背景音乐解码组件".to_string())
}

#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
pub fn validate_video_bytes(_body: &[u8]) -> Option<String> {
    Some("当前构建未启用视频解码组件".to_string())
}
