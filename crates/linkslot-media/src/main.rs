//! `linkslot-media` — optional cold-path media decoder helper.
//!
//! Current subcommand: `video --path <abs> --max-width N --max-height N [--max-fps 15|30] [--timed]`.
//! Frames are framed as LSMV messages on stdout; logs go to stderr. Closing
//! stdin cancels decoding.  The binary is never pre-read by the handheld
//! launcher.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use linkslot_media::proto::{
    encode_message, Header, KIND_DONE, KIND_ERROR, KIND_FRAME, KIND_PCM, KIND_PROBE_INFO,
    KIND_SFX_PCM, MAX_PAYLOAD, VERSION,
};
use linkslot_media::{FRAME_MS, MAX_FRAMES, TIMED_FRAME_MS};

const MAX_VIDEO_W: u32 = 640;
const MAX_VIDEO_H: u32 = 360;
const MAX_VIDEO_BYTES: u64 = 256 * 1024 * 1024;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("slot: media: {err}");
            2
        }
    };
    std::process::exit(code);
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err("usage: linkslot-media video --path FILE --max-width N --max-height N [--max-fps 15|30] [--timed]".into());
    };
    match command {
        "--version" | "version" => {
            println!("linkslot-media {} protocol {}", env!("CARGO_PKG_VERSION"), VERSION);
            Ok(())
        }
        "video" => run_video(&args[1..]),
        "probe-video" => run_probe_video(&args[1..]),
        "bgm" => run_bgm(&args[1..]),
        "probe-bgm" => run_probe_bgm(&args[1..]),
        "decode-sfx" => run_decode_sfx(&args[1..]),
        other => Err(format!("unknown subcommand {other}")),
    }
}

fn parse_flag(args: &[String], index: &mut usize, name: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{name} requires a value"))
}

fn run_video(args: &[String]) -> Result<(), String> {
    let mut path: Option<PathBuf> = None;
    let mut max_w: u32 = 260;
    let mut max_h: u32 = 220;
    let mut max_fps: u32 = 15;
    let mut timed = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--path" => path = Some(PathBuf::from(parse_flag(args, &mut i, "--path")?)),
            "--max-width" => {
                max_w = parse_flag(args, &mut i, "--max-width")?
                    .parse()
                    .map_err(|_| "invalid --max-width".to_string())?;
            }
            "--max-height" => {
                max_h = parse_flag(args, &mut i, "--max-height")?
                    .parse()
                    .map_err(|_| "invalid --max-height".to_string())?;
            }
            "--max-fps" => {
                max_fps = parse_flag(args, &mut i, "--max-fps")?
                    .parse()
                    .map_err(|_| "invalid --max-fps".to_string())?;
            }
            "--timed" => timed = true,
            other => return Err(format!("unknown video option {other}")),
        }
        i += 1;
    }
    let path = path.ok_or_else(|| "video requires --path".to_string())?;
    if !path.is_absolute() {
        return Err(format!("video path must be absolute: {}", path.display()));
    }
    if max_w == 0 || max_h == 0 || max_w > MAX_VIDEO_W || max_h > MAX_VIDEO_H {
        return Err(format!("video bounds {max_w}x{max_h} out of 1..={MAX_VIDEO_W}x{MAX_VIDEO_H}"));
    }
    if max_fps != 15 && max_fps != 30 {
        return Err("--max-fps must be 15 or 30".into());
    }
    let meta = std::fs::metadata(&path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("not a regular file: {}", path.display()));
    }
    if meta.len() == 0 || meta.len() > MAX_VIDEO_BYTES {
        return Err(format!("video file size {} out of range", meta.len()));
    }
    let min_frame_ms = if timed {
        TIMED_FRAME_MS
    } else if max_fps == 15 {
        FRAME_MS
    } else {
        TIMED_FRAME_MS
    };
    let max_frames = if timed { 0 } else { MAX_FRAMES };

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_stdin = cancel.clone();
    let _watcher = std::thread::Builder::new()
        .name("media-stdin-cancel".into())
        .spawn(move || {
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 64];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            cancel_stdin.store(true, Ordering::Relaxed);
        });

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let result = linkslot_media::decode_video_frames(
        &path,
        max_w,
        max_h,
        min_frame_ms,
        max_frames,
        timed,
        &cancel,
        |rgba, width, height, pts_ms, duration_ms| {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            if rgba.len() > MAX_PAYLOAD as usize {
                return Err(format!("frame exceeds protocol payload limit ({})", rgba.len()));
            }
            let header = Header::new(
                KIND_FRAME,
                0,
                pts_ms.min(u64::from(u32::MAX)) as u32,
                duration_ms.min(u64::from(u32::MAX)) as u32,
                width.min(u32::from(u16::MAX)) as u16,
                height.min(u32::from(u16::MAX)) as u16,
                rgba.len() as u32,
            );
            let message = encode_message(&header, &rgba)?;
            out.write_all(&message).map_err(|e| format!("stdout closed: {e}"))?;
            out.flush().map_err(|e| format!("stdout flush: {e}"))
        },
    );
    match result {
        Ok(_) => {
            if !cancel.load(Ordering::Relaxed) {
                let header = Header::new(KIND_DONE, 0, 0, 0, 0, 0, 0);
                let _ = out.write_all(&header.encode());
                let _ = out.flush();
            }
            Ok(())
        }
        Err(err) => {
            if cancel.load(Ordering::Relaxed) || err.contains("cancelled") {
                Ok(())
            } else {
                send_error(&mut out, &err);
                Err(err)
            }
        }
    }
}

fn run_probe_video(args: &[String]) -> Result<(), String> {
    if !args.iter().any(|arg| arg == "--stdin") {
        return Err("probe-video requires --stdin".into());
    }
    const MAX_PROBE_BYTES: u64 = 256 * 1024 * 1024;
    let mut body = Vec::new();
    std::io::stdin()
        .take(MAX_PROBE_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("read upload body: {e}"))?;
    if body.len() as u64 > MAX_PROBE_BYTES {
        return Err(format!("视频超过 {} MB 验证上限", MAX_PROBE_BYTES / (1024 * 1024)));
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match linkslot_media::validate_video_bytes(&body) {
        Ok(()) => {
            let payload = br#"{"ok":true}"#;
            let header = Header::new(KIND_PROBE_INFO, 0, 0, 0, 0, 0, payload.len() as u32);
            let message = encode_message(&header, payload)?;
            out.write_all(&message).map_err(|e| e.to_string())?;
            out.write_all(&Header::new(KIND_DONE, 0, 0, 0, 0, 0, 0).encode())
                .map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
            Ok(())
        }
        Err(reason) => {
            send_error(&mut out, &reason);
            Ok(())
        }
    }
}

fn send_error<W: Write>(out: &mut W, message: &str) {
    let payload = message.as_bytes();
    let len = payload.len().min(MAX_PAYLOAD as usize);
    let header = Header::new(KIND_ERROR, 0, 0, 0, 0, 0, len as u32);
    if let Ok(bytes) = encode_message(&header, &payload[..len]) {
        let _ = out.write_all(&bytes);
        let _ = out.flush();
    }
}


fn arg_value(args: &[String], name: &str) -> Result<Option<String>, String> {
    let Some(pos) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    args.get(pos + 1)
        .cloned()
        .map(Some)
        .ok_or_else(|| format!("{name} requires a value"))
}

fn run_bgm(args: &[String]) -> Result<(), String> {
    let path = PathBuf::from(
        arg_value(args, "--path")?.ok_or_else(|| "bgm requires --path".to_string())?,
    );
    if !path.is_absolute() {
        return Err(format!("bgm path must be absolute: {}", path.display()));
    }
    let out_rate: u32 = arg_value(args, "--out-rate")?
        .unwrap_or_else(|| "48000".into())
        .parse()
        .map_err(|_| "invalid --out-rate".to_string())?;
    let channels: u16 = arg_value(args, "--channels")?
        .unwrap_or_else(|| "2".into())
        .parse()
        .map_err(|_| "invalid --channels".to_string())?;
    let packet: usize = arg_value(args, "--packet-frames")?
        .unwrap_or_else(|| "512".into())
        .parse()
        .map_err(|_| "invalid --packet-frames".to_string())?;
    if !(1..=65535).contains(&out_rate) || !(1..=2).contains(&channels) || packet == 0 || packet > 4096 {
        return Err("invalid bgm audio parameters".into());
    }
    let meta = std::fs::metadata(&path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > 512 * 1024 * 1024 {
        return Err(format!("bgm file unavailable or too large: {}", path.display()));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_stdin = cancel.clone();
    let _watcher = std::thread::Builder::new()
        .name("media-stdin-cancel".into())
        .spawn(move || {
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 64];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            cancel_stdin.store(true, Ordering::Relaxed);
        });
    let mut decoder = linkslot_media::TrackDecoder::open(&path)?;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut buf = Vec::new();
    let mut seq: u32 = 0;
    let mut total_frames: u64 = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let frames = decoder.read_stereo(out_rate, packet, &mut buf);
        if frames == 0 {
            if !cancel.load(Ordering::Relaxed) {
                let _ = out.write_all(&Header::new(KIND_DONE, 0, 0, 0, 0, 0, 0).encode());
                let _ = out.flush();
            }
            return Ok(());
        }
        let payload: Vec<u8> = if channels == 2 {
            buf.iter().flat_map(|s| s.to_le_bytes()).collect()
        } else {
            buf.chunks_exact(2)
                .flat_map(|pair| ((pair[0] + pair[1]) * 0.5).to_le_bytes())
                .collect()
        };
        if payload.len() > MAX_PAYLOAD as usize {
            send_error(&mut out, "pcm packet exceeds protocol payload limit");
            return Err("pcm packet exceeds protocol payload limit".into());
        }
        let pts = (total_frames.saturating_mul(1000) / u64::from(out_rate)) as u32;
        let header = Header::new(KIND_PCM, seq, pts, 0, channels, 0, payload.len() as u32);
        let message = encode_message(&header, &payload)?;
        out.write_all(&message).map_err(|e| format!("stdout closed: {e}"))?;
        out.flush().map_err(|e| format!("stdout flush: {e}"))?;
        total_frames += frames as u64;
        seq = seq.wrapping_add(1);
    }
    Ok(())
}

fn run_probe_bgm(args: &[String]) -> Result<(), String> {
    let path = PathBuf::from(
        arg_value(args, "--path")?.ok_or_else(|| "probe-bgm requires --path".to_string())?,
    );
    if !path.is_absolute() {
        return Err(format!("probe-bgm path must be absolute: {}", path.display()));
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut decoder = match linkslot_media::TrackDecoder::open(&path) {
        Ok(decoder) => decoder,
        Err(err) => {
            send_error(&mut out, &err);
            return Ok(());
        }
    };
    let mut samples = Vec::new();
    let frames = decoder.read_stereo(48_000, 512, &mut samples);
    if frames == 0 || samples.is_empty() {
        send_error(&mut out, "音频文件无法解码出有效声音");
        return Ok(());
    }
    let payload = format!(
        "{{\"source_rate\":{},\"channels\":{}}}",
        decoder.src_rate, decoder.channels
    );
    let header = Header::new(KIND_PROBE_INFO, 0, 0, 0, 0, 0, payload.len() as u32);
    let message = encode_message(&header, payload.as_bytes())?;
    out.write_all(&message).map_err(|e| e.to_string())?;
    out.write_all(&Header::new(KIND_DONE, 0, 0, 0, 0, 0, 0).encode())
        .map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn run_decode_sfx(args: &[String]) -> Result<(), String> {
    if !args.iter().any(|arg| arg == "--stdin") {
        return Err("decode-sfx requires --stdin".into());
    }
    let hint = arg_value(args, "--hint")?;
    const MAX_SFX_BYTES: u64 = 1024 * 1024;
    let mut body = Vec::new();
    std::io::stdin()
        .take(MAX_SFX_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("read sfx body: {e}"))?;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    if body.len() as u64 > MAX_SFX_BYTES {
        send_error(&mut out, "音频文件超过 1 MB 上限，请使用短提示音");
        return Ok(());
    }
    match linkslot_media::decode_custom_audio(&body, hint.as_deref()) {
        Ok(pcm) => {
            let payload: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            if payload.len() > MAX_PAYLOAD as usize {
                send_error(&mut out, "音频过长，超过协议上限");
                return Ok(());
            }
            let header = Header::new(KIND_SFX_PCM, 0, 0, 0, 1, 0, payload.len() as u32);
            let message = encode_message(&header, &payload)?;
            out.write_all(&message).map_err(|e| e.to_string())?;
            out.write_all(&Header::new(KIND_DONE, 0, 0, 0, 0, 0, 0).encode())
                .map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
            Ok(())
        }
        Err(reason) => {
            send_error(&mut out, &reason);
            Ok(())
        }
    }
}
