use crate::canvas::{out_h, out_w};
use slot_gfx::{Draw, TexId};
use slot_store::{Cart, CartModel, Platform};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::cart::{cart_box, gb_shell_of, label_colour, label_text, CART_H, CART_W};
use crate::hud::Millis;
use crate::silhouette::GbShell;
use crate::slot_chrome::draw_empty_slot;
use crate::status_bar::{STATUS_H, STATUS_MARGIN};

const PLAYTIME_GAP: f32 = 6.0;
const PLAYTIME_PAD: f32 = 6.0;
const PLAYTIME_MOUTH_GAP: f32 = 4.0;

/// Plate for the selected cartridge's playtime label, positioned just below
/// the cartridge and kept clear of the slot mouth, status bar and screen edges.
pub fn playtime_plate(cart: (f32, f32, f32, f32), face: (u32, u32)) -> (f32, f32, f32, f32) {
    let (cart_x, cart_y, cart_w, cart_h) = cart;
    let w = face.0 as f32 + 2.0 * PLAYTIME_PAD;
    let h = face.1 as f32 + 2.0 * PLAYTIME_PAD;
    let min_x = STATUS_MARGIN;
    let max_x = (out_w() as f32 - STATUS_MARGIN - w).max(min_x);
    let x = (cart_x + cart_w / 2.0 - w / 2.0).clamp(min_x, max_x);
    // 插槽带顶边从锚点表拿：方屏是 S2 贴底版（568），不是 `h - 58`。
    // 以前这里自己算 `out_h() - MOUTH_H`，方屏上会把时长牌放进插槽带里。
    let mouth_top = crate::layout::chrome().mouth_top;
    let max_y = (mouth_top - PLAYTIME_MOUTH_GAP - h).max(STATUS_H + 4.0);
    let y = (cart_y + cart_h + PLAYTIME_GAP).min(max_y);
    (x, y, w, h)
}


const SIDE_SCALE: f32 = 0.78;
const SIDE_ALPHA: f32 = 0.55;

/// Kept for callers/tests that describe the shelf's resting foot.  The shelf
/// itself uses `foot_y`; this is the no-slack GBA foot.
pub fn shelf_cart_foot() -> f32 {
    (out_h() as f32 + CART_H as f32) / 2.0
}

/// Compatibility wrapper for the v1.0.50 `display_box` spelling.
pub fn display_box(platform: slot_store::Platform) -> (f32, f32) {
    let (w, h) = cart_box(platform);
    (w as f32, h as f32)
}

static SLACK: AtomicU32 = AtomicU32::new(0);

pub fn set_shelf_slack(px: f32) {
    SLACK.store(px.max(0.0).to_bits(), Ordering::Relaxed);
}

fn raise() -> f32 {
    f32::from_bits(SLACK.load(Ordering::Relaxed)) / 2.0
}

pub fn panel_middle_y() -> f32 {
    out_h() as f32 / 2.0 + raise()
}

/// 卡带脚线（不含货架浮升 [`raise`]）。
///
/// 脚线来自锚点表：Wide 上就是旧公式（h<=202 → 341；更高的卡带居中在
/// 插槽带上方 → (422+h)/2），1:1 画布上空间够，所有卡带都直接踩脚线，
/// 这样卡带始终"坐"在插槽上（设计 S2），不会被吊在半空。
///
/// 内置展柜壁纸的板沿也挂在这条线上（`cabinet_wallpaper_face`），所以它必须
/// 和卡带行用同一个函数，否则方屏会把卡带画在板子上方一大截。
pub fn cart_line(h: f32) -> f32 {
    let chrome = crate::layout::chrome();
    if crate::canvas::canvas().class() == crate::canvas::Class::Square {
        // 方屏：卡带在标题与插槽带之间居中，上方不再空出一大块。
        let centre = (chrome.stage_top + chrome.mouth_top) / 2.0;
        centre + h / 2.0
    } else if h > CART_H as f32 {
        (chrome.mouth_top + h) / 2.0
    } else {
        chrome.cart_foot
    }
}

pub fn rest_y(h: f32) -> f32 {
    cart_line(h) - h - raise()
}

pub fn foot_y(h: f32) -> f32 {
    rest_y(h) + h
}

/// How far the row must drop so a full-size cartridge of `platform` has its
/// top at or below `clear_y`.  Zero when the cartridge already clears.
///
/// The transfer room keeps its header over the shelf; tall cassettes (GB,
/// FC, SFC, MD) otherwise rise into the card and its game chip.
pub fn drop_to_clear(platform: slot_store::Platform, clear_y: f32) -> f32 {
    let (_, h) = cart_box(platform);
    (clear_y - rest_y(h as f32)).max(0.0)
}

const OMEGA: f32 = 16.0;
const PART: f32 = 130.0;

const SLOTS: i32 = 3;

const REPEAT_DELAY_MS: Millis = 400;
const REPEAT_MS: [Millis; 4] = [110, 85, 65, 50];

pub struct Shelf {
    pub carts: Vec<Cart>,
    pub index: usize,
    pub scroll: f32,
    faces: Vec<Option<TexId>>,
    /// Incoming face drawn over the base face during a generated-label
    /// crossfade (placeholder/fallback underneath, full-face on top).
    face_overlays: Vec<Option<TexId>>,
    overlay_alpha: f32,
    shadow: Option<TexId>,
    gb_shadow: Option<TexId>,
    gbc_shadow: Option<TexId>,
    platform_shadows: Vec<(Platform, CartModel, TexId)>,
    /// `gb_shell_of` 要打开 ROM 读 CGB 标志；启动时给全部 GB/GBC 卡算一遍，
    /// 在 SD 上约 1 ms/张（实测卡上 273 张 ≈ 295 ms）。改成首次画到才读并
    /// 缓存：书架一屏只碰附近几张。
    shells: Vec<OnceLock<Option<GbShell>>>,
    ride: f32,
    vel: f32,
    held: Option<(i32, Millis, usize)>,
}

impl Shelf {
    pub fn new(carts: Vec<Cart>) -> Self {
        Shelf {
            shells: carts.iter().map(|_| OnceLock::new()).collect(),
            faces: vec![None; carts.len()],
            face_overlays: vec![None; carts.len()],
            overlay_alpha: 1.0,
            carts,
            index: 0,
            scroll: 0.0,
            shadow: None,
            gb_shadow: None,
            gbc_shadow: None,
            platform_shadows: Vec::new(),
            ride: 0.0,
            vel: 0.0,
            held: None,
        }
    }

    /// GB/GBC 外壳（Notched/Rounded），首次访问时才读 ROM 并缓存；
    /// 非 GB 机种返回 `None`。侧边卡带只用得到附近几张。
    pub fn shell(&self, i: usize) -> Option<GbShell> {
        let slot = self.shells.get(i)?;
        *slot.get_or_init(|| gb_shell_of(&self.carts[i]))
    }

    pub fn select(&mut self, i: usize) {
        self.index = i;
        self.scroll = i as f32;
        self.ride = i as f32;
        self.vel = 0.0;
    }

    pub fn set_shadow(&mut self, face: TexId) {
        self.shadow = Some(face);
    }

    pub fn set_gb_shadow(&mut self, shell: GbShell, face: TexId) {
        match shell {
            GbShell::Notched => self.gb_shadow = Some(face),
            GbShell::Rounded => self.gbc_shadow = Some(face),
        }
    }

    /// The cartridge backing plate, for a shelf rebuilt around a folder view.
    pub fn shadow(&self) -> Option<TexId> {
        self.shadow
    }

    /// The two Game Boy backing plates, for a shelf rebuilt around a folder view.
    pub fn gb_shadows(&self) -> (Option<TexId>, Option<TexId>) {
        (self.gb_shadow, self.gbc_shadow)
    }

    pub fn set_platform_shadow(&mut self, platform: Platform, model: CartModel, face: TexId) {
        if let Some(slot) = self
            .platform_shadows
            .iter_mut()
            .find(|(p, m, _)| *p == platform && *m == model)
        {
            slot.2 = face;
        } else {
            self.platform_shadows.push((platform, model, face));
        }
    }

    pub fn platform_shadows(&self) -> &[(Platform, CartModel, TexId)] {
        &self.platform_shadows
    }

    pub fn set_faces(&mut self, faces: Vec<TexId>) {
        let mut faces = faces.into_iter();
        for face in &mut self.faces {
            *face = faces.next();
        }
    }

    pub fn face(&self, i: usize) -> Option<TexId> {
        self.faces.get(i).copied().flatten()
    }

    pub fn set_face(&mut self, i: usize, tex: TexId) -> Option<TexId> {
        self.faces.get_mut(i).and_then(|f| f.replace(tex))
    }

    pub fn has_overlays(&self) -> bool {
        self.face_overlays.iter().any(Option::is_some)
    }

    pub fn face_overlay(&self, i: usize) -> Option<TexId> {
        self.face_overlays.get(i).copied().flatten()
    }

    pub fn set_face_overlay(&mut self, i: usize, tex: TexId) -> Option<TexId> {
        self.face_overlays
            .get_mut(i)
            .and_then(|f| f.replace(tex))
    }

    pub fn take_face_overlay(&mut self, i: usize) -> Option<TexId> {
        self.face_overlays.get_mut(i).and_then(Option::take)
    }

    pub fn set_overlay_alpha(&mut self, alpha: f32) {
        self.overlay_alpha = alpha.clamp(0.0, 1.0);
    }

    pub fn overlay_alpha(&self) -> f32 {
        self.overlay_alpha
    }

    pub fn take_face(&mut self, i: usize) -> Option<TexId> {
        self.faces.get_mut(i).and_then(Option::take)
    }

    pub fn take_face_with_overlay(&mut self, i: usize) -> (Option<TexId>, Option<TexId>) {
        (self.take_face(i), self.take_face_overlay(i))
    }

    pub fn take_all_overlays(&mut self) -> Vec<TexId> {
        self.face_overlays.iter_mut().filter_map(Option::take).collect()
    }

    pub fn take_faces(&mut self) -> Vec<TexId> {
        self.faces.iter_mut().filter_map(Option::take).collect()
    }

    /// Promote every incoming overlay to the base face and return the old
    /// base textures (placeholders / fallback faces) for recycling.
    pub fn finish_overlays(&mut self) -> Vec<TexId> {
        let mut old = Vec::new();
        for i in 0..self.faces.len() {
            if let Some(overlay) = self.take_face_overlay(i) {
                if let Some(previous) = self.set_face(i, overlay) {
                    old.push(previous);
                }
            }
        }
        old
    }

    pub fn on_screen(&self) -> Vec<usize> {
        self.around(SLOTS)
    }

    pub fn around(&self, radius: i32) -> Vec<usize> {
        let mut out = Vec::new();
        for step in 0..=radius {
            for off in [step, -step] {
                if let Some(i) = self.cart_at_offset(off) {
                    if !out.contains(&i) {
                        out.push(i);
                    }
                }
            }
        }
        out
    }

    pub fn find(&self, stem: &str) -> Option<(&Cart, Option<TexId>)> {
        let i = self.carts.iter().position(|c| c.stem == stem)?;
        Some((&self.carts[i], self.face(i)))
    }

    pub fn left(&mut self) {
        self.step(-1);
    }

    pub fn right(&mut self) {
        self.step(1);
    }

    pub fn jump_next_letter(&mut self) {
        self.jump(1);
    }

    pub fn jump_prev_letter(&mut self) {
        self.jump(-1);
    }

    fn start_of_letter(&self, from: usize) -> usize {
        let n = self.carts.len();
        let letter = slot_store::initial(&self.carts[from].stem);
        let mut at = from;
        for _ in 0..n {
            let before = (at as i32 - 1).rem_euclid(n as i32) as usize;
            if slot_store::initial(&self.carts[before].stem) != letter {
                break;
            }
            at = before;
        }
        at
    }

    fn jump(&mut self, dir: i32) {
        let n = self.carts.len();
        if n < 2 {
            return;
        }
        let wrap = |i: i32| i.rem_euclid(n as i32) as usize;
        let here = slot_store::initial(&self.carts[self.index].stem);
        if self
            .carts
            .iter()
            .all(|c| slot_store::initial(&c.stem) == here)
        {
            return;
        }
        let target = match dir > 0 {
            true => {
                let mut at = self.index;
                for _ in 0..n {
                    at = wrap(at as i32 + 1);
                    if slot_store::initial(&self.carts[at].stem) != here {
                        break;
                    }
                }
                at
            }
            false => {
                let start = self.start_of_letter(self.index);
                match start == self.index {
                    true => self.start_of_letter(wrap(start as i32 - 1)),
                    false => start,
                }
            }
        };
        let ahead = (target as i32 - self.index as i32).rem_euclid(n as i32);
        let delta = match dir > 0 {
            true => ahead,
            false => ahead - n as i32,
        };
        self.index = target;
        self.ride += delta as f32;
        let to = self.scroll_target();
        self.scroll = to - (to - self.scroll).clamp(-1.0, 1.0);
    }

    pub fn hold_left(&mut self, now: Millis) {
        self.hold(-1, now);
    }

    pub fn hold_right(&mut self, now: Millis) {
        self.hold(1, now);
    }

    fn hold(&mut self, by: i32, now: Millis) {
        self.step(by);
        self.held = Some((by, now + REPEAT_DELAY_MS, 0));
    }

    pub fn release_left(&mut self) {
        self.release(-1);
    }

    pub fn release_right(&mut self) {
        self.release(1);
    }

    fn release(&mut self, by: i32) {
        if matches!(self.held, Some((held, _, _)) if held == by) {
            self.held = None;
        }
    }

    pub fn release_hold(&mut self) {
        self.held = None;
    }

    /// Put the selected cartridge back at the centre immediately.  Used when a
    /// full-screen overlay closes so a stale/off-screen spring cannot leave the
    /// shelf looking empty after the overlay disappears.
    pub fn snap_to_selection(&mut self) {
        self.scroll = self.index as f32;
        self.ride = self.index as f32;
        self.vel = 0.0;
        self.held = None;
    }

    pub fn tick(&mut self, now: Millis) {
        let Some((by, due, fired)) = self.held else {
            return;
        };
        if now < due {
            return;
        }
        self.step(by);
        let rate = REPEAT_MS[fired.min(REPEAT_MS.len() - 1)];
        self.held = Some((by, now + rate, fired + 1));
    }

    fn step(&mut self, by: i32) {
        let n = self.carts.len();
        if n < 2 {
            return;
        }
        self.index = (self.index as i32 + by).rem_euclid(n as i32) as usize;
        self.ride += by as f32;
    }

    pub fn scroll_target(&self) -> f32 {
        let n = self.carts.len();
        if n == 0 {
            return 0.0;
        }
        let from = self.ride;
        let n = n as f32;
        from + (self.index as f32 - from + n / 2.0).rem_euclid(n) - n / 2.0
    }

    pub fn cart_at_offset(&self, off: i32) -> Option<usize> {
        let n = self.carts.len() as i32;
        if n == 0 {
            return None;
        }
        if n == 1 {
            return (off == 0).then_some(self.index);
        }
        Some((self.index as i32 + off).rem_euclid(n) as usize)
    }

    /// Current selected cartridge's on-screen box, including the shelf's
    /// in-flight scroll.  Overlays use this to pin badges to the cartridge.
    pub fn selected_rect(&self) -> Option<(f32, f32, f32, f32)> {
        self.selected_rect_lifted(0.0)
    }

    /// [`selected_rect`] with the transfer room's downward shelf lift.
    pub fn selected_rect_lifted(&self, lift: f32) -> Option<(f32, f32, f32, f32)> {
        let cart = self.carts.get(self.index)?;
        let (cw, ch) = cart_box(cart.platform);
        let (x, scale) = self.selected_at();
        let w = cw as f32 * scale;
        let h = ch as f32 * scale;
        Some((x, foot_y(ch as f32) - h + lift, w, h))
    }

    pub fn selected_at(&self) -> (f32, f32) {
        let w = self
            .carts
            .get(self.index)
            .map_or(CART_W, |c| cart_box(c.platform).0) as f32;
        let target = self.scroll_target();
        let scroll = if self.scroll.is_finite() {
            self.scroll
        } else {
            target
        };
        let offset = target - scroll;
        let scale = shrink(offset);
        (out_w() as f32 / 2.0 + offset * w - w * scale / 2.0, scale)
    }

    pub fn update(&mut self, dt: f32) {
        // Search overlays can upload large textures on the render thread; a
        // single very long frame must not let the shelf spring diverge into
        // NaN/Infinity (which hides every cartridge on the next draw).
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.05);
        if !self.ride.is_finite() {
            self.ride = self.index as f32;
        }
        if !self.scroll.is_finite() {
            self.scroll = self.scroll_target();
            self.vel = 0.0;
        }
        let accel = -2.0 * OMEGA * self.vel - OMEGA * OMEGA * (self.scroll - self.scroll_target());
        self.vel += accel * dt;
        self.scroll += self.vel * dt;
        if !self.scroll.is_finite() || !self.vel.is_finite() {
            self.scroll = self.scroll_target();
            self.vel = 0.0;
        }
    }

    pub fn draw(&self, shake: f32, out: &mut Vec<Draw>) {
        self.draw_row(None, shake, 0.0, 1.0, out);
        draw_empty_slot(out);
    }

    pub fn draw_row(
        &self,
        hidden: Option<&str>,
        shake: f32,
        recede: f32,
        dim: f32,
        out: &mut Vec<Draw>,
    ) {
        self.draw_row_lifted(hidden, shake, recede, dim, 0.0, out);
    }

    /// [`draw_row`] shifted down by `lift` pixels.  The transfer room uses this
    /// to keep tall cartridges clear of the room header; every other screen
    /// draws the row at its resting height.
    pub fn draw_row_lifted(
        &self,
        hidden: Option<&str>,
        shake: f32,
        recede: f32,
        dim: f32,
        lift: f32,
        out: &mut Vec<Draw>,
    ) {
        let recede = recede.clamp(0.0, 1.0);
        let dim = dim.clamp(0.0, 1.0);
        let target = self.scroll_target();
        let scroll = if self.scroll.is_finite() {
            self.scroll
        } else {
            target
        };
        // Farthest carts first, the selected one last: neighbours of different
        // widths overlap (a GB cart beside an Advance one sits wide), and the
        // whole point of the row is that the current cartridge is in front.
        let mut order: Vec<(usize, f32)> = (-SLOTS..=SLOTS)
            .filter_map(|slot| {
                self.cart_at_offset(slot)
                    .map(|i| (i, target + slot as f32 - scroll))
            })
            .collect();
        order.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        for (i, offset) in order {
            let cart = &self.carts[i];
            if hidden == Some(cart.stem.as_str()) {
                continue;
            }
            let t = offset.abs().min(1.0);
            let scale = shrink(offset);
            let alpha = (1.0 + (SIDE_ALPHA - 1.0) * t) * (1.0 - recede);
            let (cw, ch) = cart_box(cart.platform);
            let (w, h) = (cw as f32 * scale, ch as f32 * scale);
            let away = offset.signum() * (1.0 + offset.abs());
            let x = out_w() as f32 / 2.0 + offset * cw as f32 - w / 2.0 + away * PART * recede;
            if x + w <= 0.0 || x >= out_w() as f32 || alpha <= 0.0 {
                continue;
            }
            let x = x + shake;
            let y = foot_y(ch as f32) - h + lift;
            if alpha < 1.0 {
                let backing = self
                    .platform_shadows
                    .iter()
                    .find(|(p, m, _)| *p == cart.platform && *m == cart.model)
                    .or_else(|| {
                        self.platform_shadows
                            .iter()
                            .find(|(p, m, _)| *p == cart.platform && *m == CartModel::default())
                    })
                    .map(|(_, _, tex)| *tex)
                    .or_else(|| match self.shell(i) {
                        None => self.shadow,
                        Some(GbShell::Notched) => self.gb_shadow,
                        Some(GbShell::Rounded) => self.gbc_shadow,
                    });
                if let Some(tex) = backing {
                    out.push(Draw::Tex {
                        x,
                        y,
                        w,
                        h,
                        tex,
                        alpha: recede_alpha(alpha),
                    });
                }
            }
            out.push(match self.face(i) {
                Some(tex) => Draw::Tex {
                    x,
                    y,
                    w,
                    h,
                    tex,
                    alpha: alpha * dim,
                },
                None => {
                    let c = label_colour(&label_text(cart));
                    Draw::Rect {
                        x,
                        y,
                        w,
                        h,
                        colour: [
                            c[0] as f32 / 255.0,
                            c[1] as f32 / 255.0,
                            c[2] as f32 / 255.0,
                            alpha * dim,
                        ],
                    }
                }
            });
            if let Some(overlay) = self.face_overlay(i) {
                if self.face(i).is_some() {
                    let overlay_alpha = alpha * dim * self.overlay_alpha;
                    if overlay_alpha > 0.0 {
                        // Same rect/transform as the base face; only the title
                        // pixels differ, so the overlay reads as a title fade.
                        out.push(Draw::Tex {
                            x,
                            y,
                            w,
                            h,
                            tex: overlay,
                            alpha: overlay_alpha,
                        });
                    }
                }
            }
        }
    }
}

fn shrink(offset: f32) -> f32 {
    1.0 + (SIDE_SCALE - 1.0) * offset.abs().min(1.0)
}

fn recede_alpha(face_alpha: f32) -> f32 {
    (face_alpha / SIDE_ALPHA).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_finite_spring_state_is_recovered_instead_of_hiding_the_shelf() {
        let mut shelf = Shelf::new(Vec::new());
        shelf.scroll = f32::NAN;
        shelf.vel = f32::INFINITY;
        shelf.ride = f32::NAN;
        shelf.update(1.0);
        assert!(shelf.scroll.is_finite());
        assert!(shelf.vel.is_finite());
        assert!(shelf.ride.is_finite());
    }

    #[test]
    fn snapping_back_to_selection_recovers_an_off_screen_spring() {
        let mut shelf = Shelf::new(Vec::new());
        shelf.scroll = 1.0e30;
        shelf.ride = 1.0e30;
        shelf.vel = 1.0e30;
        shelf.snap_to_selection();
        assert_eq!(shelf.scroll, shelf.index as f32);
        assert_eq!(shelf.ride, shelf.index as f32);
        assert_eq!(shelf.vel, 0.0);
    }
}
