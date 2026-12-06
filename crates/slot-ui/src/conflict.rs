#![allow(dead_code)]
//! The three-page sync-conflict screen (v0.0.10 project book §7): an opaque
//! Switch-style surface with a page tab bar, the per-unit version cards, the
//! direction choice and the locked/syncing states.
//!
//! The app owns the state machine and hands this module plain data
//! ([`ConflictView`]); [`conflict_face`] rasterises the whole 720×480 page in
//! one go so the frontend can upload and draw a single opaque texture.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;

use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

/// 强调色走主题：Warm 下就是原来的 `#C43B32`，Paper 下换成黄铜。
fn sav_accent() -> [u8; 4] {
    let [r, g, b] = sw::accent();
    [r, g, b, 0xff]
}

/// 即时存档页用同一支强调色（Console Flat 不引入第二种绿）。
fn state_accent() -> [u8; 4] {
    sav_accent()
}

/// One conflict page.  `All` is the unified two-unit page shown only when both
/// units conflict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConflictPage {
    #[default]
    All,
    State,
    Sav,
}

impl ConflictPage {
    /// Title from project book appendix A.
    pub fn title(self, lang: Language) -> &'static str {
        match self {
            ConflictPage::All => slot_i18n::t(lang, "device.quick.conflict.title_all"),
            ConflictPage::State => slot_i18n::t(lang, "device.quick.conflict.title_state"),
            ConflictPage::Sav => slot_i18n::t(lang, "device.quick.conflict.title_sav"),
        }
    }

    /// Short name used by the tab bar.
    pub fn tab(self, lang: Language) -> &'static str {
        match self {
            ConflictPage::All => slot_i18n::t(lang, "device.quick.conflict.tab_all"),
            ConflictPage::State => slot_i18n::t(lang, "device.quick.conflict.tab_state"),
            ConflictPage::Sav => slot_i18n::t(lang, "device.quick.conflict.tab_sav"),
        }
    }

    /// `true` for the two single-unit pages.
    pub fn unit_page(self) -> bool {
        !matches!(self, ConflictPage::All)
    }
}

/// Which side the page is about to overwrite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConflictDirection {
    /// `覆盖本地`: the cloud version wins.
    #[default]
    Download,
    /// `覆盖云端`: the local version wins.
    Upload,
}

impl ConflictDirection {
    /// Label from project book appendix A.
    pub fn label(self, lang: Language) -> &'static str {
        match self {
            ConflictDirection::Download => {
                slot_i18n::t(lang, "device.quick.conflict.overwrite_local")
            }
            ConflictDirection::Upload => {
                slot_i18n::t(lang, "device.quick.conflict.overwrite_cloud")
            }
        }
    }

    /// The arrow points from the cloud towards the device when downloading,
    /// and away from it when uploading.
    pub fn points_up(self) -> bool {
        matches!(self, ConflictDirection::Upload)
    }
}

/// One unit's version lines and conflict reason.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictUnitView {
    /// `云端 v7 · RG34XX-A · 10-22 21:03 · 1 个文件`.
    pub cloud_line: String,
    /// `本地 v8 · 本机 · 10-22 21:12 · 1 个文件`.
    pub local_line: String,
    /// Why the unit conflicts (`云端有更新`, …).
    pub reason: String,
    pub locked: bool,
}

/// Everything the conflict pages print.  The app builds this from its state
/// machine; equality is the frontend's texture-cache key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictView {
    /// Pages in tab order; a single page hides the tab bar and page number.
    pub pages: Vec<ConflictPage>,
    pub page: ConflictPage,
    pub direction: ConflictDirection,
    pub state: Option<ConflictUnitView>,
    pub sav: Option<ConflictUnitView>,
    pub locked_state: bool,
    pub locked_sav: bool,
    /// Last sync failure, shown in red above the direction row.
    pub error: Option<String>,
    /// A notice such as the changed-since reset; shown in dim type.
    pub notice: Option<String>,
    /// True while the page's A press is being synchronised.
    pub syncing: bool,
}

impl ConflictView {
    fn tabbed(&self) -> bool {
        self.pages.len() > 1
    }

    fn index(&self) -> usize {
        self.pages
            .iter()
            .position(|page| *page == self.page)
            .unwrap_or(0)
    }

    fn page_locked(&self) -> bool {
        match self.page {
            ConflictPage::All => self.locked_state || self.locked_sav,
            ConflictPage::State => self.locked_state,
            ConflictPage::Sav => self.locked_sav,
        }
    }

    fn accent(&self) -> [u8; 4] {
        match self.page {
            ConflictPage::All => sw::surface_border(),
            ConflictPage::State => state_accent(),
            ConflictPage::Sav => sav_accent(),
        }
    }

    fn unit(&self, page: ConflictPage) -> Option<&ConflictUnitView> {
        match page {
            ConflictPage::State => self.state.as_ref(),
            ConflictPage::Sav => self.sav.as_ref(),
            ConflictPage::All => None,
        }
    }

    /// The unit printed on this page (single-unit pages only).
    fn page_unit(&self) -> Option<&ConflictUnitView> {
        self.unit(self.page)
    }
}

// ---------------------------------------------------------------------------
// Layout constants (tests assert against these)
// ---------------------------------------------------------------------------

pub const TAB_Y: f32 = 18.0;
pub const TAB_H: f32 = 34.0;
pub const TAB_UNDERLINE_Y: f32 = 52.0;
pub const TITLE_Y: f32 = 64.0;
pub const CONTENT_Y: f32 = 118.0;
pub const CARD_X: f32 = 36.0;
pub fn card_w() -> f32 {
    out_w() as f32 - 2.0 * CARD_X
}
/// Mixed-direction hint, always visible on the "全部" page (§7.7).
pub fn mixed_hint(lang: Language) -> &'static str {
    slot_i18n::t(lang, "device.quick.conflict.mixed_hint")
}
pub fn locked_text(lang: Language) -> &'static str {
    slot_i18n::t(lang, "device.quick.conflict.locked_text")
}
pub fn locked_label(lang: Language) -> &'static str {
    slot_i18n::t(lang, "device.quick.conflict.locked_label")
}
const SIDE: f32 = CARD_X;

/// Rasterise the whole conflict screen.  The face is opaque: the shelf behind
/// must never show through a conflict page.
pub fn conflict_face(view: &ConflictView, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    // 对话框跟着画布走：Wide 上还是 (48,32,624,400)，640 上收到 544 宽，
    // 方屏上长高到 600 并垂直居中。
    let w = crate::layout::wide_card_w();
    let tall = out_h() > 520;
    let h = if tall {
        (out_h() as f32 - 96.0).min(600.0)
    } else {
        400.0
    };
    let x = (out_w() as f32 - w) / 2.0;
    let y = if tall {
        (out_h() as f32 - h) / 2.0
    } else {
        32.0
    };
    sw::fill_round(&mut face, x, y, w, h, 12.0, sw::surface_border());
    sw::fill_round(&mut face, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 11.0, sw::surface());
    kb::draw_left(
        &mut face,
        "SYNC / CONFLICT",
        13.0,
        11.0,
        300.0,
        x + 24.0,
        y + 12.0,
        18.0,
        accent_rgb(),
    );
    kb::draw_left(
        &mut face,
        view.page.title(lang),
        30.0,
        18.0,
        w - 48.0,
        x + 24.0,
        y + 30.0,
        36.0,
        sw::ink(),
    );
    if view.tabbed() {
        let mut tx = x + 24.0;
        for page in &view.pages {
            let colour = if *page == view.page { sw::ink() } else { sw::ink_dim() };
            let label = page.tab(lang);
            let tw = kb::ink_width(label, 15.0) + 22.0;
            kb::draw_left(&mut face, label, 15.0, 12.0, tw, tx, y + 72.0, 26.0, colour);
            if *page == view.page {
                sw::fill_round(&mut face, tx, y + 100.0, tw - 8.0, 3.0, 1.5, accent_ink());
            }
            tx += tw + 10.0;
        }
    }
    let mut top = y + 108.0;
    if let Some(error) = view.error.as_deref() {
        kb::draw_left(&mut face, error, 16.0, 12.0, w - 48.0, x + 24.0, top, 24.0, accent_rgb());
        top += 30.0;
    }
    if matches!(view.page, ConflictPage::All) {
        for page in [ConflictPage::State, ConflictPage::Sav] {
            if let Some(unit) = view.unit(page) {
                let row_h = if tall { 132.0 } else { 94.0 };
                modal_unit_row(&mut face, x + 20.0, top, w - 40.0, row_h, page.tab(lang), unit);
                top += row_h + 6.0;
            }
        }
    } else if let Some(unit) = view.page_unit() {
        let row_h = if tall { 150.0 } else { 108.0 };
        modal_unit_row(&mut face, x + 20.0, top, w - 40.0, row_h, view.page.tab(lang), unit);
    }
    if let Some(notice) = view.notice.as_deref() {
        kb::draw_left(&mut face, notice, 15.0, 12.0, w - 40.0, x + 20.0, y + h - 92.0, 24.0, sw::ink_dim());
    }
    draw_direction_choices(&mut face, view, x + 20.0, y + h - 60.0, w - 40.0, 48.0, lang);
    if view.page_locked() {
        veil(&mut face, x + 1.0, y + 1.0, w - 2.0, h - 2.0);
        // The locked message gets its own card so it reads as a state, not as
        // text dropped over the save rows.
        let label = locked_label(lang);
        let plate_w = (kb::ink_width(label, 22.0) + 64.0).min(w - 48.0);
        let plate_h = 64.0;
        let plate_x = x + (w - plate_w) / 2.0;
        let plate_y = y + h / 2.0 - plate_h / 2.0;
        sw::fill_round(&mut face, plate_x, plate_y, plate_w, plate_h, 14.0, sw::surface_border());
        sw::fill_round(
            &mut face,
            plate_x + 1.0,
            plate_y + 1.0,
            plate_w - 2.0,
            plate_h - 2.0,
            13.0,
            sw::surface(),
        );
        kb::draw_box(&mut face, label, 22.0, 16.0, plate_x, plate_y, plate_w, plate_h, sw::ink());
    }
    draw_hint(&mut face, view, lang);
    face
}

/// Both conflict outcomes stay visible at all times.  Up/Down only moves the
/// white selection capsule; A commits the highlighted side.
fn draw_direction_choices(
    face: &mut UndoFace,
    view: &ConflictView,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    lang: Language,
) {
    let gap = 16.0;
    let chip_w = (width - gap) / 2.0;
    let busy = view.syncing;
    for (index, direction) in [
        ConflictDirection::Download,
        ConflictDirection::Upload,
    ]
    .into_iter()
    .enumerate()
    {
        let cx = x + index as f32 * (chip_w + gap);
        let selected = view.direction == direction;
        if selected && !busy {
            sw::fill_round(face, cx, y, chip_w, height, 10.0, sw::selected());
            sw::fill_round(
                face,
                cx - 8.0,
                y + 11.0,
                3.0,
                28.0,
                2.0,
                accent_ink(),
            );
            kb::draw_box(
                face,
                direction.label(lang),
                24.0,
                16.0,
                cx,
                y,
                chip_w,
                height,
                sw::ink_selected(),
            );
        } else {
            sw::fill_round(
                face,
                cx,
                y,
                chip_w,
                height,
                10.0,
                sw::surface_border(),
            );
            sw::fill_round(
                face,
                cx + 1.0,
                y + 1.0,
                chip_w - 2.0,
                height - 2.0,
                9.0,
                if selected && busy {
                    [0x3a, 0x3a, 0x42, 0xff]
                } else {
                    sw::surface()
                },
            );
            kb::draw_box(
                face,
                direction.label(lang),
                24.0,
                16.0,
                cx,
                y,
                chip_w,
                height,
                sw::ink_dim(),
            );
        }
    }
    if busy {
        kb::draw_box(
            face,
            slot_i18n::t(lang, "device.quick.conflict.syncing"),
            15.0,
            12.0,
            x,
            y - 28.0,
            width,
            24.0,
            sw::ink_dim(),
        );
    }
}

fn accent_ink() -> [u8; 4] {
    sav_accent()
}

fn accent_rgb() -> [u8; 3] {
    [sav_accent()[0], sav_accent()[1], sav_accent()[2]]
}

fn modal_unit_row(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    unit: &ConflictUnitView,
) {
    sw::fill_round(face, x, y, w, h, 10.0, sw::surface_border());
    sw::fill_round(face, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 9.0, sw::surface());
    sw::fill_round(face, x + 10.0, y + (h - 30.0) / 2.0, 3.0, 30.0, 2.0, accent_ink());
    kb::draw_left(face, label, 22.0, 16.0, 132.0, x + 24.0, y, h, sw::ink());
    // The two info lines share the row's left inset and are centred as a block,
    // so a taller row keeps its rhythm.
    let info_top = y + (h - 74.0) / 2.0;
    kb::draw_left(face, &unit.local_line, 18.0, 13.0, w - 178.0, x + 152.0, info_top, 32.0, sw::ink());
    kb::draw_left(face, &unit.cloud_line, 17.0, 12.0, w - 178.0, x + 152.0, info_top + 44.0, 30.0, sw::ink_dim());
}


// ---------------------------------------------------------------------------
// Chrome
// ---------------------------------------------------------------------------

fn draw_tabs(face: &mut UndoFace, view: &ConflictView, lang: Language) {
    let mut x = SIDE;
    for page in &view.pages {
        let locked = match page {
            ConflictPage::All => view.locked_state || view.locked_sav,
            ConflictPage::State => view.locked_state,
            ConflictPage::Sav => view.locked_sav,
        };
        let text = page.tab(lang);
        let check = if locked { 20.0 } else { 0.0 };
        let w = kb::ink_width(text, 18.0) + 26.0 + check;
        let ink = if *page == view.page && !locked {
            sw::ink()
        } else {
            sw::ink_dim()
        };
        if locked {
            check_mark(face, x + 8.0, TAB_Y + 10.0, 16.0, sw::ink_dim());
        }
        kb::draw_box(face, text, 18.0, 12.0, x + check, TAB_Y, w - check, TAB_H, ink);
        if *page == view.page {
            let colour = if locked { sw::surface_border() } else { state_accent() };
            sw::fill_round(face, x + 8.0, TAB_UNDERLINE_Y, w - 16.0, 3.0, 1.5, colour);
        }
        x += w + 4.0;
    }
    let total = view.pages.len();
    let position = format!("{} / {total}", view.index() + 1);
    let px = 16.0;
    let ink = kb::ink_width(&position, px);
    kb::draw_left(
        face,
        &position,
        px,
        11.0,
        ink.max(1.0),
        out_w() as f32 - SIDE - ink,
        TAB_Y,
        TAB_H,
        sw::ink_dim(),
    );
}

fn draw_title(face: &mut UndoFace, view: &ConflictView, lang: Language) {
    let accent = view.accent();
    sw::fill_round(face, SIDE, TITLE_Y + 4.0, 5.0, 24.0, 2.5, accent);
    kb::draw_left(
        face,
        view.page.title(lang),
        26.0,
        16.0,
        out_w() as f32 - 2.0 * SIDE - 180.0,
        SIDE + 16.0,
        TITLE_Y,
        32.0,
        sw::ink(),
    );
    let subtitle = match view.page {
        ConflictPage::All => slot_i18n::t(lang, "device.quick.conflict.same_both").to_string(),
        _ => view
            .page_unit()
            .map(|unit| unit.reason.clone())
            .unwrap_or_default(),
    };
    if !subtitle.is_empty() {
        kb::draw_left(
            face,
            &subtitle,
            16.0,
            11.0,
            out_w() as f32 - 2.0 * SIDE,
            SIDE + 16.0,
            TITLE_Y + 32.0,
            20.0,
            sw::ink_dim(),
        );
    }
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

fn card(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, accent: [u8; 4], frame: bool) {
    let border = if frame { accent } else { sw::surface_border() };
    sw::fill_round(face, x, y, w, h, 12.0, border);
    sw::fill_round(face, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 11.0, sw::surface());
    sw::fill_round(face, x + 2.0, y + 14.0, 4.0, h - 28.0, 2.0, accent);
}

fn draw_all_page(face: &mut UndoFace, view: &ConflictView, lang: Language) {
    for (index, page) in [ConflictPage::State, ConflictPage::Sav].into_iter().enumerate() {
        let y = CONTENT_Y + index as f32 * 132.0;
        let accent = if matches!(page, ConflictPage::State) {
            state_accent()
        } else {
            sav_accent()
        };
        card(face, SIDE, y, card_w(), 118.0, accent, false);
        let Some(unit) = view.unit(page) else {
            kb::draw_box(
                face,
                slot_i18n::t(lang, "device.quick.conflict.off"),
                18.0,
                12.0,
                SIDE + 20.0,
                y,
                200.0,
                118.0,
                sw::ink_dim(),
            );
            continue;
        };
        kb::draw_left(
            face,
            page.tab(lang),
            20.0,
            14.0,
            220.0,
            SIDE + 22.0,
            y + 10.0,
            26.0,
            sw::ink(),
        );
        let text_x = SIDE + 22.0;
        let text_w = card_w() - 250.0;
        kb::draw_left(
            face,
            &unit.cloud_line,
            15.0,
            10.0,
            text_w,
            text_x,
            y + 40.0,
            22.0,
            sw::ink(),
        );
        kb::draw_left(
            face,
            &unit.local_line,
            15.0,
            10.0,
            text_w,
            text_x,
            y + 64.0,
            22.0,
            sw::ink_dim(),
        );
        direction_art(face, SIDE + card_w() - 150.0, y + 16.0, view.direction, accent);
        let label_x = SIDE + card_w() - 190.0;
        kb::draw_box(
            face,
            view.direction.label(lang),
            14.0,
            10.0,
            label_x,
            y + 86.0,
            150.0,
            20.0,
            sw::ink_dim(),
        );
    }
}

fn draw_state_page(face: &mut UndoFace, view: &ConflictView, lang: Language) {
    card(face, SIDE, CONTENT_Y, card_w(), 196.0, state_accent(), true);
    let y = CONTENT_Y;
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.quick.conflict.tab_state"),
        22.0,
        14.0,
        260.0,
        SIDE + 22.0,
        y + 14.0,
        30.0,
        sw::ink(),
    );
    if let Some(unit) = &view.state {
        let text_w = card_w() - 250.0;
        kb::draw_left(
            face,
            &unit.cloud_line,
            17.0,
            11.0,
            text_w,
            SIDE + 22.0,
            y + 58.0,
            26.0,
            sw::ink(),
        );
        kb::draw_left(
            face,
            &unit.local_line,
            17.0,
            11.0,
            text_w,
            SIDE + 22.0,
            y + 92.0,
            26.0,
            sw::ink_dim(),
        );
    } else {
        kb::draw_box(
            face,
            slot_i18n::t(lang, "device.quick.conflict.state_off"),
            17.0,
            11.0,
            SIDE,
            y,
            card_w(),
            196.0,
            sw::ink_dim(),
        );
    }
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.quick.conflict.sync_unit"),
        16.0,
        11.0,
        240.0,
        SIDE + 22.0,
        y + 148.0,
        26.0,
        sw::ink_dim(),
    );
    direction_art(
        face,
        SIDE + card_w() - 150.0,
        y + 30.0,
        view.direction,
        state_accent(),
    );
    kb::draw_box(
        face,
        view.direction.label(lang),
        15.0,
        10.0,
        SIDE + card_w() - 200.0,
        y + 154.0,
        160.0,
        24.0,
        sw::ink_dim(),
    );
}

fn draw_sav_page(face: &mut UndoFace, view: &ConflictView, lang: Language) {
    card(face, SIDE, CONTENT_Y, card_w(), 196.0, sav_accent(), true);
    let y = CONTENT_Y;
    draw_sav_icon(face, SIDE + 24.0, y + 36.0);
    let text_x = SIDE + 172.0;
    let text_w = card_w() - 350.0;
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.quick.conflict.tab_sav"),
        22.0,
        14.0,
        260.0,
        text_x,
        y + 14.0,
        30.0,
        sw::ink(),
    );
    if let Some(unit) = &view.sav {
        kb::draw_left(
            face,
            &unit.cloud_line,
            16.0,
            11.0,
            text_w,
            text_x,
            y + 58.0,
            24.0,
            sw::ink(),
        );
        kb::draw_left(
            face,
            &unit.local_line,
            16.0,
            11.0,
            text_w,
            text_x,
            y + 88.0,
            24.0,
            sw::ink_dim(),
        );
    } else {
        kb::draw_left(
            face,
            slot_i18n::t(lang, "device.quick.conflict.sav_off"),
            16.0,
            11.0,
            text_w,
            text_x,
            y + 74.0,
            26.0,
            sw::ink_dim(),
        );
    }
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.quick.conflict.sync_unit"),
        16.0,
        11.0,
        240.0,
        text_x,
        y + 148.0,
        26.0,
        sw::ink_dim(),
    );
    direction_art(
        face,
        SIDE + card_w() - 150.0,
        y + 30.0,
        view.direction,
        sav_accent(),
    );
    kb::draw_box(
        face,
        view.direction.label(lang),
        15.0,
        10.0,
        SIDE + card_w() - 200.0,
        y + 154.0,
        160.0,
        24.0,
        sw::ink_dim(),
    );
}

/// A rounded `.sav` cartridge tile: a battery icon, `.sav` type and the file
/// count line (the CLI reports files, not bytes).
fn draw_sav_icon(face: &mut UndoFace, x: f32, y: f32) {
    sw::fill_round(face, x, y, 118.0, 124.0, 12.0, [0x0b, 0x3b, 0x34, 0xff]);
    sw::fill_round(face, x + 1.0, y + 1.0, 116.0, 122.0, 11.0, [0x08, 0x2a, 0x26, 0xff]);
    // Battery shell.
    sw::fill_round(face, x + 22.0, y + 18.0, 54.0, 28.0, 5.0, sav_accent());
    sw::fill_round(face, x + 25.0, y + 21.0, 48.0, 22.0, 4.0, [0x08, 0x2a, 0x26, 0xff]);
    sw::fill_round(face, x + 78.0, y + 26.0, 7.0, 12.0, 2.0, sav_accent());
    // Charge bars.
    for i in 0..3 {
        sw::fill_round(
            face,
            x + 30.0 + i as f32 * 14.0,
            y + 25.0,
            10.0,
            14.0,
            2.0,
            sav_accent(),
        );
    }
    kb::draw_box(
        face,
        ".sav",
        20.0,
        13.0,
        x,
        y + 66.0,
        118.0,
        26.0,
        sw::ink(),
    );
    kb::draw_box(
        face,
        "SRAM",
        12.0,
        9.0,
        x,
        y + 92.0,
        118.0,
        20.0,
        sw::ink_dim(),
    );
}

// ---------------------------------------------------------------------------
// Direction hint
// ---------------------------------------------------------------------------

fn draw_hint(face: &mut UndoFace, view: &ConflictView, lang: Language) {
    use crate::plate::{draw_hint_bar, HintCap};
    let mut hints = vec![(
        HintCap::VerticalArrows,
        slot_i18n::t(lang, "device.quick.conflict.key_dir"),
    )];
    if view.tabbed() {
        hints.push((
            HintCap::Arrows,
            slot_i18n::t(lang, "device.quick.conflict.key_page"),
        ));
    }
    hints.push((
        HintCap::Key("A"),
        slot_i18n::t(lang, "device.quick.conflict.key_ok"),
    ));
    hints.push((
        HintCap::Key("B"),
        slot_i18n::t(lang, "device.quick.conflict.key_give_up"),
    ));
    draw_hint_bar(face, SIDE, out_h() as f32 - 46.0, card_w(), &hints);
}

// ---------------------------------------------------------------------------
// Small procedural art: cloud, transfer arrow, battery tile
// ---------------------------------------------------------------------------

fn direction_art(
    face: &mut UndoFace,
    x: f32,
    y: f32,
    direction: ConflictDirection,
    accent: [u8; 4],
) {
    let cx = x + 60.0;
    cloud(face, cx, y + 26.0, 46.0, accent);
    arrow(
        face,
        cx,
        y + 62.0,
        30.0,
        direction.points_up(),
        [sw::ink()[0], sw::ink()[1], sw::ink()[2], 0xff],
    );
}

fn cloud(face: &mut UndoFace, cx: f32, cy: f32, size: f32, colour: [u8; 4]) {
    let r = size * 0.5;
    sw::fill_round(face, cx - r, cy, size, r * 0.85, r * 0.42, colour);
    sw::fill_round(
        face,
        cx - r * 0.78,
        cy - r * 0.55,
        r * 1.05,
        r * 1.0,
        r * 0.5,
        colour,
    );
    sw::fill_round(
        face,
        cx - r * 0.05,
        cy - r * 0.9,
        r * 1.1,
        r * 1.05,
        r * 0.52,
        colour,
    );
    sw::fill_round(
        face,
        cx + r * 0.35,
        cy - r * 0.45,
        r * 0.8,
        r * 0.9,
        r * 0.42,
        colour,
    );
}

/// A straight transfer arrow with a triangular head.  `points_up` flips it.
fn arrow(face: &mut UndoFace, cx: f32, cy: f32, size: f32, points_up: bool, colour: [u8; 4]) {
    let half = size * 0.5;
    let head = size * 0.34;
    let shaft_w = size * 0.18;
    // The transfer travels from the cloud to the cart (download) or back up.
    let dir = if points_up { -1.0 } else { 1.0 };
    let tip_y = cy + dir * half;
    let base_y = tip_y - dir * head;
    let tip = (cx, tip_y);
    let left = (cx - half * 0.72, base_y);
    let right = (cx + half * 0.72, base_y);
    triangle(face, [tip, left, right], colour);
    // The shaft, starting at the cloud side.
    let start_y = cy - dir * half;
    let top = start_y.min(base_y);
    let bottom = start_y.max(base_y);
    sw::fill_round(
        face,
        cx - shaft_w / 2.0,
        top,
        shaft_w,
        bottom - top,
        shaft_w / 2.0,
        colour,
    );
}

fn triangle(face: &mut UndoFace, points: [(f32, f32); 3], colour: [u8; 4]) {
    let min_x = points.iter().map(|p| p.0).fold(f32::MAX, f32::min);
    let max_x = points.iter().map(|p| p.0).fold(f32::MIN, f32::max);
    let min_y = points.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    let max_y = points.iter().map(|p| p.1).fold(f32::MIN, f32::max);
    let x0 = min_x.floor().max(0.0) as u32;
    let y0 = min_y.floor().max(0.0) as u32;
    let x1 = max_x.ceil().min(face.w as f32) as u32;
    let y1 = max_y.ceil().min(face.h as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            let mut hits = 0;
            for sy in 0..2 {
                for sx in 0..2 {
                    let u = px as f32 + (sx as f32 + 0.5) / 2.0;
                    let v = py as f32 + (sy as f32 + 0.5) / 2.0;
                    if inside(points, u, v) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                blend(face, px, py, colour, hits as f32 / 4.0);
            }
        }
    }
}

fn inside(points: [(f32, f32); 3], px: f32, py: f32) -> bool {
    let sign = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        (a.0 - c.0) * (b.1 - c.1) - (b.0 - c.0) * (a.1 - c.1)
    };
    let d1 = sign((px, py), points[0], points[1]);
    let d2 = sign((px, py), points[1], points[2]);
    let d3 = sign((px, py), points[2], points[0]);
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

/// Darken a content rectangle (the locked-page veil, §7.5).
fn veil(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32) {
    let x0 = x.floor().max(0.0) as u32;
    let y0 = y.floor().max(0.0) as u32;
    let x1 = (x + w).ceil().min(face.w as f32) as u32;
    let y1 = (y + h).ceil().min(face.h as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            blend(face, px, py, [0, 0, 0, 255], 0.55);
        }
    }
}

/// A tick mark drawn from two thick segments (the label font has no ✓ glyph).
fn check_mark(face: &mut UndoFace, x: f32, y: f32, size: f32, colour: [u8; 3]) {
    let colour = [colour[0], colour[1], colour[2], 0xff];
    let a = (x, y + size * 0.52);
    let b = (x + size * 0.38, y + size * 0.86);
    let c = (x + size, y + size * 0.16);
    thick_line(face, a, b, size * 0.18, colour);
    thick_line(face, b, c, size * 0.18, colour);
}

fn thick_line(
    face: &mut UndoFace,
    a: (f32, f32),
    b: (f32, f32),
    thickness: f32,
    colour: [u8; 4],
) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = (dx * dx + dy * dy).max(0.0001);
    let min_x = a.0.min(b.0) - thickness;
    let min_y = a.1.min(b.1) - thickness;
    let max_x = a.0.max(b.0) + thickness;
    let max_y = a.1.max(b.1) + thickness;
    let x0 = min_x.floor().max(0.0) as u32;
    let y0 = min_y.floor().max(0.0) as u32;
    let x1 = max_x.ceil().min(face.w as f32) as u32;
    let y1 = max_y.ceil().min(face.h as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            let sx = px as f32 + 0.5;
            let sy = py as f32 + 0.5;
            let t = (((sx - a.0) * dx + (sy - a.1) * dy) / len_sq).clamp(0.0, 1.0);
            let cx = a.0 + t * dx;
            let cy = a.1 + t * dy;
            let dist = ((sx - cx) * (sx - cx) + (sy - cy) * (sy - cy)).sqrt();
            let coverage = (thickness * 0.5 - dist + 0.5).clamp(0.0, 1.0);
            blend(face, px, py, colour, coverage);
        }
    }
}

fn blend(face: &mut UndoFace, x: u32, y: u32, colour: [u8; 4], coverage: f32) {
    if x >= face.w || y >= face.h || coverage <= 0.0 {
        return;
    }
    let at = ((y * face.w + x) * 4) as usize;
    let src = (colour[3] as f32 * coverage.clamp(0.0, 1.0) / 255.0).clamp(0.0, 1.0);
    if src <= 0.0 {
        return;
    }
    let dst = face.rgba[at + 3] as f32 / 255.0;
    let out = src + dst * (1.0 - src);
    if out <= 0.0 {
        return;
    }
    for (offset, channel) in colour.iter().enumerate().take(3) {
        let a = *channel as f32 / 255.0;
        let b = face.rgba[at + offset] as f32 / 255.0;
        face.rgba[at + offset] =
            (((a * src + b * dst * (1.0 - src)) / out) * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    face.rgba[at + 3] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(page: ConflictPage) -> ConflictView {
        let unit = |locked: bool| ConflictUnitView {
            cloud_line: "云端 v7 · RG34XX-A · 10-22 21:03 · 1 个文件".to_string(),
            local_line: "本地 v8 · 本机 · 10-22 21:12 · 1 个文件".to_string(),
            reason: "云端有更新".to_string(),
            locked,
        };
        let n = if matches!(page, ConflictPage::All) { 3 } else { 1 };
        ConflictView {
            pages: match n {
                3 => vec![
                    ConflictPage::All,
                    ConflictPage::State,
                    ConflictPage::Sav,
                ],
                _ => vec![page],
            },
            page,
            direction: ConflictDirection::Download,
            state: Some(unit(false)),
            sav: Some(unit(false)),
            locked_state: false,
            locked_sav: false,
            error: None,
            notice: None,
            syncing: false,
        }
    }

    #[test]
    fn the_page_copy_comes_from_the_project_book() {
        assert_eq!(ConflictPage::All.title(Language::ZhCn), "同步冲突 · 全部");
        assert_eq!(ConflictPage::State.title(Language::ZhCn), "同步冲突 · 即时存档");
        assert_eq!(ConflictPage::Sav.title(Language::ZhCn), "同步冲突 · 电池存档");
        assert_eq!(ConflictPage::State.tab(Language::ZhCn), "即时存档");
        assert_eq!(ConflictDirection::Download.label(Language::ZhCn), "覆盖本地");
        assert_eq!(ConflictDirection::Upload.label(Language::ZhCn), "覆盖云端");
        assert_eq!(locked_text(Language::ZhCn), "✓ 已同步");
        assert!(mixed_hint(Language::ZhCn).contains("即时存档含电池内容"));
    }

    #[test]
    fn a_single_page_hides_the_tab_bar_and_page_number() {
        let single = view(ConflictPage::Sav);
        assert!(!single.tabbed());
        let triple = view(ConflictPage::All);
        assert!(triple.tabbed());
        assert_eq!(triple.index(), 0);
        let mut state_page = triple.clone();
        state_page.page = ConflictPage::State;
        assert_eq!(state_page.index(), 1);
    }

    #[test]
    fn the_all_page_is_locked_when_either_unit_is_locked() {
        let mut all = view(ConflictPage::All);
        assert!(!all.page_locked());
        all.locked_state = true;
        assert!(all.page_locked());
        all.locked_state = false;
        all.locked_sav = true;
        assert!(all.page_locked());
        let mut state = view(ConflictPage::State);
        state.locked_sav = true;
        assert!(
            !state.page_locked(),
            "the state page ignores the sav lock"
        );
        state.locked_state = true;
        assert!(state.page_locked());
    }

    #[test]
    fn the_direction_points_down_to_overwrite_local() {
        assert!(!ConflictDirection::Download.points_up());
        assert!(ConflictDirection::Upload.points_up());
    }
}
