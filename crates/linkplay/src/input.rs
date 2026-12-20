//! Player input types shared by LinkPlay.
//!
//! [`ButtonMask`] is the 16-bit joypad mask carried on the wire (bits 0–11
//! defined, 12–15 reserved). It used to live in the frontend's emulator
//! wrapper; it lives here now so room and lockstep code can speak it without
//! depending on the wrapper. The frontend re-exports it under its old name.
//!
//! The mask-typed encode/decode helpers are thin adapters over the raw `u16`
//! protocol codec in [`crate::proto::v1`].

use crate::proto::v1::{self, PACKET, PADS_LEN};

/// 16-bit joypad state. Bit positions are part of the wire contract (§7.3).
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub struct ButtonMask(pub u16);

impl ButtonMask {
    pub const B: u16 = 1 << 0;
    pub const Y: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const UP: u16 = 1 << 4;
    pub const DOWN: u16 = 1 << 5;
    pub const LEFT: u16 = 1 << 6;
    pub const RIGHT: u16 = 1 << 7;
    pub const A: u16 = 1 << 8;
    pub const X: u16 = 1 << 9;
    pub const L: u16 = 1 << 10;
    pub const R: u16 = 1 << 11;
    pub const L2: u16 = 1 << 12;
    pub const R2: u16 = 1 << 13;

    pub fn without_turbo(self) -> ButtonMask {
        ButtonMask(self.0 & !(Self::X | Self::Y))
    }

    pub fn turbo(self, frame: u32) -> ButtonMask {
        let mut mask = self.0 & !(Self::X | Self::Y);
        if (frame / 3).is_multiple_of(2) {
            if self.0 & Self::X != 0 {
                mask |= Self::A;
            }
            if self.0 & Self::Y != 0 {
                mask |= Self::B;
            }
        }
        ButtonMask(mask)
    }
}

/// Encode one lockstep `MASK` frame from a typed mask.
pub fn encode_mask(frame: u64, mask: ButtonMask) -> [u8; PACKET] {
    v1::encode(frame, mask.0)
}

/// Decode one lockstep `MASK` frame into a typed mask.
pub fn decode_mask(buf: &[u8]) -> Option<(u64, ButtonMask)> {
    v1::decode(buf).map(|(frame, mask)| (frame, ButtonMask(mask)))
}

/// Encode the host's four-pad `PADS` frame from typed masks.
pub fn pads_packet(frame: u64, pads: [ButtonMask; 4]) -> [u8; PADS_LEN] {
    v1::pads_packet(frame, pads.map(|pad| pad.0))
}

/// Decode a `PADS` frame into four typed masks.
pub fn decode_pads(buf: &[u8]) -> Option<(u64, [ButtonMask; 4])> {
    v1::decode_pads(buf).map(|(frame, pads)| (frame, pads.map(ButtonMask)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turbo_alternates_x_to_a_and_y_to_b_every_three_frames() {
        let mask = ButtonMask(ButtonMask::X | ButtonMask::Y | ButtonMask::START);
        // frame/3 even (0..2) → A and B pulses on, X/Y stripped.
        let on = mask.turbo(0);
        assert_eq!(on.0, ButtonMask::A | ButtonMask::B | ButtonMask::START);
        // frame/3 odd (3..5) → only the base buttons remain.
        let off = mask.turbo(3);
        assert_eq!(off.0, ButtonMask::START);
        assert_eq!(mask.without_turbo().0, ButtonMask::START);
        assert_eq!(mask.turbo(5).0, ButtonMask::START);
        assert_eq!(mask.turbo(6).0, on.0);
    }

    #[test]
    fn mask_helpers_round_trip_through_the_raw_wire_codec() {
        let mask = ButtonMask(ButtonMask::A | ButtonMask::START);
        let bytes = encode_mask(7, mask);
        assert_eq!(bytes, v1::encode(7, mask.0));
        assert_eq!(decode_mask(&bytes), Some((7, mask)));
        let pads = [
            mask,
            ButtonMask(ButtonMask::B),
            ButtonMask::default(),
            ButtonMask(ButtonMask::L),
        ];
        let packed = pads_packet(9, pads);
        assert_eq!(packed, v1::pads_packet(9, pads.map(|p| p.0)));
        assert_eq!(decode_pads(&packed), Some((9, pads)));
    }
}
