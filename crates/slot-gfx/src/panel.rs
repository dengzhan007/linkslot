//! Pure display parsing and EGL error helpers for the DRM/KMS surface.
use crate::surface::GfxError;

const EGL_SUCCESS: i32 = 0x3000;


/// An EGL call that refused. EGL says `EGL_SUCCESS` when it refused without
/// flagging a reason, which is worth saying plainly rather than printing as
/// an error code.
pub fn egl_error(what: &str, code: i32) -> GfxError {
    match code {
        EGL_SUCCESS => GfxError::Context(format!("{what}: refused, egl flagged nothing")),
        _ => GfxError::Context(format!("{what}: egl error 0x{code:x}")),
    }
}

/// The panel size from PaperPlane's `pp_screen=WxH` kernel word.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn panel_from_cmdline(text: &str) -> Option<(u32, u32)> {
    for word in text.split_whitespace() {
        let Some(value) = word.strip_prefix("pp_screen=") else {
            continue;
        };
        let (w, h) = value.split_once('x')?;
        let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    None
}

/// Index of the lowest set bit; `None` for an empty mask.  DRM's
/// `possible_crtcs` bitmask uses the same convention.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn lowest_bit(mask: u32) -> Option<usize> {
    (mask != 0).then(|| mask.trailing_zeros() as usize)
}

#[cfg(test)]
mod kms_tests {
    use super::*;

    #[test]
    fn pp_screen_word_gives_the_panel_size() {
        assert_eq!(
            panel_from_cmdline("root=/dev/mmcblk0p2 ro quiet pp_screen=720x480 frontend=linkslot"),
            Some((720, 480))
        );
        assert_eq!(panel_from_cmdline("pp_screen=640x480"), Some((640, 480)));
        assert_eq!(panel_from_cmdline("pp_screen=720x720"), Some((720, 720)));
        assert_eq!(panel_from_cmdline("pp_screen=0x480"), None);
        assert_eq!(panel_from_cmdline("pp_screen=bogus"), None);
        assert_eq!(panel_from_cmdline("frontend=linkslot"), None);
        assert_eq!(panel_from_cmdline(""), None);
    }

    #[test]
    fn lowest_crtc_bit_matches_the_mask() {
        assert_eq!(lowest_bit(0), None);
        assert_eq!(lowest_bit(1), Some(0));
        assert_eq!(lowest_bit(0b1000), Some(3));
        assert_eq!(lowest_bit(0b1010), Some(1));
    }
}
