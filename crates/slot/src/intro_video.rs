//! Tiny H.264-in-MP4 clip loader for the game-intro popup and host preview.
//!
//! The desktop default decodes in process with OpenH264 (feature
//! `media-inprocess`).  Device/helper builds (`media-helper`, without
//! `media-inprocess`) stream the same frames from the optional `linkslot-media`
//! helper process; the main ELF carries no H.264/MP4 codec symbols.  Audio is
//! ignored.  `duration_ms` reads only the MP4 `mvhd` header in either mode.

use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrame {
    pub rgba: Vec<u8>,
    pub duration_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoClip {
    pub frames: Vec<VideoFrame>,
    pub width: u32,
    pub height: u32,
}

/// One decoded frame, sent to the frontend as soon as it exists. The frontend
/// uploads it as a texture and starts playback without waiting for the tail of
/// the clip.
#[derive(Debug)]
pub enum VideoEvent {
    Frame {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        duration_ms: u32,
    },
    Done,
}

#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
mod mp4_bitstream_converter;

#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
const FRAME_MS: u64 = 66;
#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
const MAX_FRAMES: usize = 180;
/// Minimum spacing for the host detail player. Web uploads are capped at
/// 30 fps, so 33 ms keeps every 29/30 fps frame while still sampling legacy
/// 60 fps clips down to the playback budget.
#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
const TIMED_FRAME_MS: u64 = 33;

// ---------------------------------------------------------------------------
// duration_ms: minimal read-only MP4 box walker (`moov/mvhd`), no mp4 crate
// ---------------------------------------------------------------------------

/// Clip duration from the MP4 container (`mvhd`), used by the host detail
/// page's progress bar before the decoder reaches the final frame.  Reads only
/// box headers plus `mvhd` from disk instead of mapping the whole file.
pub fn duration_ms(path: &Path) -> Option<u64> {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};

    fn read_box_header(file: &mut File, pos: u64, end: u64) -> Option<(u64, [u8; 4], u64)> {
        if pos + 8 > end {
            return None;
        }
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut buf = [0u8; 16];
        file.read_exact(&mut buf[..8]).ok()?;
        let size32 = u32::from_be_bytes(buf[0..4].try_into().ok()?);
        let mut kind = [0u8; 4];
        kind.copy_from_slice(&buf[4..8]);
        let (header, size) = match size32 {
            1 => {
                file.read_exact(&mut buf[8..16]).ok()?;
                (16u64, u64::from_be_bytes(buf[8..16].try_into().ok()?))
            }
            0 => (8u64, end.saturating_sub(pos)),
            n => (8u64, u64::from(n)),
        };
        if size < header || pos.checked_add(size)? > end {
            return None;
        }
        Some((header, kind, size))
    }

    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut pos = 0u64;
    while pos + 8 <= len {
        let (header, kind, size) = read_box_header(&mut file, pos, len)?;
        if &kind == b"moov" {
            let mut child = pos + header;
            let end = pos + size;
            while child + 8 <= end {
                let (ch_header, ch_kind, ch_size) = read_box_header(&mut file, child, end)?;
                if &ch_kind == b"mvhd" {
                    let payload = child + ch_header;
                    let avail = ch_size - ch_header;
                    file.seek(SeekFrom::Start(payload)).ok()?;
                    let mut head = [0u8; 4];
                    file.read_exact(&mut head).ok()?;
                    let version = head[0];
                    let (timescale, duration) = if version == 0 {
                        if avail < 20 {
                            return None;
                        }
                        let mut rest = [0u8; 16];
                        file.read_exact(&mut rest).ok()?;
                        (
                            u32::from_be_bytes(rest[8..12].try_into().ok()?) as u64,
                            u32::from_be_bytes(rest[12..16].try_into().ok()?) as u64,
                        )
                    } else if version == 1 {
                        if avail < 32 {
                            return None;
                        }
                        let mut rest = [0u8; 28];
                        file.read_exact(&mut rest).ok()?;
                        (
                            u32::from_be_bytes(rest[16..20].try_into().ok()?) as u64,
                            u64::from_be_bytes(rest[20..28].try_into().ok()?),
                        )
                    } else {
                        return None;
                    };
                    if timescale == 0 || duration == 0 {
                        return None;
                    }
                    let ms = duration.checked_mul(1000)? / timescale;
                    return (ms > 0).then_some(ms);
                }
                child += ch_size;
            }
            return None;
        }
        pos += size;
    }
    None
}

// ---------------------------------------------------------------------------
// In-process backend (desktop default)
// ---------------------------------------------------------------------------

#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
pub fn decode(path: &Path) -> Option<VideoClip> {
    let mut frames = Vec::new();
    let mut width = 0;
    let mut height = 0;
    let ok = decode_frames(
        path,
        260,
        220,
        FRAME_MS,
        MAX_FRAMES,
        false,
        |rgba, w, h, _pts_ms, duration_ms| {
            if width == 0 {
                width = w;
                height = h;
            }
            frames.push(VideoFrame {
                rgba,
                duration_ms: duration_ms.min(u64::from(u32::MAX)) as u32,
            });
            true
        },
    );
    if !ok || frames.is_empty() {
        return None;
    }
    Some(VideoClip {
        frames,
        width,
        height,
    })
}

/// Decode frames incrementally. `on_frame` returns false when the consumer is
/// gone (the popup was closed), which stops the worker early.
#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
pub fn decode_stream(
    path: &Path,
    mut on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
) -> bool {
    decode_frames(
        path,
        260,
        220,
        FRAME_MS,
        MAX_FRAMES,
        false,
        |rgba, w, h, _pts_ms, duration_ms| {
            on_frame(rgba, w, h, duration_ms.min(u64::from(u32::MAX)) as u32)
        },
    )
}

/// Like [`decode_stream`], but scales the emitted RGBA frames to fit a custom
/// bounding box. Keeps the handheld popup's 15 fps / 180-frame budget.
#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
pub fn decode_stream_sized(
    path: &Path,
    max_w: u32,
    max_h: u32,
    mut on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
) -> bool {
    decode_frames(
        path,
        max_w.max(1),
        max_h.max(1),
        FRAME_MS,
        MAX_FRAMES,
        false,
        |rgba, w, h, _pts_ms, duration_ms| {
            on_frame(rgba, w, h, duration_ms.min(u64::from(u32::MAX)) as u32)
        },
    )
}

/// Stream a clip for real-time host playback: emit every source frame up to
/// 30 fps, pass through the source timestamp and display duration (ms), and do
/// not apply the popup's 180-frame cap.
#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
pub fn decode_stream_timed(
    path: &Path,
    max_w: u32,
    max_h: u32,
    on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
) -> bool {
    decode_frames(
        path,
        max_w.max(1),
        max_h.max(1),
        TIMED_FRAME_MS,
        0,
        true,
        on_frame,
    )
}

#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
fn decode_frames(
    path: &Path,
    max_w: u32,
    max_h: u32,
    min_frame_ms: u64,
    max_frames: usize,
    report_source_timing: bool,
    mut on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
) -> bool {
    use std::fs::File;
    use std::io::BufReader;

    use mp4::MediaType;
    use openh264::decoder::{Decoder, DecoderConfig, Flush};
    use openh264::formats::YUVSource;
    use openh264::OpenH264API;

    use mp4_bitstream_converter::Mp4BitstreamConverter;

    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    let Ok(mut reader) = mp4::Mp4Reader::read_header(BufReader::new(file), len) else {
        return false;
    };
    let Some((track_id, width, height, timescale)) = reader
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
    else {
        return false;
    };
    if width == 0 || height == 0 {
        return false;
    }
    let Some(track) = reader.tracks().get(&track_id) else {
        return false;
    };
    let sample_count = track.sample_count();
    let Ok(mut converter) = Mp4BitstreamConverter::for_mp4_track(track) else {
        return false;
    };
    let decoder_config = DecoderConfig::new()
        .debug(false)
        .flush_after_decode(Flush::NoFlush);
    let Ok(mut decoder) = Decoder::with_api_config(OpenH264API::from_source(), decoder_config) else {
        return false;
    };

    let mut packet = Vec::new();
    let mut full = Vec::new();
    let mut next_keep_ms = 0u64;
    let mut kept = 0usize;
    let mut stopped = false;
    let mut push = |image: openh264::decoder::DecodedYUV<'_>,
                    pts_ms: u64,
                    source_duration_ms: u64,
                    next_keep_ms: &mut u64,
                    full: &mut Vec<u8>,
                    kept: &mut usize|
     -> bool {
        if pts_ms < *next_keep_ms || (max_frames > 0 && *kept >= max_frames) {
            return true;
        }
        *next_keep_ms = pts_ms + min_frame_ms;
        let (w, h) = image.dimensions();
        if w == 0 || h == 0 {
            return false;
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
        on_frame(rgba, tw, th, pts_ms, reported_duration)
    };

    for index in 1..=sample_count {
        let Some(sample) = reader.read_sample(track_id, index).ok().flatten() else {
            continue;
        };
        let pts_ms = sample.start_time.saturating_mul(1000) / timescale as u64;
        let source_duration_ms = (u64::from(sample.duration) * 1000 / timescale as u64).max(1);
        converter.convert_packet(&sample.bytes, &mut packet);
        match decoder.decode(&packet) {
            Ok(Some(image)) => {
                if !push(
                    image,
                    pts_ms,
                    source_duration_ms,
                    &mut next_keep_ms,
                    &mut full,
                    &mut kept,
                ) {
                    stopped = true;
                    break;
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("slot: intro video decode: {error}"),
        }
        if max_frames > 0 && kept >= max_frames {
            break;
        }
    }
    if !stopped && (max_frames == 0 || kept < max_frames) {
        if let Ok(rest) = decoder.flush_remaining() {
            let mut pts = next_keep_ms;
            for image in rest {
                if !push(
                    image,
                    pts,
                    min_frame_ms,
                    &mut next_keep_ms,
                    &mut full,
                    &mut kept,
                ) {
                    stopped = true;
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
    let _ = stopped;
    kept > 0
}

#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
fn fit_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (max_w as f32 / w as f32).min(max_h as f32 / h as f32);
    (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    )
}

#[cfg(all(feature = "media-inprocess", any(target_os = "linux", target_os = "windows")))]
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

#[cfg(feature = "media-inprocess")]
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
    let reader = match mp4::Mp4Reader::read_header(std::io::Cursor::new(body), body.len() as u64) {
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

// ---------------------------------------------------------------------------
// Helper backend (device build: no codec crates in the main ELF)
// ---------------------------------------------------------------------------

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
mod helper_backend {
    use super::*;
    use crate::media_helper::{idle_timeout, run_helper, HelperEnd, HelperMessage};
    use std::ffi::OsString;

    fn video_args(
        path: &Path,
        max_w: u32,
        max_h: u32,
        fps: u32,
        timed: bool,
    ) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            "video".into(),
            "--path".into(),
            path.as_os_str().to_owned(),
            "--max-width".into(),
            max_w.max(1).to_string().into(),
            "--max-height".into(),
            max_h.max(1).to_string().into(),
            "--max-fps".into(),
            fps.to_string().into(),
        ];
        if timed {
            args.push("--timed".into());
        }
        args
    }

    fn decode_video(
        path: &Path,
        max_w: u32,
        max_h: u32,
        fps: u32,
        timed: bool,
        mut on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
    ) -> bool {
        let args = video_args(path, max_w, max_h, fps, timed);
        let mut delivered = 0usize;
        let result = run_helper(&args, idle_timeout(), |message| match message {
            HelperMessage::Frame(header, payload) => {
                let width = u32::from(header.width);
                let height = u32::from(header.height);
                delivered += 1;
                let keep = on_frame(
                    payload,
                    width,
                    height,
                    u64::from(header.pts_ms),
                    u64::from(header.duration_ms),
                );
                Ok(keep)
            }
            HelperMessage::ProbeInfo(_) => Ok(true),
            HelperMessage::Done => Ok(true),
        });
        match result {
            Ok(HelperEnd::Done | HelperEnd::Cancelled) => delivered > 0,
            Err(err) => {
                if !err.contains("cancelled") {
                    eprintln!("slot: media: video preview unavailable: {err}");
                }
                false
            }
        }
    }

    pub fn decode(path: &Path) -> Option<VideoClip> {
        let mut frames = Vec::new();
        let (mut width, mut height) = (0u32, 0u32);
        let ok = decode_video(path, 260, 220, 15, false, |rgba, w, h, _pts, duration| {
            if width == 0 {
                width = w;
                height = h;
            }
            frames.push(VideoFrame {
                rgba,
                duration_ms: duration.min(u64::from(u32::MAX)) as u32,
            });
            true
        });
        if !ok || frames.is_empty() {
            return None;
        }
        Some(VideoClip { frames, width, height })
    }

    pub fn decode_stream(
        path: &Path,
        mut on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
    ) -> bool {
        decode_video(path, 260, 220, 15, false, move |rgba, w, h, _pts, duration| {
            on_frame(rgba, w, h, duration.min(u64::from(u32::MAX)) as u32)
        })
    }

    pub fn decode_stream_sized(
        path: &Path,
        max_w: u32,
        max_h: u32,
        mut on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
    ) -> bool {
        decode_video(path, max_w, max_h, 15, false, move |rgba, w, h, _pts, duration| {
            on_frame(rgba, w, h, duration.min(u64::from(u32::MAX)) as u32)
        })
    }

    pub fn decode_stream_timed(
        path: &Path,
        max_w: u32,
        max_h: u32,
        mut on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
    ) -> bool {
        decode_video(path, max_w, max_h, 30, true, move |rgba, w, h, pts, duration| {
            on_frame(rgba, w, h, pts, duration)
        })
    }

    pub fn validate_video_bytes(body: &[u8]) -> Option<String> {
        use crate::media_helper::{run_helper_input, HelperMessage};
        let args: Vec<std::ffi::OsString> = vec!["probe-video".into(), "--stdin".into()];
        match run_helper_input(&args, body, idle_timeout(), |message| match message {
            HelperMessage::ProbeInfo(_) => Ok(true),
            HelperMessage::Frame(..) => Ok(true),
            HelperMessage::Done => Ok(true),
        }) {
            Ok(_) => None,
            Err(err) => {
                if err.contains("media helper missing") || err.contains("failed to start") {
                    eprintln!("slot: media: {err}");
                    Some(format!("媒体解码组件缺失（linkslot-media）：{err}"))
                } else {
                    Some(err)
                }
            }
        }
    }
}

#[cfg(all(not(feature = "media-inprocess"), feature = "media-helper"))]
pub use helper_backend::{
    decode, decode_stream, decode_stream_sized, decode_stream_timed, validate_video_bytes,
};

// ---------------------------------------------------------------------------
// No-op stubs (feature set without a usable target backend)
// ---------------------------------------------------------------------------

#[cfg(all(
    not(any(feature = "media-inprocess", feature = "media-helper")),
    any(target_os = "linux", target_os = "windows")
))]
pub fn decode(_path: &Path) -> Option<VideoClip> {
    None
}

#[cfg(all(
    feature = "media-inprocess",
    not(any(target_os = "linux", target_os = "windows"))
))]
pub fn decode(_path: &Path) -> Option<VideoClip> {
    None
}

#[cfg(all(
    not(any(feature = "media-inprocess", feature = "media-helper")),
    any(target_os = "linux", target_os = "windows")
))]
pub fn decode_stream(_path: &Path, _on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool) -> bool {
    false
}

#[cfg(all(
    feature = "media-inprocess",
    not(any(target_os = "linux", target_os = "windows"))
))]
pub fn decode_stream(_path: &Path, _on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool) -> bool {
    false
}

#[cfg(all(
    not(any(feature = "media-inprocess", feature = "media-helper")),
    any(target_os = "linux", target_os = "windows")
))]
pub fn decode_stream_sized(
    _path: &Path,
    _max_w: u32,
    _max_h: u32,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
) -> bool {
    false
}

#[cfg(all(
    feature = "media-inprocess",
    not(any(target_os = "linux", target_os = "windows"))
))]
pub fn decode_stream_sized(
    _path: &Path,
    _max_w: u32,
    _max_h: u32,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
) -> bool {
    false
}

#[cfg(all(
    not(any(feature = "media-inprocess", feature = "media-helper")),
    any(target_os = "linux", target_os = "windows")
))]
pub fn decode_stream_timed(
    _path: &Path,
    _max_w: u32,
    _max_h: u32,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
) -> bool {
    false
}

#[cfg(all(
    feature = "media-inprocess",
    not(any(target_os = "linux", target_os = "windows"))
))]
pub fn decode_stream_timed(
    _path: &Path,
    _max_w: u32,
    _max_h: u32,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
) -> bool {
    false
}

#[cfg(not(any(feature = "media-inprocess", feature = "media-helper")))]
pub fn validate_video_bytes(_body: &[u8]) -> Option<String> {
    Some("当前构建未启用视频解码组件".to_string())
}

#[cfg(all(
    test,
    feature = "media-inprocess",
    any(target_os = "linux", target_os = "windows")
))]
mod tests {
    #[test]
    fn decodes_the_bundled_h264_sample() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/carousel.mp4");
        let clip = super::decode(&path).expect("the bundled sample did not decode");
        assert!(!clip.frames.is_empty(), "no video frames");
        assert!(clip.width > 0 && clip.height > 0);
        assert!(clip.frames.iter().all(|frame| frame.duration_ms > 0));
    }

    #[test]
    fn sized_stream_uses_custom_bounds_and_reports_duration() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/carousel.mp4");
        let mut size = None;
        let ok = super::decode_stream_sized(&path, 640, 360, |_rgba, width, height, _| {
            size = Some((width, height));
            false
        });
        assert!(ok);
        let (width, height) = size.unwrap();
        assert!(width <= 640 && height <= 360);
        assert!(width > 0 && height > 0);
        assert!(super::duration_ms(&path).is_some());
    }

    #[test]
    fn streaming_emits_an_early_frame_and_stops_when_asked() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/carousel.mp4");
        let mut frames = 0usize;
        let ok = super::decode_stream(&path, |_rgba, width, height, duration| {
            assert!(width > 0 && height > 0);
            assert!(duration > 0);
            frames += 1;
            frames < 2
        });
        assert!(ok, "no frame was emitted");
        assert_eq!(frames, 2, "the consumer could not stop the decoder");
    }

    #[test]
    fn timed_stream_keeps_at_most_30_fps_and_exposes_source_timing() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/carousel.mp4");
        let mut frames: Vec<(u64, u64)> = Vec::new();
        let ok = super::decode_stream_timed(&path, 640, 360, |_rgba, width, height, pts_ms, duration_ms| {
            assert!(width > 0 && height > 0);
            frames.push((pts_ms, duration_ms));
            true
        });
        assert!(ok, "no timed frame was emitted");
        assert!(frames.len() >= 2);
        assert!(frames[0].0 <= 33, "first timestamp was {}", frames[0].0);
        assert!(
            frames.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 33),
            "timed stream kept frames closer than 30 fps: {frames:?}"
        );
        assert!(frames.iter().all(|(_, duration)| *duration >= 33));
    }
}
