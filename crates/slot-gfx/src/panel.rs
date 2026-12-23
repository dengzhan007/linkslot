//! The parts of the framebuffer surface that are not the framebuffer.
//!
//! The panel's size and mode are read from text the kernel writes, and an
//! EGL refusal is turned into an error message. None of that needs a Linux
//! framebuffer to exist, so it lives here and is compiled on every platform:
//! the parsing is worth testing wherever the tests run.

use crate::surface::GfxError;

const EGL_SUCCESS: i32 = 0x3000;

/// The panel size from `/sys/class/graphics/fb0/virtual_size`, which reads
/// `width,height`.
pub fn panel_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(',')?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// The panel mode from `/sys/class/graphics/fb0/mode`, which reads
/// `U:720x480p-59`.
pub fn panel_mode(text: &str) -> Option<(u32, u32)> {
    let body = text.lines().next()?.rsplit(':').next()?;
    let (w, rest) = body.split_once('x')?;
    let h: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let (w, h) = (w.trim().parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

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
