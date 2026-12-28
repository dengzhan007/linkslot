use crate::canvas::{out_h, out_w};
use slot_i18n::Language;

use std::path::Path;

use slot_gfx::{Draw, TexId};

use crate::art;
use crate::collection_style;
use crate::plate::UndoFace;
use crate::slot_chrome::slot_plate_mask;
use crate::switch_style as sw;
use crate::text;

const SCRIM: f32 = 0.55;
const WALLPAPER_SCRIM: f32 = 0.66;

/// Background identity of the currently selected cartridge rack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionKind {
    Recents,
    Favorites,
    Gba,
    Gb,
    Gbc,
    /// Famicom / NES. Appended last, like every variant before it: `index` is a
    /// slot in the app's cached overlay textures, so a row inserted in the
    /// middle would repaint the wrong shelf.
    Fc,
    /// Super Famicom / SNES, appended for the same reason.
    Sfc,
    /// Mega Drive / Genesis, appended for the same reason.
    Md,
    /// 街机，追加在最后。Phase 1 只做宿主与激活门，柜子这一层画面还没有，
    /// 但阴影 / 色板按 `index` 缓存在 app 里，所以只能往后追加。
    Arcade,
    /// NeoGeo。
    Neogeo,
    /// ONS 视觉小说，书形卡带书架。追加在最后以保持缓存下标稳定。
    Ons,
    /// 应用卡带（`linkSlot/apps/<id>/` 的第三方应用）。已装 ≥ 1 个应用时
    /// 货架才出现该架；下标 11，仅供缓存槽位，不是 `Platform` 变体。
    Apps,
}

impl CollectionKind {
    pub const ALL: [CollectionKind; 12] = [
        Self::Recents,
        Self::Favorites,
        Self::Gba,
        Self::Gb,
        Self::Gbc,
        Self::Fc,
        Self::Sfc,
        Self::Md,
        Self::Arcade,
        Self::Neogeo,
        Self::Ons,
        Self::Apps,
    ];

    /// Stable slot used by the app's cached overlay textures.
    pub fn index(self) -> usize {
        match self {
            Self::Recents => 0,
            Self::Favorites => 1,
            Self::Gba => 2,
            Self::Gb => 3,
            Self::Gbc => 4,
            Self::Fc => 5,
            Self::Sfc => 6,
            Self::Md => 7,
            Self::Arcade => 8,
            Self::Neogeo => 9,
            Self::Ons => 10,
            Self::Apps => 11,
        }
    }

    fn tint_alpha(self) -> f32 {
        match self {
            Self::Recents => 0.055,
            Self::Favorites => 0.075,
            Self::Gba => 0.080,
            Self::Gb => 0.060,
            Self::Gbc => 0.065,
            Self::Fc => 0.070,
            Self::Sfc => 0.068,
            Self::Md => 0.070,
            // 街机 / NeoGeo 沿用 Md 的强度：Phase 1 没有柜子画面，先保证
            // 这两台机种被选中时地面不会突变。
            Self::Arcade | Self::Neogeo | Self::Ons => 0.070,
            Self::Apps => 0.072,
        }
    }

    /// What the nameplate inside the slot says. Machine racks use the
    /// machine's own wordmark, exactly as the upstream card art does; the two
    /// extra racks keep their Chinese names because they are not machines.
    pub fn plate_name(self, lang: Language) -> &'static str {
        match self {
            Self::Recents => match lang {
                Language::ZhCn => "最近游玩",
                Language::EnUs => "RECENTS",
            },
            Self::Favorites => match lang {
                Language::ZhCn => "收藏",
                Language::EnUs => "FAVORITES",
            },
            Self::Gba => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.platform.gba"),
                Language::EnUs => "GAME BOY ADVANCE",
            },
            Self::Gb => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.platform.gb"),
                Language::EnUs => "GAME BOY",
            },
            Self::Gbc => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.platform.gbc"),
                Language::EnUs => "GAME BOY COLOR",
            },
            Self::Fc => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.platform.fc"),
                Language::EnUs => "FAMILY COMPUTER",
            },
            Self::Sfc => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.platform.sfc"),
                Language::EnUs => "SUPER FAMICOM",
            },
            Self::Md => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.platform.md"),
                Language::EnUs => "MEGA DRIVE",
            },
            // TODO(phase 4): 街机与 NeoGeo 的铭牌要做成柜子上的灯箱字，
            // 中英两套文案随柜子一起定；现在两种语言先共用同一块英文牌。
            Self::Arcade => "ARCADE",
            Self::Neogeo => "NEOGEO",
            Self::Ons => "ONS",
            Self::Apps => match lang {
                Language::ZhCn => slot_i18n::t(lang, "device.app.shelf.apps"),
                Language::EnUs => "APPS",
            },
        }
    }

    /// The short mark etched into the slot floor.  Machine racks use the
    /// wordmark's short form; the two non-machine racks keep their Chinese
    /// label because that is what the rack is called.
    pub fn plate_code(self, lang: Language) -> &'static str {
        match self {
            Self::Recents => match lang {
                Language::ZhCn => "最近游玩",
                Language::EnUs => "RECENTS",
            },
            Self::Favorites => match lang {
                Language::ZhCn => "收藏",
                Language::EnUs => "FAVORITES",
            },
            Self::Gba => "GBA",
            Self::Gb => "GB",
            Self::Gbc => "GBC",
            Self::Fc => "FC",
            Self::Sfc => "SFC",
            Self::Md => "MD",
            Self::Arcade => "ARCADE",
            Self::Neogeo => "NEOGEO",
            Self::Ons => "ONS",
            Self::Apps => match lang {
                Language::ZhCn => "应用",
                Language::EnUs => "APPS",
            },
        }
    }

    /// The card's optional nameplate for this rack, following upstream's
    /// `System/linkSlot/assets/carts/slot_back_<machine>.png` convention.
    pub fn slot_back_file(self) -> &'static str {
        match self {
            Self::Recents => "slot_back_recents.png",
            Self::Favorites => "slot_back_favorites.png",
            Self::Gba => "slot_back_gba.png",
            Self::Gb => "slot_back_gb.png",
            Self::Gbc => "slot_back_gbc.png",
            Self::Fc => "slot_back_fc.png",
            Self::Sfc => "slot_back_sfc.png",
            Self::Md => "slot_back_md.png",
            // 卡上暂时没有这两张牌：加载器会回退到程序绘制的铭牌，这比借用
            // 一台任天堂机器的字标要诚实。
            // TODO(phase 4): 画 slot_back_arcade.png / slot_back_neogeo.png。
            Self::Arcade => "slot_back_arcade.png",
            Self::Neogeo => "slot_back_neogeo.png",
            Self::Ons => "slot_back_ons.png",
            Self::Apps => "slot_back_apps.png",
        }
    }
}

pub fn wallpaper_face(path: &Path) -> Option<Vec<u8>> {
    art::cover(path, out_w(), out_h())
}

pub fn bezel_face(path: &Path, w: u32, h: u32) -> Option<Vec<u8>> {
    art::cover(path, w, h)
}

/// The neutral, Nintendo-Switch-like shelf ground used when the card has no
/// wallpaper.  It is rasterised once at boot; the per-collection colour is
/// added as cheap translucent draw-list rectangles afterwards.
pub fn shelf_backdrop_face() -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (out_w() * out_h() * 4) as usize],
        w: out_w(),
        h: out_h(),
    };
    let top = [0x2a, 0x2a, 0x31];
    let bottom = [0x12, 0x12, 0x16];
    for y in 0..out_h() {
        let t = y as f32 / (out_h().saturating_sub(1).max(1)) as f32;
        let colour = [
            lerp(top[0], bottom[0], t),
            lerp(top[1], bottom[1], t),
            lerp(top[2], bottom[2], t),
            0xff,
        ];
        for x in 0..out_w() {
            let at = ((y * out_w() + x) * 4) as usize;
            face.rgba[at..at + 4].copy_from_slice(&colour);
        }
    }

    // A quiet red edge and a bottom vignette keep the Switch accent without
    // painting the whole screen red.
    for y in 0..out_h() {
        let t = (y as f32 / out_h() as f32).powf(3.0);
        let alpha = (46.0 * t).round() as u8;
        for x in 0..out_w() {
            let at = ((y * out_w() + x) * 4) as usize;
            face.rgba[at] = face.rgba[at].saturating_sub(alpha / 2);
            face.rgba[at + 1] = face.rgba[at + 1].saturating_sub(alpha / 2);
            face.rgba[at + 2] = face.rgba[at + 2].saturating_sub(alpha / 2);
        }
    }
    face
}

fn lerp(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)).round() as u8
}

/// The built-in cabinet scene: a panelled wall above a warm shelf board.
///
/// It is compiled into the binary instead of shipping as a card-side file, so
/// an incremental update that only replaces `bin/linkslot` cannot lose it.
const CABINET_WALLPAPER: &[u8] = include_bytes!("../assets/cabinet_wallpaper.png");

/// First row of the shelf board in [`CABINET_WALLPAPER`] (a 720×480 frame).
const CABINET_BOARD_TOP: f32 = 358.0;

/// The board edge sits this far below the cartridge foot line on the baseline.
/// The foot line comes from [`crate::shelf::cart_line`] — *not* from
/// `chrome().cart_foot`, which the square canvas overrides (it centres the row
/// between the title and the slot band).  Keeping the gap rather than a fixed
/// fraction of the height is what makes the cartridges read as standing on the
/// board on every canvas.
const CABINET_BOARD_GAP: f32 = 17.0;

/// Rasterise the built-in cabinet wallpaper for the current canvas.
///
/// The picture is remapped band by band instead of cover-cropped: the anchor
/// lines move differently per class (341 px foot line on 640×480 and 720×480,
/// 560 on the square canvas), and a plain `cover()` would leave the board edge
/// 40 px away from the cartridges on a square panel and further still on 4:3
/// panels taller than 480.
///
/// - the width is scaled to fill the canvas, so the 90 px wall grid keeps its
///   proportions and nothing is cropped;
/// - the wall band `0..CABINET_BOARD_TOP` is stretched onto `0..board_top`;
/// - the board band `CABINET_BOARD_TOP..src_h` is stretched onto `board_top..h`.
///
/// On 720×480 both bands map 1:1, so the shipped frame comes out pixel for
/// pixel unchanged.
pub fn cabinet_wallpaper_face() -> UndoFace {
    let (w, h) = (out_w(), out_h());
    let Some((src, sw, sh)) = art::decode_bytes(CABINET_WALLPAPER) else {
        // Compiled-in art cannot be corrupt; still, never panic on the boot path.
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            rgba.extend_from_slice(&[0x1b, 0x1b, 0x1e, 0xff]);
        }
        return UndoFace { rgba, w, h };
    };
    let (sw_f, sh_f) = (sw as f32, sh as f32);
    let h_f = h as f32;
    let foot = crate::shelf::cart_line(crate::cart::CART_H as f32);
    let board_top = (foot + CABINET_BOARD_GAP).clamp(1.0, (h_f - 1.0).max(1.0));
    // Target row back onto the source frame, hinged at the board edge.
    let source_y = |y: f32| {
        if y <= board_top {
            y * CABINET_BOARD_TOP / board_top
        } else {
            CABINET_BOARD_TOP + (y - board_top) * (sh_f - CABINET_BOARD_TOP) / (h_f - board_top)
        }
    };
    let x_scale = w as f32 / sw_f;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let y0 = source_y(y as f32);
        let y1 = source_y((y + 1) as f32).max(y0 + 0.001);
        for x in 0..w {
            let x0 = x as f32 / x_scale;
            let x1 = (x + 1) as f32 / x_scale;
            let px = art::box_average(&src, sw, sh, x0, y0, x1, y1);
            let at = ((y * w + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&px);
        }
    }
    UndoFace { rgba, w, h }
}

/// The gold star's diameter as a fraction of the badge face side.  The shelf
/// uses this to anchor the visible star (not its transparent rim padding) to
/// the cartridge label's corner.
pub const FAVORITE_STAR_INK_RATIO: f32 = 0.8;

/// One gold star used as the “favorited” badge on the selected cartridge.
/// Drawn at 4× and box-filtered down: a 1 px warm-dark rim plus a soft shadow
/// keeps the gold readable on both light and dark covers.
pub fn favorite_star_face() -> UndoFace {
    const SCALE: u32 = 4;
    let side = 40 * SCALE;
    let mut big = UndoFace {
        rgba: vec![0u8; (side * side * 4) as usize],
        w: side,
        h: side,
    };
    let c = (side / 2) as f32;
    // Shadow toward the lower right; the rim covers the upper-left half.
    for (offset, radius, alpha) in [(6.0, 71.0, 26), (4.0, 69.0, 40), (2.0, 67.0, 55)] {
        star(&mut big, c + offset, c + offset, radius, radius * 0.425, [0, 0, 0], alpha);
    }
    star(&mut big, c, c, 68.0, 68.0 * 0.425, [0x4a, 0x31, 0x0c], 215);
    star(&mut big, c, c, 64.0, 64.0 * 0.425, [0xff, 0xe2, 0x8a], 255);
    downsample(&big, SCALE)
}

/// Box-filter a supersampled face back to 8-bit RGBA.  Colour is weighted by
/// coverage so transparent pixels do not darken the antialiased edges.
fn downsample(face: &UndoFace, factor: u32) -> UndoFace {
    let w = face.w / factor;
    let h = face.h / factor;
    let mut out = UndoFace {
        rgba: vec![0u8; (w * h * 4) as usize],
        w,
        h,
    };
    let n = factor * factor;
    for y in 0..h {
        for x in 0..w {
            let mut alpha = 0u32;
            let mut colour = [0u32; 3];
            for sy in 0..factor {
                for sx in 0..factor {
                    let at = (((y * factor + sy) * face.w + x * factor + sx) * 4) as usize;
                    let a = face.rgba[at + 3] as u32;
                    alpha += a;
                    for c in 0..3 {
                        colour[c] += face.rgba[at + c] as u32 * a;
                    }
                }
            }
            let dst = ((y * w + x) * 4) as usize;
            if alpha > 0 {
                for c in 0..3 {
                    out.rgba[dst + c] = (colour[c] / alpha) as u8;
                }
            }
            out.rgba[dst + 3] = (alpha / n) as u8;
        }
    }
    out
}

/// Sparse, low-contrast stars for the Favorites rack.  The texture is uploaded
/// once and laid over the tinted ground only when Favorites is selected.
pub fn favorite_stars_face() -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (out_w() * out_h() * 4) as usize],
        w: out_w(),
        h: out_h(),
    };
    const STAR_COLOUR: [u8; 3] = [0xff, 0xe2, 0x8a];
    let stars = [
        (70.0, 105.0, 13.0),
        (180.0, 292.0, 8.0),
        (292.0, 78.0, 9.0),
        (546.0, 112.0, 11.0),
        (646.0, 265.0, 8.0),
        (594.0, 382.0, 10.0),
        (82.0, 390.0, 10.0),
        (392.0, 414.0, 7.0),
    ];
    for (cx, cy, radius) in stars {
        star(&mut face, cx, cy, radius, radius * 0.43, STAR_COLOUR, 78);
    }
    face
}

/// The per-collection motif layer.  It is rasterised once, kept transparent in
/// the centre so cartridge labels stay clear, and composited over the dark
/// shelf ground.  Favorites keeps the original stars; the other collections
/// use one shared visual language with a different geometric motif.
pub fn collection_overlay_face(kind: CollectionKind) -> UndoFace {
    if kind == CollectionKind::Favorites {
        return favorite_stars_face();
    }
    let mut face = UndoFace {
        rgba: vec![0u8; (out_w() * out_h() * 4) as usize],
        w: out_w(),
        h: out_h(),
    };
    let style = match kind {
        CollectionKind::Recents => collection_style::recents(),
        CollectionKind::Favorites => collection_style::favorites(),
        CollectionKind::Gba => collection_style::platform(slot_store::Platform::Gba),
        CollectionKind::Gb => collection_style::platform(slot_store::Platform::Gb),
        CollectionKind::Gbc => collection_style::platform(slot_store::Platform::Gbc),
        CollectionKind::Fc => collection_style::platform(slot_store::Platform::Fc),
        CollectionKind::Sfc => collection_style::platform(slot_store::Platform::Sfc),
        CollectionKind::Md => collection_style::platform(slot_store::Platform::Md),
        // TODO(phase 4): 街机要的是"投币厅"的斜向灯带、NeoGeo 是斜条纹，
        // 现在先各自用已登记的色相位画共享几何。
        CollectionKind::Arcade => collection_style::platform(slot_store::Platform::Arcade),
        CollectionKind::Neogeo => collection_style::platform(slot_store::Platform::Neogeo),
        CollectionKind::Ons => collection_style::platform(slot_store::Platform::Ons),
        CollectionKind::Apps => collection_style::apps(),
    };
    let base = style.base;
    let ink = style.on_dark;
    let tint = |alpha: u8| [base[0], base[1], base[2], alpha];
    let node = |alpha: u8| [ink[0], ink[1], ink[2], alpha];

    // One shared, very quiet Switch-like light band so the five collections
    // read as a family even when their motifs differ.
    polygon(
        &mut face,
        &[(-80.0, 140.0), (130.0, -20.0), (220.0, -20.0), (20.0, 210.0)],
        [255, 255, 255, 8],
    );

    match kind {
        CollectionKind::Gba => {
            for (x0, y0) in [(-45.0, 54.0), (510.0, 370.0)] {
                for offset in [0.0, 30.0, 60.0] {
                    polygon(
                        &mut face,
                        &[
                            (x0 + offset, y0),
                            (x0 + offset + 190.0, y0 - 54.0),
                            (x0 + offset + 230.0, y0 - 54.0),
                            (x0 + offset + 40.0, y0),
                        ],
                        tint(48),
                    );
                }
            }
            for (cx, cy) in [(102.0, 110.0), (614.0, 100.0), (650.0, 390.0), (134.0, 404.0)] {
                polygon(
                    &mut face,
                    &[(cx, cy - 14.0), (cx + 14.0, cy), (cx, cy + 14.0), (cx - 14.0, cy)],
                    node(90),
                );
            }
        }
        CollectionKind::Gb => {
            for (gx, gy) in [(38.0, 76.0), (520.0, 66.0), (566.0, 330.0), (64.0, 344.0)] {
                for i in 0..5 {
                    for j in 0..5 {
                        if (i + j) % 3 == 0 {
                            fill_rgba(
                                &mut face,
                                gx + i as f32 * 17.0,
                                gy + j as f32 * 17.0,
                                11.0,
                                11.0,
                                tint(58),
                            );
                        }
                    }
                }
            }
            for i in 0..6 {
                for j in 0..5 {
                    fill_rgba(
                        &mut face,
                        470.0 + i as f32 * 20.0,
                        170.0 + j as f32 * 20.0,
                        11.0,
                        11.0,
                        tint(18),
                    );
                }
            }
        }
        CollectionKind::Gbc => {
            for (cx, cy, r) in [(600.0, 90.0, 92.0), (115.0, 390.0, 78.0)] {
                ring(&mut face, cx, cy, r, 3.0, tint(58));
                ring(
                    &mut face,
                    cx,
                    cy,
                    r - 24.0,
                    3.0,
                    [0x00, 0xc8, 0xff, 38],
                );
                ring(
                    &mut face,
                    cx,
                    cy,
                    r - 48.0,
                    3.0,
                    [0xff, 0x78, 0xc8, 34],
                );
            }
            for (cx, cy) in [(100.0, 90.0), (520.0, 390.0)] {
                circle(&mut face, cx, cy, 5.0, node(90));
            }
        }
        CollectionKind::Recents => {
            for (cx, cy, r) in [(610.0, 98.0, 92.0), (112.0, 382.0, 76.0)] {
                ring(&mut face, cx, cy, r, 4.0, tint(70));
                ring(&mut face, cx, cy, r - 18.0, 2.0, [255, 255, 255, 32]);
            }
            for (x, y, w, h) in [
                (42.0, 92.0, 32.0, 78.0),
                (620.0, 300.0, 28.0, 68.0),
                (96.0, 294.0, 24.0, 54.0),
            ] {
                sw::fill_round(&mut face, x, y, w, h, 8.0, tint(44));
            }
        }
        CollectionKind::Sfc => {
            // The Super Famicom's violet-grey switch panel: three quiet bands
            // with the same clearance for the selected cart as the FC motif.
            for (i, y) in [0.0f32, 34.0, 68.0].into_iter().enumerate() {
                let alpha = 60 - i as u8 * 14;
                sw::fill_round(&mut face, 40.0, 150.0 + y, 150.0, 14.0, 7.0, tint(alpha));
                sw::fill_round(&mut face, 530.0, 330.0 - y, 150.0, 14.0, 7.0, tint(alpha));
            }
            for (cx, cy) in [(120.0, 360.0), (600.0, 120.0)] {
                circle(&mut face, cx, cy, 46.0, node(46));
                circle(&mut face, cx, cy, 30.0, tint(60));
            }
        }
        CollectionKind::Md => {
            // Mega Drive: a charcoal console strip with the red power accent.
            sw::fill_round(&mut face, 36.0, 150.0, 170.0, 20.0, 6.0, tint(58));
            sw::fill_round(&mut face, 36.0, 182.0, 92.0, 8.0, 4.0, tint(42));
            sw::fill_round(&mut face, 520.0, 300.0, 170.0, 20.0, 6.0, tint(52));
            sw::fill_round(&mut face, 598.0, 332.0, 92.0, 8.0, 4.0, tint(38));
            circle(&mut face, 600.0, 120.0, 42.0, node(42));
            circle(&mut face, 600.0, 120.0, 27.0, tint(58));
        }
        CollectionKind::Fc => {
            // A Famicom cassette's face: three moulded ribs across the top of a
            // horizontal cart, with a scatter of 8-bit pixels under them. It
            // has to read as a different machine beside the Advance's slanted
            // bands and the Game Boy's dot grid, not as a fifth shade of them.
            //
            // ⚠️ Nothing may enter x 220..450, y 140..330: that is where the
            // selected cart is drawn (`every_collection_has_a_sparse_overlay_
            // with_a_clear_centre` is the gate), so the ribs stop short of it.
            for offset in [0.0, 26.0, 52.0] {
                sw::fill_round(&mut face, 40.0, 96.0 + offset, 150.0, 12.0, 6.0, tint(40));
                sw::fill_round(&mut face, 508.0, 300.0 + offset, 178.0, 12.0, 6.0, tint(30));
            }
            for (px, py) in [
                (96.0, 250.0),
                (124.0, 250.0),
                (152.0, 250.0),
                (124.0, 278.0),
                (572.0, 150.0),
                (600.0, 150.0),
                (600.0, 178.0),
            ] {
                fill_rgba(&mut face, px, py, 16.0, 16.0, node(80));
            }
        }
        CollectionKind::Favorites => unreachable!(),
        // TODO(phase 4): 街机柜子的投币厅灯带、NeoGeo 的面板斜纹。两者都只
        // 占四角，中间 220..450 × 140..330 必须留给卡带（有测试守着）。
        CollectionKind::Arcade => {
            for (x0, y0, rise) in [(40.0f32, 92.0f32, 40.0f32), (500.0, 300.0, -40.0)] {
                for offset in [0.0, 26.0] {
                    polygon(
                        &mut face,
                        &[
                            (x0 + offset, y0),
                            (x0 + 150.0 + offset, y0 - rise),
                            (x0 + 178.0 + offset, y0 - rise),
                            (x0 + 28.0 + offset, y0),
                        ],
                        tint(46),
                    );
                }
            }
            for (cx, cy) in [(110.0, 258.0), (610.0, 232.0)] {
                circle(&mut face, cx, cy, 34.0, node(40));
                circle(&mut face, cx, cy, 20.0, tint(56));
            }
        }
        CollectionKind::Neogeo => {
            for (x0, y0) in [(60.0f32, 64.0f32), (470.0, 340.0)] {
                for i in 0..3 {
                    let y = y0 + i as f32 * 18.0;
                    sw::fill_round(&mut face, x0, y, 140.0, 8.0, 4.0, tint(44));
                    sw::fill_round(&mut face, x0 + 24.0, y + 10.0, 92.0, 6.0, 3.0, tint(28));
                }
            }
            for (cx, cy) in [(126.0, 246.0), (594.0, 214.0)] {
                circle(&mut face, cx, cy, 30.0, node(44));
            }
        }
        CollectionKind::Ons => {
            // 书形卡带：四角用书脊压线 / 纸页边角的安静几何，不进入中间卡带区。
            for (x, y) in [(48.0f32, 88.0f32), (536.0, 320.0)] {
                sw::fill_round(&mut face, x, y, 104.0, 10.0, 5.0, tint(52));
                sw::fill_round(&mut face, x + 12.0, y + 24.0, 80.0, 6.0, 3.0, tint(34));
                sw::fill_round(&mut face, x + 24.0, y + 42.0, 56.0, 6.0, 3.0, tint(24));
            }
            for (cx, cy) in [(120.0, 360.0), (606.0, 112.0)] {
                ring(&mut face, cx, cy, 34.0, 3.0, tint(52));
                circle(&mut face, cx, cy, 8.0, node(60));
            }
        }
        CollectionKind::Apps => {
            // 应用架：四角的小方块网格（应用图标）与一枚圆环，中间 220..450 ×
            // 140..330 留给卡带（有测试守着）。
            for (x0, y0) in [(48.0f32, 92.0f32), (538.0, 300.0)] {
                for i in 0..3 {
                    for j in 0..3 {
                        sw::fill_round(
                            &mut face,
                            x0 + i as f32 * 28.0,
                            y0 + j as f32 * 28.0,
                            20.0,
                            20.0,
                            6.0,
                            tint(if (i + j) % 2 == 0 { 54 } else { 30 }),
                        );
                    }
                }
            }
            ring(&mut face, 608.0, 106.0, 40.0, 3.0, tint(50));
            circle(&mut face, 608.0, 106.0, 11.0, node(64));
        }
    }
    face
}

fn fill_rgba(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, colour: [u8; 4]) {
    let x0 = x.round().max(0.0) as u32;
    let y0 = y.round().max(0.0) as u32;
    let x1 = (x + w).round().min(face.w as f32) as u32;
    let y1 = (y + h).round().min(face.h as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            blend(face, px, py, colour);
        }
    }
}

fn circle(face: &mut UndoFace, cx: f32, cy: f32, r: f32, colour: [u8; 4]) {
    let x0 = (cx - r).floor().max(0.0) as u32;
    let x1 = (cx + r).ceil().min(face.w as f32) as u32;
    let y0 = (cy - r).floor().max(0.0) as u32;
    let y1 = (cy + r).ceil().min(face.h as f32) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r * r {
                blend(face, x, y, colour);
            }
        }
    }
}

fn ring(face: &mut UndoFace, cx: f32, cy: f32, r: f32, width: f32, colour: [u8; 4]) {
    let x0 = (cx - r - width).floor().max(0.0) as u32;
    let x1 = (cx + r + width).ceil().min(face.w as f32) as u32;
    let y0 = (cy - r - width).floor().max(0.0) as u32;
    let y1 = (cy + r + width).ceil().min(face.h as f32) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            if (distance - r).abs() <= width / 2.0 {
                blend(face, x, y, colour);
            }
        }
    }
}

/// The fallback for a card with no `slot_back_*.png`: an etched lockup on the
/// dark slot floor, not a plaque.  Keep the canvas at the trough aspect so the
/// text does not letterbox when the front plastic masks it.
pub const SLOT_PLATE_W: u32 = 508;
pub const SLOT_PLATE_H: u32 = 74;

pub fn collection_plate_face(kind: CollectionKind, lang: Language) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (SLOT_PLATE_W * SLOT_PLATE_H * 4) as usize],
        w: SLOT_PLATE_W,
        h: SLOT_PLATE_H,
    };

    // One large mark, centred in the trough.  There is deliberately no small
    // second line: the rack name is already the shelf's context, and the
    // trough is only 37px high on the device.
    let main = text_mask(
        SLOT_PLATE_W,
        66,
        kind.plate_code(lang),
        SLOT_PLATE_W as f32 - 30.0,
        54.0,
        22.0,
    );
    paint_engraved(
        &mut face,
        &main,
        0,
        4,
        [102, 130, 142],
        [148, 177, 187],
        [3, 6, 8],
    );

    mask_plate(&mut face);
    face
}

fn text_mask(w: u32, h: u32, value: &str, max_w: f32, px: f32, min_px: f32) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (w * h * 4) as usize],
        w,
        h,
    };
    let Some(font) = text::label_font() else {
        return face;
    };
    let layout = text::fit(font, value, max_w, 1, px, min_px);
    text::draw_centred(&mut face.rgba, w, h, &layout, [255, 255, 255]);
    face
}

/// Paint a white text coverage mask as an engraved bevel: a dark lower-right
/// edge, a cool upper-left highlight, then the mid-tone face.
fn paint_engraved(
    dst: &mut UndoFace,
    mask: &UndoFace,
    x: u32,
    y: u32,
    main: [u8; 3],
    highlight: [u8; 3],
    shadow: [u8; 3],
) {
    paint_mask(dst, mask, x as i32 + 1, y as i32 + 1, shadow, 210);
    paint_mask(dst, mask, x as i32 - 1, y as i32 - 1, highlight, 130);
    paint_mask(dst, mask, x as i32, y as i32, main, 255);
}

fn paint_mask(dst: &mut UndoFace, mask: &UndoFace, x: i32, y: i32, colour: [u8; 3], alpha: u32) {
    for my in 0..mask.h {
        let dy = y + my as i32;
        if dy < 0 || dy >= dst.h as i32 {
            continue;
        }
        for mx in 0..mask.w {
            let dx = x + mx as i32;
            if dx < 0 || dx >= dst.w as i32 {
                continue;
            }
            let ma = mask.rgba[((my * mask.w + mx) * 4 + 3) as usize] as u32;
            if ma == 0 {
                continue;
            }
            let a = ma * alpha / 255;
            if a == 0 {
                continue;
            }
            let at = ((dy as u32 * dst.w + dx as u32) * 4) as usize;
            let da = dst.rgba[at + 3] as u32;
            let out = a + da * (255 - a) / 255;
            if out == 0 {
                continue;
            }
            for c in 0..3 {
                dst.rgba[at + c] = ((colour[c] as u32 * a
                    + dst.rgba[at + c] as u32 * da * (255 - a) / 255)
                    / out) as u8;
            }
            dst.rgba[at + 3] = out as u8;
        }
    }
}

fn mask_plate(face: &mut UndoFace) {
    let mask = slot_plate_mask(face.w, face.h);
    for (px, m) in face.rgba.chunks_exact_mut(4).zip(mask) {
        px[3] = (px[3] as u32 * m as u32 / 255) as u8;
    }
}

/// Fit a card's slot_back_*.png into the nameplate canvas and mask it to the
/// trough. contain, not cover: a machine wordmark must not lose its ends.
pub fn slot_plate_from_art(art: &[u8], aw: u32, ah: u32) -> UndoFace {
    slot_plate_from_art_inset(art, aw, ah, 0.0)
}

/// Like [`slot_plate_from_art`], but leaves `inset` transparent pixels on each
/// side before fitting.  The Recents/Favorites plaques carry their icon in the
/// left edge; at full width that icon falls under the slot mask's curved
/// corners.  Insets pull the artwork inward without touching the machine
/// wordmarks, which have no left-edge icon.
pub fn slot_plate_from_art_inset(art: &[u8], aw: u32, ah: u32, inset: f32) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (SLOT_PLATE_W * SLOT_PLATE_H * 4) as usize],
        w: SLOT_PLATE_W,
        h: SLOT_PLATE_H,
    };
    if aw == 0 || ah == 0 || art.len() < (aw as usize * ah as usize * 4) {
        return face;
    }
    let inner_w = (SLOT_PLATE_W as f32 - inset * 2.0).max(1.0);
    let scale = (inner_w / aw as f32).min(SLOT_PLATE_H as f32 / ah as f32);
    let dw = (aw as f32 * scale).round().max(1.0) as u32;
    let dh = (ah as f32 * scale).round().max(1.0) as u32;
    let ox = (SLOT_PLATE_W - dw) / 2;
    let oy = (SLOT_PLATE_H - dh) / 2;
    for y in 0..dh {
        let sy = ((y as f32 + 0.5) * ah as f32 / dh as f32) as u32;
        let sy = sy.min(ah - 1);
        for x in 0..dw {
            let sx = ((x as f32 + 0.5) * aw as f32 / dw as f32) as u32;
            let sx = sx.min(aw - 1);
            let src = ((sy * aw + sx) * 4) as usize;
            let dst = (((oy + y) * SLOT_PLATE_W + ox + x) * 4) as usize;
            face.rgba[dst..dst + 4].copy_from_slice(&art[src..src + 4]);
        }
    }
    mask_plate(&mut face);
    face
}

fn polygon(face: &mut UndoFace, points: &[(f32, f32)], colour: [u8; 4]) {
    let min_x = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min).max(0.0) as u32;
    let max_x = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max).min(face.w as f32) as u32;
    let min_y = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min).max(0.0) as u32;
    let max_y = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max).min(face.h as f32) as u32;
    for y in min_y..max_y {
        for x in min_x..max_x {
            if inside_any(x as f32 + 0.5, y as f32 + 0.5, points) {
                blend(face, x, y, colour);
            }
        }
    }
}

fn inside_any(x: f32, y: f32, points: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut previous = points.len() - 1;
    for current in 0..points.len() {
        let (x1, y1) = points[current];
        let (x2, y2) = points[previous];
        if (y1 > y) != (y2 > y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1 {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn blend(face: &mut UndoFace, x: u32, y: u32, colour: [u8; 4]) {
    if x >= face.w || y >= face.h || colour[3] == 0 {
        return;
    }
    let at = ((y * face.w + x) * 4) as usize;
    let src = colour[3] as f32 / 255.0;
    let dst = face.rgba[at + 3] as f32 / 255.0;
    let out = src + dst * (1.0 - src);
    if out <= 0.0 {
        return;
    }
    for (channel, &src_byte) in colour.iter().take(3).enumerate() {
        let src_c = src_byte as f32 / 255.0;
        let dst_c = face.rgba[at + channel] as f32 / 255.0;
        face.rgba[at + channel] =
            (((src_c * src + dst_c * dst * (1.0 - src)) / out) * 255.0).round() as u8;
    }
    face.rgba[at + 3] = (out * 255.0).round() as u8;
}

fn star(
    face: &mut UndoFace,
    cx: f32,
    cy: f32,
    outer: f32,
    inner: f32,
    colour: [u8; 3],
    alpha: u8,
) {
    let mut points = [(0.0f32, 0.0f32); 10];
    for (index, point) in points.iter_mut().enumerate() {
        let radius = if index % 2 == 0 { outer } else { inner };
        let angle = -std::f32::consts::FRAC_PI_2
            + index as f32 * std::f32::consts::PI / 5.0;
        *point = (
            cx + radius * angle.cos(),
            cy + radius * angle.sin(),
        );
    }
    let min_x = (cx - outer).floor().max(0.0) as u32;
    let max_x = (cx + outer).ceil().min(face.w as f32) as u32;
    let min_y = (cy - outer).floor().max(0.0) as u32;
    let max_y = (cy + outer).ceil().min(face.h as f32) as u32;
    for y in min_y..max_y {
        for x in min_x..max_x {
            if !inside_polygon(x as f32 + 0.5, y as f32 + 0.5, &points) {
                continue;
            }
            let at = ((y * face.w + x) * 4) as usize;
            face.rgba[at] = colour[0];
            face.rgba[at + 1] = colour[1];
            face.rgba[at + 2] = colour[2];
            face.rgba[at + 3] = alpha;
        }
    }
}

fn inside_polygon(x: f32, y: f32, points: &[(f32, f32); 10]) -> bool {
    let mut inside = false;
    let mut previous = 9;
    for current in 0..10 {
        let (x1, y1) = points[current];
        let (x2, y2) = points[previous];
        if (y1 > y) != (y2 > y)
            && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1
        {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

/// Draw the shelf ground and the current collection's subtle colour wash.
///
/// Wallpapers remain supported: when one is supplied it replaces the generated
/// ground but still sits under a dark Switch-style scrim and the same accent
/// bars, so the shelf never reverts to a bright photo background.
pub fn draw_backdrop(
    wallpaper: Option<TexId>,
    base: Option<TexId>,
    accent: [u8; 3],
    kind: CollectionKind,
    overlay: Option<TexId>,
    out: &mut Vec<Draw>,
) {
    draw_backdrop_parallax(wallpaper, base, accent, kind, overlay, 0.0, None, out);
}

/// Same as [`draw_backdrop`], but shifts an active wallpaper horizontally by
/// `scroll_px` (wrapping seamlessly across `out_w()`) so scrolling the shelf
/// glides the backdrop with subtle parallax depth.
/// Pre-baked smooth 2D elliptical studio vignette (transparent in the centre,
/// softly darkening toward the left/right edges and corners) with 4×4 ordered
/// dithering so 8-bit alpha never produces visible banding or vertical stripes.
pub fn wallpaper_vignette_face() -> UndoFace {
    const BAYER4: [[f32; 4]; 4] = [
        [0.0 / 16.0, 8.0 / 16.0, 2.0 / 16.0, 10.0 / 16.0],
        [12.0 / 16.0, 4.0 / 16.0, 14.0 / 16.0, 6.0 / 16.0],
        [3.0 / 16.0, 11.0 / 16.0, 1.0 / 16.0, 9.0 / 16.0],
        [15.0 / 16.0, 7.0 / 16.0, 13.0 / 16.0, 5.0 / 16.0],
    ];
    let w = out_w();
    let h = out_h();
    let mut face = UndoFace {
        rgba: vec![0u8; (w * h * 4) as usize],
        w,
        h,
    };
    let wf = w.max(1) as f32;
    let hf = h.max(1) as f32;
    for y in 0..h {
        let dy = ((y as f32 + 0.5) / hf - 0.46) * 2.0;
        for x in 0..w {
            let dx = ((x as f32 + 0.5) / wf - 0.5) * 2.0;
            let r = (dx * dx + (dy * 0.45) * (dy * 0.45)).sqrt();
            let t = ((r - 0.30) / 0.80).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            let dither = (BAYER4[(y & 3) as usize][(x & 3) as usize] - 0.5) / 255.0;
            let a = ((0.44 * smooth + dither).clamp(0.0, 1.0) * 255.0).round() as u8;
            let at = ((y * w + x) * 4) as usize;
            face.rgba[at + 3] = a;
        }
    }
    face
}

pub fn draw_backdrop_parallax(
    wallpaper: Option<TexId>,
    base: Option<TexId>,
    accent: [u8; 3],
    kind: CollectionKind,
    overlay: Option<TexId>,
    scroll_px: f32,
    vignette: Option<TexId>,
    out: &mut Vec<Draw>,
) {
    let w = out_w() as f32;
    let h = out_h() as f32;
    match wallpaper.or(base) {
        Some(tex) => {
            let shift = if wallpaper.is_some() && scroll_px.is_finite() && w > 0.0 {
                scroll_px.rem_euclid(w)
            } else {
                0.0
            };
            if shift < 0.01 || (w - shift) < 0.01 {
                out.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h,
                    tex,
                    alpha: 1.0,
                });
            } else {
                out.push(Draw::Tex {
                    x: -shift,
                    y: 0.0,
                    w,
                    h,
                    tex,
                    alpha: 1.0,
                });
                out.push(Draw::Tex {
                    x: w - shift,
                    y: 0.0,
                    w,
                    h,
                    tex,
                    alpha: 1.0,
                });
            }
        }
        None => out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: out_w() as f32,
            h: out_h() as f32,
            colour: [0.07, 0.07, 0.09, 1.0],
        }),
    }
    out.push(Draw::Rect {
        x: 0.0,
        y: 0.0,
        w: out_w() as f32,
        h: out_h() as f32,
        colour: [
            0.0,
            0.0,
            0.0,
            if wallpaper.is_some() {
                WALLPAPER_SCRIM
            } else {
                SCRIM
            },
        ],
    });

    let accent = [
        accent[0] as f32 / 255.0,
        accent[1] as f32 / 255.0,
        accent[2] as f32 / 255.0,
    ];
    // Very light full-screen identity wash.  It keeps the black Switch ground
    // readable and never turns the whole screen into a saturated theme.
    out.push(Draw::Rect {
        x: 0.0,
        y: 0.0,
        w: out_w() as f32,
        h: out_h() as f32,
        colour: [
            accent[0],
            accent[1],
            accent[2],
            kind.tint_alpha() * if wallpaper.is_some() { 0.65 } else { 1.0 },
        ],
    });
    // A slightly stronger edge glow gives the collection an ambient identity
    // without covering the cartridge labels in the centre.
    out.push(Draw::Rect {
        x: 0.0,
        y: out_h() as f32 - 92.0,
        w: out_w() as f32,
        h: 92.0,
        colour: [accent[0], accent[1], accent[2], 0.045],
    });
    if wallpaper.is_some() {
        if let Some(tex) = vignette {
            out.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w,
                h,
                tex,
                alpha: 1.0,
            });
        }
    }
    if wallpaper.is_none() {
        if let Some(tex) = overlay {
            out.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: out_w() as f32,
                h: out_h() as f32,
                tex,
                alpha: 0.90,
            });
        }
    }
}

#[cfg(test)]
mod parallax_tests {
    use super::*;

    #[test]
    fn wallpaper_parallax_wraps_into_two_contiguous_tiles() {
        let mut draws = Vec::new();
        draw_backdrop_parallax(
            Some(TexId::from_raw(7)),
            None,
            [200, 120, 40],
            CollectionKind::Gba,
            None,
            54.0,
            None,
            &mut draws,
        );
        let tex_xs: Vec<(f32, f32)> = draws
            .iter()
            .filter_map(|d| match d {
                Draw::Tex { x, w, tex, .. } if *tex == TexId::from_raw(7) => Some((*x, *w)),
                _ => None,
            })
            .collect();
        assert_eq!(tex_xs.len(), 2);
        let w = out_w() as f32;
        assert!((tex_xs[0].0 + 54.0).abs() < 0.01);
        assert!((tex_xs[1].0 - (w - 54.0)).abs() < 0.01);
        assert!(((tex_xs[0].0 + tex_xs[0].1) - tex_xs[1].0).abs() < 0.01);
    }

    #[test]
    fn wallpaper_parallax_zero_offset_draws_single_quad() {
        let mut draws = Vec::new();
        draw_backdrop_parallax(
            Some(TexId::from_raw(7)),
            None,
            [200, 120, 40],
            CollectionKind::Gba,
            None,
            0.0,
            None,
            &mut draws,
        );
        let count = draws
            .iter()
            .filter(|d| matches!(d, Draw::Tex { tex, .. } if *tex == TexId::from_raw(7)))
            .count();
        assert_eq!(count, 1);
    }

    #[test]
    fn wallpaper_vignette_draws_single_smooth_overlay_texture() {
        let face = wallpaper_vignette_face();
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        let mid = (((face.h / 2) * face.w + face.w / 2) * 4 + 3) as usize;
        let edge = (((face.h / 2) * face.w + 2) * 4 + 3) as usize;
        assert_eq!(face.rgba[mid], 0);
        assert!(face.rgba[edge] > 60);

        let mut draws = Vec::new();
        draw_backdrop_parallax(
            Some(TexId::from_raw(7)),
            None,
            [200, 120, 40],
            CollectionKind::Gba,
            None,
            0.0,
            Some(TexId::from_raw(9)),
            &mut draws,
        );
        let vig_count = draws
            .iter()
            .filter(|d| matches!(d, Draw::Tex { tex, .. } if *tex == TexId::from_raw(9)))
            .count();
        assert_eq!(vig_count, 1);
    }
}
