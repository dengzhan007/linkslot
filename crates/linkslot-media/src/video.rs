//! Helper-side OpenH264/MP4 decode loop.  Mirrors the original in-process
//! `slot::intro_video` timing, scaling and flush semantics byte-for-byte.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use mp4::MediaType;
use openh264::decoder::{Decoder, DecoderConfig, Flush};
use openh264::formats::YUVSource;
use openh264::OpenH264API;

use crate::video::mp4_bitstream_converter::Mp4BitstreamConverter;

mod mp4_bitstream_converter;

pub const FRAME_MS: u64 = 66;
pub const TIMED_FRAME_MS: u64 = 33;
pub const MAX_FRAMES: usize = 180;

#[allow(clippy::too_many_arguments)]
pub fn decode_video_frames(
    path: &Path,
    max_w: u32,
    max_h: u32,
    min_frame_ms: u64,
    max_frames: usize,
    report_source_timing: bool,
    cancel: &AtomicBool,
    mut on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> Result<(), String>,
) -> Result<usize, String> {
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let len = file.metadata().map_err(|e| format!("stat {}: {e}", path.display()))?.len();
    let mut reader = mp4::Mp4Reader::read_header(BufReader::new(file), len)
        .map_err(|e| format!("MP4 header: {e}"))?;
    let (track_id, width, height, timescale) = reader
        .tracks()
        .values()
        .find(|track| track.media_type().ok() == Some(MediaType::H264))
        .map(|track| {
            (
                track.track_id(),
                track.width() as u32,
                track.height() as u32,
                track.timescale().max(1),
            )
        })
        .ok_or_else(|| "no H.264 video track".to_string())?;
    if width == 0 || height == 0 {
        return Err("video track has zero dimensions".into());
    }
    let track = reader
        .tracks()
        .get(&track_id)
        .ok_or_else(|| "missing video track".to_string())?;
    let sample_count = track.sample_count();
    let mut converter = Mp4BitstreamConverter::for_mp4_track(track)
        .map_err(|e| format!("MP4 bitstream converter: {e}"))?;
    let decoder_config = DecoderConfig::new()
        .debug(false)
        .flush_after_decode(Flush::NoFlush);
    let mut decoder = Decoder::with_api_config(OpenH264API::from_source(), decoder_config)
        .map_err(|e| format!("OpenH264 decoder: {e}"))?;

    let mut packet = Vec::new();
    let mut full = Vec::new();
    let mut next_keep_ms = 0u64;
    let mut kept = 0usize;
    let mut stopped = false;
    let mut emit = |image: openh264::decoder::DecodedYUV<'_>,
                    pts_ms: u64,
                    source_duration_ms: u64,
                    next_keep_ms: &mut u64,
                    full: &mut Vec<u8>,
                    kept: &mut usize|
     -> Result<bool, String> {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        if pts_ms < *next_keep_ms || (max_frames > 0 && *kept >= max_frames) {
            return Ok(true);
        }
        *next_keep_ms = pts_ms + min_frame_ms;
        let (w, h) = image.dimensions();
        if w == 0 || h == 0 {
            return Ok(false);
        }
        full.resize(w * h * 4, 0);
        image.write_rgba8(full);
        let (tw, th) = fit_size(w as u32, h as u32, max_w, max_h);
        let rgba = scale_rgba(full, w as u32, h as u32, tw, th);
        let reported_duration = if report_source_timing {
            source_duration_ms.max(min_frame_ms)
        } else {
            min_frame_ms
        };
        *kept += 1;
        on_frame(rgba, tw, th, pts_ms, reported_duration)?;
        Ok(true)
    };

    for index in 1..=sample_count {
        if cancel.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        let Some(sample) = reader.read_sample(track_id, index).ok().flatten() else {
            continue;
        };
        let pts_ms = sample.start_time.saturating_mul(1000) / timescale as u64;
        let source_duration_ms = (u64::from(sample.duration) * 1000 / timescale as u64).max(1);
        converter.convert_packet(&sample.bytes, &mut packet);
        match decoder.decode(&packet) {
            Ok(Some(image)) => {
                if !emit(
                    image,
                    pts_ms,
                    source_duration_ms,
                    &mut next_keep_ms,
                    &mut full,
                    &mut kept,
                )? {
                    stopped = true;
                    break;
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("slot: media: intro video decode: {error}"),
        }
        if max_frames > 0 && kept >= max_frames {
            break;
        }
    }
    if !stopped && !cancel.load(Ordering::Relaxed) && (max_frames == 0 || kept < max_frames) {
        if let Ok(rest) = decoder.flush_remaining() {
            let mut pts = next_keep_ms;
            for image in rest {
                if !emit(image, pts, min_frame_ms, &mut next_keep_ms, &mut full, &mut kept)? {
                    break;
                }
                pts += min_frame_ms;
                if max_frames > 0 && kept >= max_frames {
                    break;
                }
            }
        }
    }
    let _ = (width, height);
    if kept == 0 && !cancel.load(Ordering::Relaxed) {
        return Err("video produced no decodable frames".into());
    }
    Ok(kept)
}

fn fit_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (max_w as f32 / w as f32).min(max_h as f32 / h as f32);
    (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    )
}

fn scale_rgba(src: &[u8], sw: u32, sh: u32, tw: u32, th: u32) -> Vec<u8> {
    if sw == tw && sh == th {
        return src.to_vec();
    }
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for y in 0..th {
        let sy = y * sh / th;
        for x in 0..tw {
            let sx = x * sw / tw;
            let from = ((sy * sw + sx) * 4) as usize;
            let to = ((y * tw + x) * 4) as usize;
            out[to..to + 4].copy_from_slice(&src[from..from + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../slot/tests/fixtures/carousel.mp4")
    }

    #[test]
    fn helper_video_matches_expected_popup_and_timed_stats() {
        let cancel = AtomicBool::new(false);
        let mut frames = Vec::new();
        let count = decode_video_frames(&sample(), 260, 220, FRAME_MS, MAX_FRAMES, false, &cancel, |rgba, w, h, pts, dur| {
            frames.push((rgba, w, h, pts, dur));
            Ok(())
        })
        .unwrap();
        assert_eq!(count, frames.len());
        assert!(count > 0 && count <= MAX_FRAMES);
        assert!(frames.iter().all(|(rgba, w, h, _, _)| rgba.len() == (*w * *h * 4) as usize));
        assert!(frames.iter().all(|(_, _, _, _, dur)| *dur == FRAME_MS));
        assert_eq!(count, 177);
        assert_eq!((frames[0].1, frames[0].2), (260, 173));
        assert_eq!(fnv(&frames.iter().flat_map(|f| f.0.iter().copied()).collect::<Vec<_>>()), 0x3c1536c83d6d405c);
        let mut dur_bytes = Vec::new();
        for f in &frames {
            dur_bytes.extend_from_slice(&(f.4 as u32).to_le_bytes());
        }
        assert_eq!(fnv(&dur_bytes), 0xfe0c933e1307cb57);

        let mut timed = 0usize;
        let mut timed_rgba = Vec::new();
        let mut timed_meta = Vec::new();
        let ok = decode_video_frames(&sample(), 640, 360, TIMED_FRAME_MS, 0, true, &cancel, |rgba, w, h, pts, dur| {
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            assert!(w > 0 && h > 0 && dur >= TIMED_FRAME_MS);
            if timed == 0 {
                assert!(pts <= TIMED_FRAME_MS, "first timestamp was {pts}");
            }
            timed += 1;
            timed_rgba.extend_from_slice(&rgba);
            timed_meta.extend_from_slice(&(w as u64).to_le_bytes());
            timed_meta.extend_from_slice(&(h as u64).to_le_bytes());
            timed_meta.extend_from_slice(&pts.to_le_bytes());
            timed_meta.extend_from_slice(&dur.to_le_bytes());
            Ok(())
        })
        .unwrap();
        assert_eq!(ok, 351);
        assert_eq!(fnv(&timed_rgba), 0x29011df287c7ce18);
        assert_eq!(fnv(&timed_meta), 0x74569ffa53fdb992);
    }

    fn fnv(data: &[u8]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in data {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h
    }
}

/// Validate an uploaded MP4 for the handheld: H.264 8-bit 4:2:0 at
/// <=640x480, <=30 fps and at least one sample.  Mirrors the original
/// in-process Web upload guard (including H.265/AV1/VP9 naming).
pub fn validate_video_bytes(body: &[u8]) -> Result<(), String> {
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
    let reader = match mp4::Mp4Reader::read_header(std::io::Cursor::new(body), body.len() as u64) {
        Ok(reader) => reader,
        Err(_) => {
            if let Some(codec) = other_codec(body) {
                return Err(format!("视频是 {codec}；掌机只支持 H.264 MP4"));
            }
            return Err("无法解析 MP4，请使用标准 H.264 MP4".to_string());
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
                return Err(format!("视频是 {codec}；掌机只支持 H.264 MP4"));
            }
            return Err("视频没有 H.264 视频轨；掌机只支持 H.264 MP4".to_string());
        }
    };
    if track.video_profile().is_err() {
        return Err(
            "H.264 配置不受支持；掌机只支持 8-bit 4:2:0 的 Baseline/Main/High".to_string(),
        );
    }
    let (width, height) = (track.width(), track.height());
    if width == 0 || height == 0 {
        return Err("视频分辨率无效".to_string());
    }
    if width > 640 || height > 480 {
        return Err(format!(
            "掌机只播放最大 640×480 的视频，当前 {width}×{height}；请先压缩"
        ));
    }
    if track.sample_count() == 0 {
        return Err("视频没有可播放的帧".to_string());
    }
    let fps = track.frame_rate();
    if fps > 30.5 {
        return Err(format!(
            "掌机只播放 ≤ 30 fps 的视频，当前约 {fps:.0} fps；请先降帧"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod validate_tests {
    use super::*;

    #[test]
    fn small_sample_validates_and_oversize_or_junk_is_rejected() {
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../slot/tests/fixtures");
        let small = std::fs::read(fixtures.join("carousel-small.mp4")).unwrap();
        assert!(validate_video_bytes(&small).is_ok());
        let large = std::fs::read(fixtures.join("carousel.mp4")).unwrap();
        assert!(validate_video_bytes(&large).unwrap_err().contains("640×480"));
        assert!(validate_video_bytes(b"not an mp4").is_err());
        assert!(validate_video_bytes(b"....ftyp....av01....").unwrap_err().contains("AV1"));
    }
}
