//! GBA BIOS boot animation playback for PaperPlane.
//!
//! BaseOS plays `linkSlot/Metadata/gba_boot.{anim,wav}` with its own
//! `/usr/sbin/baseos-boot-anim`.  PaperPlane has no such helper, so
//! `slot-bootanim` runs from `/frontend/linkslot/start.sh` before the
//! frontend: it decodes the SBAN frames onto the framebuffer (DRM fbdev
//! emulation on mainline) and plays the WAV through ALSA, then exits.
//!
//! This library holds the pure format codecs and policy so they are testable
//! on the host without a framebuffer or sound card.

pub const ANIM_REL: &str = "linkSlot/Metadata/gba_boot.anim";
pub const WAV_REL: &str = "linkSlot/Metadata/gba_boot.wav";
pub const CONF_REL: &str = "linkSlot/Config/boot_intro.conf";
pub const STATE_REL: &str = "linkSlot/Config/slot.state";
pub const GBA_W: u32 = 240;
pub const GBA_H: u32 = 160;
const SBAN_MIN_FRAMES: u16 = 160;
const SBAN_MAX_FRAMES: u16 = 220;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimHeader {
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub frame_count: u16,
    pub audio_delay_frames: u16,
    pub flags: u32,
}

#[derive(Debug, Clone)]
pub struct Anim {
    pub header: AnimHeader,
    /// Byte range of each frame's RLE payload inside the file buffer.
    pub frames: Vec<(usize, usize)>,
}

/// Parse the 20-byte SBAN header and the frame table.
///
/// Layout (little endian): `SBAN`, u16 version=1, u16 width, u16 height,
/// u16 fps, u16 frame_count, u16 audio_delay_frames, u32 flags; then for each
/// frame a u32 payload length followed by its RLE bytes.
pub fn parse_anim(data: &[u8]) -> Result<Anim, String> {
    if data.len() < 20 || &data[0..4] != b"SBAN" {
        return Err("not an SBAN animation".into());
    }
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let version = u16_at(4);
    if version != 1 {
        return Err(format!("unsupported SBAN version {version}"));
    }
    let header = AnimHeader {
        width: u16_at(6),
        height: u16_at(8),
        fps: u16_at(10),
        frame_count: u16_at(12),
        audio_delay_frames: u16_at(14),
        flags: u32::from_le_bytes([data[16], data[17], data[18], data[19]]),
    };
    if header.width != GBA_W as u16 || header.height != GBA_H as u16 {
        return Err(format!("unexpected frame size {}x{}", header.width, header.height));
    }
    if header.fps == 0 {
        return Err("fps is zero".into());
    }
    if header.frame_count < SBAN_MIN_FRAMES || header.frame_count > SBAN_MAX_FRAMES {
        return Err(format!("frame count {} out of range", header.frame_count));
    }
    let mut frames = Vec::with_capacity(header.frame_count as usize);
    let mut pos = 20usize;
    for idx in 0..header.frame_count as usize {
        if pos + 4 > data.len() {
            return Err(format!("truncated frame table at frame {idx}"));
        }
        let len = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        pos += 4;
        if pos + len > data.len() {
            return Err(format!("truncated frame payload at frame {idx}"));
        }
        frames.push((pos, pos + len));
        pos += len;
    }
    Ok(Anim { header, frames })
}

/// Decode one RLE frame into `out` (RGB565 pixels, `width * height` entries).
///
/// RLE: control byte `c`.  `c & 0x80 != 0`: run of `(c & 0x7f) + 1` copies of
/// the next u16 pixel.  Otherwise a literal run of `c + 1` u16 pixels.
pub fn decode_frame(rle: &[u8], out: &mut Vec<u16>) -> Result<(), String> {
    out.clear();
    let need = (GBA_W * GBA_H) as usize;
    out.reserve(need);
    let mut i = 0usize;
    while i < rle.len() {
        let ctrl = rle[i];
        i += 1;
        if ctrl & 0x80 != 0 {
            let run = (ctrl & 0x7f) as usize + 1;
            if i + 2 > rle.len() {
                return Err("truncated RLE run".into());
            }
            let px = u16::from_le_bytes([rle[i], rle[i + 1]]);
            i += 2;
            for _ in 0..run {
                if out.len() >= need {
                    return Err("RLE frame overflows its pixel count".into());
                }
                out.push(px);
            }
        } else {
            let lit = ctrl as usize + 1;
            if i + lit * 2 > rle.len() {
                return Err("truncated RLE literal".into());
            }
            for _ in 0..lit {
                if out.len() >= need {
                    return Err("RLE frame overflows its pixel count".into());
                }
                out.push(u16::from_le_bytes([rle[i], rle[i + 1]]));
                i += 2;
            }
        }
    }
    if out.len() != need {
        return Err(format!("RLE frame has {} pixels, expected {need}", out.len()));
    }
    Ok(())
}

/// Encode RGB565 pixels in the same RLE format (for tests/tools).
pub fn rle_encode_rgb565(pixels: &[u16], out: &mut Vec<u8>) {
    let mut i = 0;
    let n = pixels.len();
    while i < n {
        let px = pixels[i];
        let mut run = 1usize;
        while i + run < n && run < 128 && pixels[i + run] == px {
            run += 1;
        }
        if run >= 3 {
            out.push(0x80 | ((run - 1) as u8));
            out.extend_from_slice(&px.to_le_bytes());
            i += run;
        } else {
            let start = i;
            let mut lit = 0usize;
            while i < n && lit < 128 {
                let mut next_run = 1usize;
                while i + next_run < n && next_run < 3 && pixels[i + next_run] == pixels[i] {
                    next_run += 1;
                }
                if next_run >= 3 && lit > 0 {
                    break;
                }
                i += 1;
                lit += 1;
            }
            out.push((lit - 1) as u8);
            for &p in &pixels[start..start + lit] {
                out.extend_from_slice(&p.to_le_bytes());
            }
        }
    }
}

/// Integer aspect-fit of a 240x160 frame on a panel, centred.
pub fn fit_rect(frame_w: u32, frame_h: u32, panel_w: u32, panel_h: u32) -> (u32, u32, u32, u32) {
    let scale = (panel_w / frame_w).min(panel_h / frame_h).max(1);
    let w = frame_w * scale;
    let h = frame_h * scale;
    (
        panel_w.saturating_sub(w) / 2,
        panel_h.saturating_sub(h) / 2,
        w,
        h,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wav {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub data_offset: usize,
    pub data_len: usize,
}

/// Parse a RIFF/WAVE PCM file (16-bit PCM expected).
pub fn parse_wav(data: &[u8]) -> Result<Wav, String> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
        let body = pos + 8;
        if body + size > data.len() {
            return Err("truncated WAV chunk".into());
        }
        if id == b"fmt " && size >= 16 {
            let format = u16::from_le_bytes([data[body], data[body + 1]]);
            let channels = u16::from_le_bytes([data[body + 2], data[body + 3]]);
            let rate = u32::from_le_bytes([data[body + 4], data[body + 5], data[body + 6], data[body + 7]]);
            let bits = u16::from_le_bytes([data[body + 14], data[body + 15]]);
            if format != 1 {
                return Err(format!("unsupported WAV format {format}"));
            }
            fmt = Some((format, channels, rate, bits));
        } else if id == b"data" {
            let (_, channels, rate, bits) = fmt.ok_or("WAV data before fmt chunk")?;
            return Ok(Wav {
                sample_rate: rate,
                channels,
                bits,
                data_offset: body,
                data_len: size,
            });
        }
        pos = body + size + (size & 1);
    }
    Err("WAV has no data chunk".into())
}

/// Read `key=value` from a simple text config.
pub fn conf_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key {
                return Some(v.trim());
            }
        }
    }
    None
}

/// Whether the boot animation should play for this boot.
///
/// Mirrors `boot_intro::BootIntroConfig` + `fast_resume_wanted`: mode must be
/// `gba_bios`, and with `fast_resume_only=1` only when `slot.state` records a
/// cart with resume-load enabled (default on, `resume_load_default=0` off).
pub fn should_play(conf_text: &str, state_text: Option<&str>) -> bool {
    if conf_value(conf_text, "mode") != Some("gba_bios") {
        return false;
    }
    let fast_resume_only = matches!(
        conf_value(conf_text, "fast_resume_only"),
        Some("1") | Some("true")
    );
    if !fast_resume_only {
        return true;
    }
    let Some(state) = state_text else {
        return false;
    };
    let cart = conf_value(state, "cart").unwrap_or("");
    if cart.is_empty() {
        return false;
    }
    !matches!(conf_value(state, "resume_load_default"), Some("0") | Some("false"))
}

/// Playback volume percent from the config and `slot.state` audio settings.
pub fn volume_percent(conf_text: &str, state_text: Option<&str>) -> u8 {
    let mode = conf_value(conf_text, "volume_mode").unwrap_or("system");
    if mode == "fixed" {
        return conf_value(conf_text, "volume")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(50)
            .min(100);
    }
    let state = state_text.unwrap_or("");
    if matches!(conf_value(state, "muted"), Some("1") | Some("true")) {
        return 0;
    }
    conf_value(state, "volume")
        .and_then(|v| v.parse::<u8>().ok())
        .unwrap_or(60)
        .min(100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_anim(frames: &[Vec<u16>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"SBAN");
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(GBA_W as u16).to_le_bytes());
        out.extend_from_slice(&(GBA_H as u16).to_le_bytes());
        out.extend_from_slice(&60u16.to_le_bytes());
        out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        for frame in frames {
            let mut rle = Vec::new();
            rle_encode_rgb565(frame, &mut rle);
            out.extend_from_slice(&(rle.len() as u32).to_le_bytes());
            out.extend_from_slice(&rle);
        }
        out
    }

    #[test]
    fn sban_header_and_frames_parse_and_decode() {
        let mut frame = vec![0x1234u16; (GBA_W * GBA_H) as usize];
        frame[0] = 0xffff;
        frame[1] = 0x0000;
        let mut frames = vec![frame.clone(); 160];
        frames[1] = vec![0x07e0u16; (GBA_W * GBA_H) as usize];
        let blob = make_anim(&frames);
        let anim = parse_anim(&blob).unwrap();
        assert_eq!(anim.header.frame_count, 160);
        assert_eq!(anim.header.fps, 60);
        assert_eq!(anim.frames.len(), 160);
        let (a, b) = anim.frames[0];
        let mut out = Vec::new();
        decode_frame(&blob[a..b], &mut out).unwrap();
        assert_eq!(out, frame);
        let (a, b) = anim.frames[1];
        decode_frame(&blob[a..b], &mut out).unwrap();
        assert_eq!(out[0], 0x07e0);
    }

    #[test]
    fn bad_sban_inputs_are_rejected() {
        assert!(parse_anim(b"").is_err());
        assert!(parse_anim(b"SBAN").is_err());
        let mut blob = make_anim(&vec![vec![0u16; (GBA_W * GBA_H) as usize]; 160]);
        blob[0] = b'X';
        assert!(parse_anim(&blob).is_err());
        let mut short = vec![0u8; 20 + 4];
        short[0..4].copy_from_slice(b"SBAN");
        short[4..6].copy_from_slice(&1u16.to_le_bytes());
        short[6..8].copy_from_slice(&(GBA_W as u16).to_le_bytes());
        short[8..10].copy_from_slice(&(GBA_H as u16).to_le_bytes());
        short[10..12].copy_from_slice(&60u16.to_le_bytes());
        short[12..14].copy_from_slice(&160u16.to_le_bytes());
        assert!(parse_anim(&short).is_err());
    }

    #[test]
    fn rle_decoder_rejects_bad_pixel_counts() {
        let mut out = Vec::new();
        assert!(decode_frame(&[0x80, 0x00, 0x00], &mut out).is_err());
        let mut rle = Vec::new();
        rle_encode_rgb565(&vec![0xabcd; (GBA_W * GBA_H) as usize], &mut rle);
        decode_frame(&rle, &mut out).unwrap();
        assert_eq!(out.len(), (GBA_W * GBA_H) as usize);
        assert!(out.iter().all(|&p| p == 0xabcd));
    }

    #[test]
    fn integer_fit_centres_the_gba_frame() {
        assert_eq!(fit_rect(240, 160, 720, 480), (0, 0, 720, 480));
        assert_eq!(fit_rect(240, 160, 640, 480), (80, 80, 480, 320));
        assert_eq!(fit_rect(240, 160, 720, 720), (0, 120, 720, 480));
        assert_eq!(fit_rect(240, 160, 1280, 720), (160, 40, 960, 640));
        // Smaller than the frame: scale 1, centred as far as it fits.
        assert_eq!(fit_rect(240, 160, 200, 100), (0, 0, 240, 160));
    }

    #[test]
    fn wav_parses_the_baked_format() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&8u32.to_le_bytes());
        wav.extend_from_slice(&[0u8; 8]);
        let parsed = parse_wav(&wav).unwrap();
        assert_eq!(parsed.sample_rate, 48_000);
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.bits, 16);
        assert_eq!(parsed.data_len, 8);
        assert!(parse_wav(b"RIFFxxxxWAVE").is_err());
    }

    #[test]
    fn boot_policy_matches_conf_and_fast_resume_rules() {
        assert!(!should_play("mode=static\n", None));
        assert!(should_play("mode=gba_bios\n", None));
        assert!(!should_play(
            "mode=gba_bios\nfast_resume_only=1\n",
            Some("cart=\nresume_load_default=1\n")
        ));
        assert!(!should_play("mode=gba_bios\nfast_resume_only=1\n", None));
        assert!(!should_play(
            "mode=gba_bios\nfast_resume_only=1\n",
            Some("cart=Mario\nresume_load_default=0\n")
        ));
        assert!(should_play(
            "mode=gba_bios\nfast_resume_only=1\n",
            Some("cart=Mario\nresume_load_default=1\n")
        ));
        assert!(should_play(
            "mode=gba_bios\nfast_resume_only=true\n",
            Some("cart=Mario\n")
        ));
    }

    #[test]
    fn volume_comes_from_fixed_conf_or_the_saved_system_level() {
        assert_eq!(volume_percent("mode=gba_bios\nvolume_mode=fixed\nvolume=35\n", None), 35);
        assert_eq!(
            volume_percent("mode=gba_bios\nvolume_mode=system\n", Some("volume=70\nmuted=0\n")),
            70
        );
        assert_eq!(
            volume_percent("mode=gba_bios\nvolume_mode=system\n", Some("volume=70\nmuted=1\n")),
            0
        );
        assert_eq!(volume_percent("mode=gba_bios\nvolume_mode=system\n", None), 60);
        assert_eq!(volume_percent("volume_mode=fixed\nvolume=200\n", None), 100);
    }
}
