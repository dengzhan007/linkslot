//! Versioned little-endian `LSMV` stream protocol shared by the media helper
//! and the lightweight client in `slot`.
//!
//! Header layout (28 bytes):
//! magic[4] = b"LSMV", version u16, kind u8, flags u8, seq u32, pts_ms u32,
//! duration_ms u32, width u16, height u16, payload_len u32.

pub const MAGIC: [u8; 4] = *b"LSMV";
pub const VERSION: u16 = 1;
pub const HEADER_LEN: usize = 28;
pub const MAX_PAYLOAD: u32 = 640 * 360 * 4;

pub const KIND_FRAME: u8 = 1;
pub const KIND_DONE: u8 = 2;
pub const KIND_ERROR: u8 = 3;
pub const KIND_PROBE_INFO: u8 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: u16,
    pub kind: u8,
    pub flags: u8,
    pub seq: u32,
    pub pts_ms: u32,
    pub duration_ms: u32,
    pub width: u16,
    pub height: u16,
    pub payload_len: u32,
}

impl Header {
    pub fn new(kind: u8, seq: u32, pts_ms: u32, duration_ms: u32, width: u16, height: u16, payload_len: u32) -> Self {
        Self { version: VERSION, kind, flags: 0, seq, pts_ms, duration_ms, width, height, payload_len }
    }

    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0..4].copy_from_slice(&MAGIC);
        out[4..6].copy_from_slice(&self.version.to_le_bytes());
        out[6] = self.kind;
        out[7] = self.flags;
        out[8..12].copy_from_slice(&self.seq.to_le_bytes());
        out[12..16].copy_from_slice(&self.pts_ms.to_le_bytes());
        out[16..20].copy_from_slice(&self.duration_ms.to_le_bytes());
        out[20..22].copy_from_slice(&self.width.to_le_bytes());
        out[22..24].copy_from_slice(&self.height.to_le_bytes());
        out[24..28].copy_from_slice(&self.payload_len.to_le_bytes());
        out
    }

    pub fn parse(bytes: &[u8; HEADER_LEN]) -> Result<Self, String> {
        if bytes[0..4] != MAGIC {
            return Err("bad LSMV magic".into());
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != VERSION {
            return Err(format!("unsupported LSMV version {version}"));
        }
        let flags = bytes[7];
        if flags != 0 {
            return Err(format!("unsupported LSMV flags 0x{flags:02x}"));
        }
        let payload_len = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
        if payload_len > MAX_PAYLOAD {
            return Err(format!("LSMV payload {payload_len} exceeds limit {MAX_PAYLOAD}"));
        }
        let header = Header {
            version,
            kind: bytes[6],
            flags,
            seq: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            pts_ms: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            duration_ms: u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            width: u16::from_le_bytes([bytes[20], bytes[21]]),
            height: u16::from_le_bytes([bytes[22], bytes[23]]),
            payload_len,
        };
        Ok(header)
    }

    pub fn frame_bytes(&self) -> Result<usize, String> {
        if self.kind != KIND_FRAME && self.kind != KIND_PCM {
            return Ok(0);
        }
        let pixels = usize::from(self.width) * usize::from(self.height);
        if self.kind == KIND_FRAME {
            let expected = pixels.checked_mul(4).ok_or_else(|| "frame size overflow".to_string())?;
            if expected != self.payload_len as usize {
                return Err(format!(
                    "frame payload {} does not match {}x{} RGBA ({expected})",
                    self.payload_len, self.width, self.height
                ));
            }
            return Ok(expected);
        }
        Ok(self.payload_len as usize)
    }
}

/// Message kind for interleaved PCM i16 LE frames (used by the BGM helper).
pub const KIND_PCM: u8 = 5;
/// Message kind for a custom switch-SFX decode result (mono 48 kHz i16 LE).
pub const KIND_SFX_PCM: u8 = 6;

pub fn encode_message(header: &Header, payload: &[u8]) -> Result<Vec<u8>, String> {
    if payload.len() > MAX_PAYLOAD as usize {
        return Err(format!("payload {} exceeds limit {MAX_PAYLOAD}", payload.len()));
    }
    if payload.len() as u32 != header.payload_len {
        return Err("payload length mismatch".into());
    }
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&header.encode());
    out.extend_from_slice(payload);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trips_and_rejects_bad_magic_version_flags_and_length() {
        let header = Header::new(KIND_FRAME, 7, 123, 66, 16, 8, 16 * 8 * 4);
        let encoded = header.encode();
        assert_eq!(Header::parse(&encoded).unwrap(), header);

        let mut bad_magic = encoded;
        bad_magic[0] = b'X';
        assert!(Header::parse(&bad_magic).unwrap_err().contains("magic"));

        let mut bad_version = encoded;
        bad_version[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert!(Header::parse(&bad_version).unwrap_err().contains("version"));

        let mut bad_flags = encoded;
        bad_flags[7] = 1;
        assert!(Header::parse(&bad_flags).unwrap_err().contains("flags"));

        let mut huge = encoded;
        huge[24..28].copy_from_slice(&(MAX_PAYLOAD + 1).to_le_bytes());
        assert!(Header::parse(&huge).unwrap_err().contains("exceeds limit"));

        let mut wrong_frame = encoded;
        wrong_frame[20..22].copy_from_slice(&8u16.to_le_bytes());
        let parsed = Header::parse(&wrong_frame).unwrap();
        assert!(parsed.frame_bytes().unwrap_err().contains("does not match"));
    }

    #[test]
    fn message_encoding_checks_payload_bounds() {
        let header = Header::new(KIND_ERROR, 1, 0, 0, 0, 0, 3);
        let encoded = encode_message(&header, b"bad").unwrap();
        assert_eq!(encoded.len(), HEADER_LEN + 3);
        assert!(encode_message(&header, b"longer").is_err());
    }
}
