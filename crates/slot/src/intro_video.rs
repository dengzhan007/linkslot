//! Tiny H.264-in-MP4 clip loader for the game-intro popup and host preview.
//!
//! The device build uses Cisco's OpenH264 (BSD) to decode the first H.264
//! video track. The handheld popup keeps a small, 15 fps frame strip; the TV
//! detail page uses the timed streaming path to play at up to 30 fps without
//! the popup's frame-count cap. Audio is ignored. Linux and the Windows host
//! decode for real; other hosts compile a stub so the crate stays
//! dependency-light there.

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

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod mp4_bitstream_converter;

#[cfg(any(target_os = "linux", target_os = "windows"))]
const FRAME_MS: u64 = 66;
#[cfg(any(target_os = "linux", target_os = "windows"))]
const MAX_FRAMES: usize = 180;
/// Minimum spacing for the host detail player. Web uploads are capped at
/// 30 fps, so 33 ms keeps every 29/30 fps frame while still sampling legacy
/// 60 fps clips down to the playback budget.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const TIMED_FRAME_MS: u64 = 33;

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn decode(path: &std::path::Path) -> Option<VideoClip> {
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
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn decode_stream(
    path: &std::path::Path,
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
            on_frame(
                rgba,
                w,
                h,
                duration_ms.min(u64::from(u32::MAX)) as u32,
            )
        },
    )
}

/// Like [`decode_stream`], but scales the emitted RGBA frames to fit a custom
/// bounding box. Keeps the handheld popup's 15 fps / 180-frame budget.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn decode_stream_sized(
    path: &std::path::Path,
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
            on_frame(
                rgba,
                w,
                h,
                duration_ms.min(u64::from(u32::MAX)) as u32,
            )
        },
    )
}

/// Stream a clip for real-time host playback: emit every source frame up to
/// 30 fps, pass through the source timestamp and display duration (ms), and do
/// not apply the popup's 180-frame cap. The consumer's bounded channel provides
/// backpressure, so memory stays flat for clips of any length.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn decode_stream_timed(
    path: &std::path::Path,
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

/// Clip duration from the MP4 container (`mvhd`), used by the host detail
/// page's progress bar before the decoder reaches the final frame. Reads only
/// the MP4 box headers from disk instead of slurping the whole file.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn duration_ms(path: &std::path::Path) -> Option<u64> {
    use std::fs::File;
    use std::io::BufReader;
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let reader = mp4::Mp4Reader::read_header(BufReader::new(file), len).ok()?;
    let ms = reader.duration().as_millis() as u64;
    (ms > 0).then_some(ms)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn decode(_path: &std::path::Path) -> Option<VideoClip> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn decode_stream(
    _path: &std::path::Path,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
) -> bool {
    false
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn decode_stream_sized(
    _path: &std::path::Path,
    _max_w: u32,
    _max_h: u32,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u32) -> bool,
) -> bool {
    false
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn decode_stream_timed(
    _path: &std::path::Path,
    _max_w: u32,
    _max_h: u32,
    _on_frame: impl FnMut(Vec<u8>, u32, u32, u64, u64) -> bool,
) -> bool {
    false
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn duration_ms(_path: &std::path::Path) -> Option<u64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn decode_frames(
    path: &std::path::Path,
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

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn fit_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (max_w as f32 / w as f32).min(max_h as f32 / h as f32);
    (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    )
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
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

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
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
