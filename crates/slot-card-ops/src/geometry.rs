//! Headless copy of the pure Canvas/screen-rect geometry used by the Web mask
//! preview (`machine_picture_rect`).  Originally lived in `slot-gfx`, which
//! drags the GL/winit stack, so it is kept local to the shared business lib.

use crate::picture_aspect::ConsoleAspect;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Class {
    Wide,
    Standard,
    Square,
}

impl Class {
    pub fn of_panel(panel: (u32, u32)) -> Option<Class> {
        let (w, h) = panel;
        if w == 0 || h == 0 {
            return None;
        }
        if w == h {
            return Some(Class::Square);
        }
        if w.checked_mul(3)? == h.checked_mul(4)? {
            return Some(Class::Standard);
        }
        if w.checked_mul(2)? == h.checked_mul(3)? {
            return Some(Class::Wide);
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Canvas {
    w: u32,
    h: u32,
    class: Class,
}

impl Canvas {
    pub const WIDE: Canvas = Canvas {
        w: 720,
        h: 480,
        class: Class::Wide,
    };
    pub const STANDARD: Canvas = Canvas {
        w: 640,
        h: 480,
        class: Class::Standard,
    };
    pub const SQUARE: Canvas = Canvas {
        w: 720,
        h: 720,
        class: Class::Square,
    };

    pub const fn new(w: u32, h: u32, class: Class) -> Canvas {
        Canvas { w, h, class }
    }

    pub const fn w(self) -> u32 {
        self.w
    }

    pub const fn h(self) -> u32 {
        self.h
    }

    pub const fn is_legacy_wide(self) -> bool {
        matches!(self.class, Class::Wide) && self.w == 720 && self.h == 480
    }
}

pub fn scale_for(canvas: Canvas, src_w: u32, src_h: u32) -> u32 {
    if src_w == 0 || src_h == 0 {
        return 1;
    }
    (canvas.w() / src_w).min(canvas.h() / src_h).max(1)
}

pub fn fit_scale(canvas: Canvas, src_w: u32, src_h: u32) -> f32 {
    if src_w == 0 || src_h == 0 {
        return 1.0;
    }
    (canvas.w() as f32 / src_w as f32).min(canvas.h() as f32 / src_h as f32)
}

pub fn base_rect(canvas: Canvas, src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    let scale = scale_for(canvas, src_w, src_h) as f32;
    let w = src_w as f32 * scale;
    let h = src_h as f32 * scale;
    (
        (canvas.w() as f32 - w) / 2.0,
        (canvas.h() as f32 - h) / 2.0,
        w,
        h,
    )
}

pub fn base_rect_fit(canvas: Canvas, src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    let scale = fit_scale(canvas, src_w, src_h);
    let w = src_w as f32 * scale;
    let h = src_h as f32 * scale;
    (
        (canvas.w() as f32 - w) / 2.0,
        (canvas.h() as f32 - h) / 2.0,
        w,
        h,
    )
}

pub fn base_rect_aspect(canvas: Canvas, aspect: f32) -> (f32, f32, f32, f32) {
    if aspect <= 0.0 {
        return base_rect_fit(canvas, 1, 1);
    }
    let cw = canvas.w() as f32;
    let ch = canvas.h() as f32;
    let w = cw.min(ch * aspect);
    let h = w / aspect;
    ((cw - w) / 2.0, (ch - h) / 2.0, w, h)
}

const LINE_PX: f32 = 2.0;
const DOT_T: f32 = 0.12;

fn screen_scale_on(canvas: Canvas, t: f32) -> f32 {
    let left = 1.0 - t.clamp(0.0, 1.0);
    1.0 - (1.0 - LINE_PX / canvas.h() as f32) * left * left
}

fn screen_width_on(canvas: Canvas, t: f32) -> f32 {
    let left = 1.0 - (t.clamp(0.0, 1.0) / DOT_T).min(1.0);
    1.0 - (1.0 - LINE_PX / canvas.w() as f32) * left
}

fn screen_rect_from(canvas: Canvas, base_w: f32, base_h: f32, t: f32) -> (f32, f32, f32, f32) {
    let w = base_w * screen_width_on(canvas, t);
    let h = base_h * screen_scale_on(canvas, t);
    (
        (canvas.w() as f32 - w) / 2.0,
        (canvas.h() as f32 - h) / 2.0,
        w,
        h,
    )
}

pub fn screen_rect_integer(
    canvas: Canvas,
    src_w: u32,
    src_h: u32,
    t: f32,
) -> (f32, f32, f32, f32) {
    let (_, _, base_w, base_h) = base_rect(canvas, src_w, src_h);
    screen_rect_from(canvas, base_w, base_h, t)
}

pub fn screen_rect_fit(
    canvas: Canvas,
    src_w: u32,
    src_h: u32,
    t: f32,
) -> (f32, f32, f32, f32) {
    let (_, _, base_w, base_h) = base_rect_fit(canvas, src_w, src_h);
    screen_rect_from(canvas, base_w, base_h, t)
}

pub fn screen_rect_aspect(canvas: Canvas, aspect: f32, t: f32) -> (f32, f32, f32, f32) {
    let (_, _, base_w, base_h) = base_rect_aspect(canvas, aspect);
    screen_rect_from(canvas, base_w, base_h, t)
}

pub fn arcade_game_rect_for(canvas_w: f32, canvas_h: f32) -> [f32; 4] {
    let w = canvas_w.min(canvas_h * 4.0 / 3.0);
    let h = w * 3.0 / 4.0;
    [
        ((canvas_w - w) / 2.0).round(),
        ((canvas_h - h) / 2.0).round(),
        w,
        h,
    ]
}

/// Pure copy of `App::machine_picture_rect` for the Web mask preview.
pub fn machine_picture_rect(
    canvas: Canvas,
    platform: Platform,
    aspect: ConsoleAspect,
) -> (f32, f32, f32, f32) {
    if matches!(platform, Platform::Arcade | Platform::Neogeo | Platform::Ons) {
        let r = arcade_game_rect_for(canvas.w() as f32, canvas.h() as f32);
        let top = canvas.h() as f32 - (r[1] + r[3]);
        return (r[0], top, r[2], r[3]);
    }
    let stretch = true;
    let legacy = canvas.is_legacy_wide();
    let fit = match platform {
        Platform::Arcade | Platform::Neogeo | Platform::Ons => true,
        Platform::Fc | Platform::Sfc | Platform::Md => stretch,
        Platform::Gba => !legacy && stretch,
        Platform::Gb | Platform::Gbc => stretch,
    };
    let (fw, fh) = platform.frame();
    let (pw, ph) = platform.picture();
    let from_picture = stretch && matches!(platform, Platform::Gb | Platform::Gbc);
    let (fit_w, fit_h) = if from_picture { (pw, ph) } else { (fw, fh) };
    let wanted = if !legacy && stretch && matches!(platform, Platform::Fc | Platform::Sfc | Platform::Md) {
        aspect.aspect()
    } else {
        None
    };
    let (x, y, w, h) = if !fit {
        screen_rect_integer(canvas, fw, fh, 1.0)
    } else if let Some(wanted) = wanted {
        screen_rect_aspect(canvas, wanted, 1.0)
    } else {
        screen_rect_fit(canvas, fit_w, fit_h, 1.0)
    };
    let top = canvas.h() as f32 - (y + h);
    (x, top, w, h)
}

// ------------------------------------------------------------ cart geometry
// Headless copies of `slot_ui::{front_size,label_size,fit_front}` (measured
// tables from slot-ui's reference art shapes; no image/font/UI dependency).

use slot_store::{Cart, CartModel, Platform};

pub fn front_size(platform: Platform, model: CartModel) -> (u32, u32) {
    let _ = model;
    match platform {
        Platform::Gba => (360, 202),
        Platform::Gb | Platform::Gbc => (240, 276),
        Platform::Fc => (360, 299),
        Platform::Sfc => (360, 252),
        Platform::Md | Platform::Arcade | Platform::Neogeo => (360, 244),
        Platform::Ons => (240, 300),
    }
}

pub fn label_size(cart: &Cart) -> (u32, u32) {
    let model = cart.model;
    let size = match (cart.platform, model) {
        (Platform::Gba, CartModel::Slot66 | CartModel::Slot66Nes | CartModel::Slot66Snes) => {
            (252, 122)
        }
        (Platform::Gba, _) => (246, 129),
        (Platform::Gb, CartModel::Slot66 | CartModel::Slot66Nes | CartModel::Slot66Snes) => {
            (180, 159)
        }
        (Platform::Gb, _) => (186, 166),
        (Platform::Gbc, CartModel::Slot66 | CartModel::Slot66Nes | CartModel::Slot66Snes) => {
            (172, 155)
        }
        (Platform::Gbc, _) => (186, 166),
        (Platform::Fc, CartModel::Nes) => (121, 200),
        (Platform::Fc, CartModel::Slot66) => (304, 141),
        (Platform::Fc, CartModel::Slot66Nes) => (121, 201),
        (Platform::Fc, CartModel::Slot66Snes) => (304, 141),
        (Platform::Fc, CartModel::Famicom) => (296, 202),
        (Platform::Sfc, CartModel::Slot66Snes) => (214, 97),
        (Platform::Sfc, CartModel::Slot66 | CartModel::Slot66Nes) => (304, 101),
        (Platform::Sfc, _) => (305, 106),
        (Platform::Md | Platform::Arcade | Platform::Neogeo, CartModel::Slot66 | CartModel::Slot66Nes | CartModel::Slot66Snes) => (254, 207),
        (Platform::Md | Platform::Arcade | Platform::Neogeo, _) => (256, 206),
        (Platform::Ons, _) => (112, 168),
    };
    size
}

pub fn fit_front(bytes: &[u8], platform: Platform, model: CartModel) -> Option<(Vec<u8>, u32, u32)> {
    let (src, sw, sh) = crate::image::decode_bytes(bytes)?;
    if sw == 0 || sh == 0 {
        return None;
    }
    let (w, h) = front_size(platform, model);
    Some((crate::image::contain_rgba(&src, sw, sh, w, h), w, h))
}
