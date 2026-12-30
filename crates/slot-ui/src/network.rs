//! The Wi-Fi network menu and the Web-service dialog, both dressed in the
//! shared Nintendo-Switch-inspired style: charcoal ground, a heading band with
//! the red accent, rounded surface cards and a white selected card.
//!
//! [`wifi_panel`] is opaque because it is opened on top of the quick menu;
//! [`web_dialog`] keeps a semi-transparent mask so the shelf stays visible
//! behind the centred dialog.  Only the drawing changed: the switch, auto-off,
//! scan, selection and connection logic all live in the app.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;

use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

/// One network discovered by a scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiEntry {
    pub ssid: String,
    /// Signal strength: a raw bar count of 0..=4, a dBm reading (negative,
    /// typical -30..=-90) or a percentage above 4.  See [`signal_bars`].
    pub signal: i32,
    pub secured: bool,
    /// True for a previously saved network shown above the scan results.
    pub saved: bool,
}

/// One choice dialog laid over the panel: the saved-network manage prompt
/// ("改密码 / 忘记网络 / 取消").  The app owns the strings.
#[derive(Clone, Copy, Debug)]
pub struct WifiPromptView<'a> {
    pub question: &'a str,
    pub choices: &'a [String],
    pub selected: usize,
}

/// Everything the Wi-Fi panel prints.  The app owns the scan results and the
/// selection; the face is only a snapshot.
#[derive(Clone, Debug, Default)]
pub struct WifiPanelView<'a> {
    /// SSID and address of the associated network, if any.
    pub connected: Option<&'a str>,
    /// Activity line such as "正在扫描…" or "选择网络".
    pub status: &'a str,
    /// Last failure, printed in red.
    pub error: Option<&'a str>,
    /// Discovered networks, in scan order.
    pub rows: &'a [WifiEntry],
    /// Index of the first visible network row.
    pub offset: usize,
    /// Absolute selection index: `0` is the Wi-Fi switch, `1` the "auto off"
    /// setting row, `2..=rows.len() + 1` the network rows and `rows.len() + 2`
    /// the manual row.
    pub selected: usize,
    /// True when the trailing slot_i18n::t(lang, "device.quick.wifi.manual") row is what is selected.
    pub manual_row: bool,
    /// Network currently being connected to.
    pub connecting: Option<&'a str>,
    /// Wi-Fi radio currently on: the position of the switch.
    pub radio_on: bool,
    /// Whether the radio state has been read yet.  While false the panel shows
    /// slot_i18n::t(lang, "device.quick.wifi.reading") instead of the settings and the list.
    pub radio_known: bool,
    /// Value printed on the right of the slot_i18n::t(lang, "device.quick.wifi.auto_off") row, e.g. "10 分钟".
    pub auto_off_label: &'a str,
    /// 已保存网络的管理弹窗；`None` = 没开弹窗。
    pub prompt: Option<WifiPromptView<'a>>,
}

const SIDE: f32 = 24.0;
fn card_w() -> f32 {
    out_w() as f32 - 2.0 * SIDE
}
const SWITCH_TOP: f32 = 90.0;
const SWITCH_H: f32 = 54.0;
const AUTO_OFF_TOP: f32 = 154.0;
const AUTO_OFF_H: f32 = 54.0;
const STATUS_TOP: f32 = 216.0;
const STATUS_H: f32 = 24.0;
const LIST_TOP: f32 = 248.0;
const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 6.0;
/// Wide 上一屏的扫描结果行数（方屏更多，见 [`list_rows`]）。
const LIST_ROWS: usize = 3;
fn manual_top() -> f32 {
    LIST_TOP + list_rows() as f32 * (ROW_H + ROW_GAP)
}
/// 页脚提示带顶边：Wide 上 452，方屏贴底。
fn hint_top() -> f32 {
    out_h() as f32 - 28.0
}

/// 一屏能放下的 WiFi 扫描结果行数：Wide 上沿用历史的 3 行，方屏把多出来的
/// 高度分给列表（720×720 是 7 行），页脚提示始终贴底。
pub fn list_rows() -> usize {
    let bottom = hint_top() - 8.0;
    let avail = bottom - LIST_TOP - (ROW_H + ROW_GAP);
    ((avail / (ROW_H + ROW_GAP)).floor() as usize).max(LIST_ROWS)
}
const READING_TOP: f32 = 120.0;
const READING_H: f32 = 64.0;

/// Column anchors inside one network row (screen coordinates).
const SIGNAL_X: f32 = SIDE + 18.0;
const SSID_X: f32 = SIDE + 58.0;
const CONNECTING_X: f32 = SIDE + 350.0;
const CURRENT_X: f32 = SIDE + 450.0;
const LOCK_X: f32 = SIDE + 540.0;

const RAIL_W: f32 = 42.0;
const RAIL_H: f32 = 24.0;
const KNOB: f32 = 20.0;
const RAIL_OFF: [u8; 4] = [0x5a, 0x5a, 0x64, 0xff];

/// Bar count drawn for a signal reading.
///
/// `0..=4` is taken as an already counted number of bars, a negative value as a
/// dBm reading and anything above four as a percentage.  That keeps the panel
/// useful whichever unit the scan backend reports.
pub fn signal_bars(signal: i32) -> usize {
    if (0..=4).contains(&signal) {
        signal as usize
    } else if signal < 0 {
        (((signal + 100).clamp(0, 60)) / 15) as usize
    } else {
        ((signal.clamp(0, 100) as usize) * 4 / 100).min(4)
    }
}

/// The whole Wi-Fi menu: the radio switch, the "auto off" setting, current
/// state, the scan list and the manual-row entry.  The list is hidden while the
/// radio is off or its state is still unknown; the two setting cards stay
/// reachable while the radio is off.
pub fn wifi_panel(view: &WifiPanelView, lang: Language) -> UndoFace {
    let mut face = wifi_panel_base(view, lang);
    // 管理弹窗压在面板上（面板本身不透明，弹窗自带一层 45% 黑底 + 圆角卡）。
    if let Some(prompt) = view.prompt {
        let dialog = crate::service_dialog::service_confirm_face(
            &crate::service_dialog::ServiceConfirmView {
                question: prompt.question,
                choices: prompt.choices,
                selected: prompt.selected,
            },
            lang,
        );
        blit_over(&mut face, &dialog);
    }
    face
}

/// 面板本体（弹窗关掉时看到的就是它）。
fn wifi_panel_base(view: &WifiPanelView, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    heading(&mut face, slot_i18n::t(lang, "device.quick.wifi.title"));

    if !view.radio_known {
        card_at(&mut face, SIDE, READING_TOP, card_w(), READING_H, false);
        kb::draw_box(
            &mut face,
            slot_i18n::t(lang, "device.quick.wifi.reading"),
            24.0,
            16.0,
            SIDE,
            READING_TOP,
            card_w(),
            READING_H,
            sw::ink_dim(),
        );
        hint(&mut face, lang);
        return face;
    }

    switch_row(&mut face, view.radio_on, view.selected == 0);
    auto_off_row(&mut face, view.auto_off_label, view.selected == 1, lang);
    status_card(&mut face, view, lang);

    if !view.radio_on {
        centred_message(&mut face, slot_i18n::t(lang, "device.quick.wifi.off"));
        hint(&mut face, lang);
        return face;
    }
    if view.rows.is_empty() {
        centred_message(&mut face, slot_i18n::t(lang, "device.quick.wifi.none"));
    }
    let take = list_rows();
    let start = if view.rows.len() > take {
        view.offset.min(view.rows.len() - take)
    } else {
        0
    };
    for (i, entry) in view.rows.iter().enumerate().skip(start).take(take) {
        let row = i - start;
        let y = LIST_TOP + row as f32 * (ROW_H + ROW_GAP);
        let selected = !view.manual_row && view.selected == i + 2;
        wifi_row(&mut face, y, entry, selected, view, lang);
    }
    card_at(&mut face, SIDE, manual_top(), card_w(), ROW_H, view.manual_row);
    let manual_ink = if view.manual_row {
        sw::ink_selected()
    } else {
        sw::ink_dim()
    };
    kb::draw_left(
        &mut face,
        slot_i18n::t(lang, "device.quick.wifi.manual"),
        21.0,
        15.0,
        card_w() - 56.0,
        SIDE + 46.0,
        manual_top(),
        ROW_H,
        manual_ink,
    );
    hint(&mut face, lang);
    face
}

/// The Console Flat heading: one hairline and the 30px page title.
fn heading(face: &mut UndoFace, title: &str) {
    kb::fill(face, 28.0, 40.0, out_w() as f32 - 56.0, 1.0, sw::surface_border());
    kb::draw_left(face, title, 30.0, 18.0, 420.0, 32.0, 44.0, 38.0, sw::ink());
}

fn hint(face: &mut UndoFace, lang: Language) {
    // The same cream keycaps as the shelf and quick-menu footers, instead of a
    // dim sentence that read like body copy.
    use crate::plate::{draw_hint_bar, HintCap};
    draw_hint_bar(
        face,
        SIDE,
        hint_top(),
        card_w(),
        &[
            (HintCap::Key("A"), slot_i18n::t(lang, "device.quick.wifi.key_select")),
            (HintCap::Arrows, slot_i18n::t(lang, "device.quick.wifi.key_auto_off")),
            (HintCap::Key("X"), slot_i18n::t(lang, "device.quick.wifi.key_manage")),
            (HintCap::Key("Y"), slot_i18n::t(lang, "device.quick.wifi.key_refresh")),
            (HintCap::Key("B"), slot_i18n::t(lang, "device.quick.wifi.key_back")),
        ],
    );
}

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}

fn accent_ink() -> [u8; 3] {
    sw::accent()
}

/// A Switch-style rounded card: white with a white rim when selected, charcoal
/// surface with a light rim otherwise.
fn card_at(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, selected: bool) {
    if selected {
        sw::fill_round(face, x, y, w, h, 11.0, sw::selected());
        sw::fill_round(face, x - 8.0, y + 12.0, 3.0, 24.0, 2.0, accent());
    }
}

/// The Wi-Fi switch card: label on the left, a track and a white round knob on
/// the right.  The accent track means "on"; the grey track means "off".
fn switch_row(face: &mut UndoFace, on: bool, selected: bool) {
    card_at(face, SIDE, SWITCH_TOP, card_w(), SWITCH_H, selected);
    let ink = if selected { sw::ink_selected() } else { sw::ink() };
    kb::draw_left(
        face,
        "WiFi",
        22.0,
        15.0,
        300.0,
        SIDE + 20.0,
        SWITCH_TOP,
        SWITCH_H,
        ink,
    );
    let rail_x = out_w() as f32 - SIDE - 24.0 - RAIL_W;
    let rail_y = SWITCH_TOP + (SWITCH_H - RAIL_H) / 2.0;
    let track = if on { accent() } else { RAIL_OFF };
    sw::fill_round(face, rail_x, rail_y, RAIL_W, RAIL_H, RAIL_H / 2.0, track);
    let knob_y = rail_y + (RAIL_H - KNOB) / 2.0;
    let knob_x = if on {
        rail_x + RAIL_W - 3.0 - KNOB
    } else {
        rail_x + 3.0
    };
    sw::fill_round(
        face,
        knob_x,
        knob_y,
        KNOB,
        KNOB,
        KNOB / 2.0,
        [0xff, 0xff, 0xff, 0xff],
    );
}

/// The slot_i18n::t(lang, "device.quick.wifi.auto_off") setting card: label on the left, the current choice on
/// the right.  It stays reachable while the radio is off.
fn auto_off_row(face: &mut UndoFace, value: &str, selected: bool, lang: Language) {
    card_at(face, SIDE, AUTO_OFF_TOP, card_w(), AUTO_OFF_H, selected);
    let ink = if selected { sw::ink_selected() } else { sw::ink() };
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.quick.wifi.auto_off"),
        22.0,
        15.0,
        320.0,
        SIDE + 20.0,
        AUTO_OFF_TOP,
        AUTO_OFF_H,
        ink,
    );
    right_text(
        face,
        value,
        16.0,
        12.0,
        280.0,
        out_w() as f32 - SIDE - 20.0,
        AUTO_OFF_TOP,
        AUTO_OFF_H,
        ink,
    );
}

/// Draw one fitted line right-aligned to `right`, clipped to the face.
#[allow(clippy::too_many_arguments)]
fn right_text(
    face: &mut UndoFace,
    text: &str,
    max_px: f32,
    min_px: f32,
    max_w: f32,
    right: f32,
    y: f32,
    h: f32,
    colour: [u8; 3],
) {
    let (line, px) = kb::fit_line(text, max_w, max_px, min_px);
    let ink = kb::ink_width(&line, px);
    let x = (right - ink).max(0.0);
    kb::draw_left(face, &line, px, px, max_w, x, y, h, colour);
}

/// The compressed connection state card: the current network on the first line
/// and the most pressing status (error, connecting or activity) below it.
fn status_card(face: &mut UndoFace, view: &WifiPanelView, lang: Language) {
    let line1 = match view.connected {
        Some(name) => slot_i18n::t_args(lang, "device.quick.wifi.connected", &[("name", name)]),
        None => slot_i18n::t(lang, "device.quick.wifi.not_connected").to_string(),
    };
    let ink1 = if view.connected.is_some() {
        sw::ink()
    } else {
        sw::ink_dim()
    };
    let (text, ink) = if let Some(message) = view.error {
        (slot_i18n::t_args(lang, "device.quick.wifi.error", &[("message", message)]), accent_ink())
    } else if let Some(name) = view.connecting {
        (slot_i18n::t_args(lang, "device.quick.wifi.connecting_to", &[("name", name)]), sw::ink())
    } else if !view.status.is_empty() {
        (slot_i18n::t_args(lang, "device.quick.wifi.status", &[("status", view.status)]), sw::ink_dim())
    } else {
        (line1, ink1)
    };
    kb::draw_left(face, &text, 16.0, 12.0, card_w() - 40.0, SIDE + 12.0, STATUS_TOP, STATUS_H, ink);
}

/// One row message centred over the list area.
fn centred_message(face: &mut UndoFace, text: &str) {
    kb::draw_box(
        face,
        text,
        21.0,
        15.0,
        SIDE,
        LIST_TOP,
        card_w(),
        100.0,
        sw::ink_dim(),
    );
}

fn wifi_row(
    face: &mut UndoFace,
    y: f32,
    entry: &WifiEntry,
    selected: bool,
    view: &WifiPanelView,
    lang: Language,
) {
    let current = is_current(view.connected, &entry.ssid);
    card_at(face, SIDE, y, card_w(), ROW_H, selected);
    // The associated network keeps a red rail of its own, so it reads even
    // while the cursor sits on another row (the focused row already carries the
    // same rail outside its card).
    if current && !selected {
        kb::fill(face, SIDE + 9.0, y + 10.0, 3.0, ROW_H - 20.0, accent());
    }
    let ink = if selected { sw::ink_selected() } else { sw::ink() };
    let dim = if selected {
        [0x55, 0x55, 0x5d]
    } else {
        sw::ink_dim()
    };
    signal_icon(face, SIGNAL_X, y + (ROW_H - 20.0) / 2.0, entry.signal, selected);
    kb::draw_left(
        face,
        &entry.ssid,
        21.0,
        15.0,
        CONNECTING_X - SSID_X - 12.0,
        SSID_X,
        y,
        ROW_H,
        ink,
    );
    if view.connecting == Some(entry.ssid.as_str()) {
        kb::draw_left(
            face,
            slot_i18n::t(lang, "device.quick.wifi.connecting"),
            14.0,
            12.0,
            CURRENT_X - CONNECTING_X - 8.0,
            CONNECTING_X,
            y,
            ROW_H,
            ink,
        );
    }
    if current {
        // A pill instead of a 14 px word: the connected row is the one thing
        // this list has to make obvious at a glance.
        let label = slot_i18n::t(lang, "device.quick.wifi.current");
        let px = 14.0;
        let text_w = kb::ink_width(label, px);
        let pill_h = 22.0;
        let pill_w = (text_w + 24.0).min(LOCK_X - CURRENT_X - 10.0);
        let pill_y = y + (ROW_H - pill_h) / 2.0;
        let (fill, text_ink) = if selected {
            // On the cream capsule the red filled pill stays readable.
            (accent(), [0xff, 0xff, 0xff])
        } else {
            (sw::selected(), sw::ink_selected())
        };
        sw::fill_round(face, CURRENT_X, pill_y, pill_w, pill_h, pill_h / 2.0, fill);
        kb::draw_text(
            face,
            label,
            px,
            CURRENT_X + (pill_w - text_w) / 2.0,
            pill_y + (pill_h - kb::line_height(px)) / 2.0,
            [text_ink[0], text_ink[1], text_ink[2]],
        );
    }
    let lock = if entry.saved {
        slot_i18n::t(lang, "device.quick.wifi.saved")
    } else if entry.secured {
        slot_i18n::t(lang, "device.quick.wifi.secured")
    } else {
        slot_i18n::t(lang, "device.quick.wifi.open")
    };
    right_text(
        face,
        lock,
        14.0,
        12.0,
        110.0,
        SIDE + card_w() - 18.0,
        y,
        ROW_H,
        dim,
    );
}

/// Whether `connected` (an SSID, optionally followed by " · <address>") names
/// this network.
fn is_current(connected: Option<&str>, ssid: &str) -> bool {
    match connected {
        Some(name) => {
            name == ssid
                || name
                    .strip_prefix(ssid)
                    .map(|rest| rest.starts_with(" ·"))
                    .unwrap_or(false)
        }
        None => false,
    }
}

fn signal_icon(face: &mut UndoFace, x: f32, top: f32, signal: i32, selected: bool) {
    let bars = signal_bars(signal);
    let lit = if selected {
        [
            sw::ink_selected()[0],
            sw::ink_selected()[1],
            sw::ink_selected()[2],
            0xff,
        ]
    } else {
        [sw::ink()[0], sw::ink()[1], sw::ink()[2], 0xff]
    };
    let dim = if selected {
        [0x9a, 0x9a, 0x9a, 0xff]
    } else {
        [0x4c, 0x51, 0x60, 0xff]
    };
    for (i, height) in [8.0_f32, 12.0, 16.0, 20.0].into_iter().enumerate() {
        let colour = if i < bars { lit } else { dim };
        kb::fill(
            face,
            x + i as f32 * 9.0,
            top + 20.0 - height,
            6.0,
            height,
            colour,
        );
    }
}

const DIALOG_W: f32 = 612.0;
const DIALOG_H: f32 = 300.0;

/// The Web-service dialog over a semi-transparent mask: a rounded Switch-style
/// card with the slot_i18n::t(lang, "device.quick.web.title") heading, the service state, the address and the
/// hint.  `error` wins over `url`; both `None` draws the "starting…" state.
pub fn web_dialog(url: Option<&str>, error: Option<&str>, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), [0, 0, 0, 0]);
    kb::fill(
        &mut face,
        0.0,
        0.0,
        out_w() as f32,
        out_h() as f32,
        [0, 0, 0, 168],
    );

    let x = ((out_w() as f32 - DIALOG_W) / 2.0).round();
    let y = ((out_h() as f32 - DIALOG_H) / 2.0).round();
    sw::fill_round(
        &mut face,
        x,
        y,
        DIALOG_W,
        DIALOG_H,
        sw::DIALOG_RADIUS,
        sw::surface_border(),
    );
    sw::fill_round(
        &mut face,
        x + 1.0,
        y + 1.0,
        DIALOG_W - 2.0,
        DIALOG_H - 2.0,
        (sw::DIALOG_RADIUS - 1.0).max(0.0),
        sw::surface(),
    );
    kb::draw_left(
        &mut face,
        slot_i18n::t(lang, "device.quick.web.title"),
        30.0,
        18.0,
        DIALOG_W - 64.0,
        x + 24.0,
        y + 20.0,
        44.0,
        sw::ink(),
    );

    match (url, error) {
        (_, Some(message)) => {
            kb::draw_left(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.failed"),
                22.0,
                14.0,
                DIALOG_W - 48.0,
                x + 24.0,
                y + 74.0,
                30.0,
                sw::accent(),
            );
            kb::draw_wrapped(
                &mut face,
                message,
                20.0,
                14.0,
                x + 24.0,
                y + 110.0,
                DIALOG_W - 48.0,
                92.0,
                3,
                sw::ink(),
            );
            kb::draw_box(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.back"),
                18.0,
                13.0,
                x + 24.0,
                y + 240.0,
                DIALOG_W - 48.0,
                34.0,
                sw::ink_dim(),
            );
        }
        (Some(url), None) => {
            kb::draw_left(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.running"),
                22.0,
                14.0,
                DIALOG_W - 48.0,
                x + 24.0,
                y + 74.0,
                30.0,
                sw::ink_dim(),
            );
            kb::draw_box(
                &mut face,
                url,
                34.0,
                18.0,
                x + 32.0,
                y + 110.0,
                DIALOG_W - 64.0,
                54.0,
                sw::ink(),
            );
            kb::draw_wrapped(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.address_hint"),
                17.0,
                13.0,
                x + 32.0,
                y + 174.0,
                DIALOG_W - 64.0,
                76.0,
                3,
                sw::ink_dim(),
            );
        }
        (None, None) => {
            kb::draw_left(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.starting"),
                22.0,
                14.0,
                DIALOG_W - 48.0,
                x + 24.0,
                y + 88.0,
                32.0,
                sw::ink_dim(),
            );
            kb::draw_box(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.wait"),
                22.0,
                14.0,
                x + 24.0,
                y + 138.0,
                DIALOG_W - 48.0,
                48.0,
                sw::ink_dim(),
            );
            kb::draw_box(
                &mut face,
                slot_i18n::t(lang, "device.quick.web.cancel"),
                18.0,
                13.0,
                x + 24.0,
                y + 240.0,
                DIALOG_W - 48.0,
                34.0,
                sw::ink_dim(),
            );
        }
    }
    face
}

/// Exit confirmation shown when B is pressed on the Web address popup.
/// The two choices keep the modal identical whether the server was opened
/// manually or auto-started in the background.
pub fn web_exit_confirm(selected: usize, lang: Language) -> UndoFace {
    let choices = [
        slot_i18n::t(lang, "device.quick.web.exit_close").to_string(),
        slot_i18n::t(lang, "device.quick.web.exit_background").to_string(),
    ];
    crate::service_dialog::service_confirm_face(
        &crate::service_dialog::ServiceConfirmView {
            question: slot_i18n::t(lang, "device.quick.web.exit_question"),
            choices: &choices,
            selected,
        },
        lang,
    )
}


/// 把一张带透明度的贴图叠到面板上（弹窗用）。
fn blit_over(dst: &mut UndoFace, src: &UndoFace) {
    if src.w != dst.w || src.h != dst.h {
        return;
    }
    for (d, s) in dst.rgba.chunks_exact_mut(4).zip(src.rgba.chunks_exact(4)) {
        let a = s[3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            d.copy_from_slice(s);
            continue;
        }
        let inv = 255 - a;
        for c in 0..3 {
            d[c] = ((s[c] as u32 * a + d[c] as u32 * inv + 127) / 255) as u8;
        }
        d[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{out_h, with_canvas, Canvas};

    /// 方屏上列表多放几行、手动行贴着提示；Wide/640 的数值一个像素不动。
    #[test]
    fn the_wifi_list_grows_on_a_square_canvas() {
        with_canvas(Canvas::WIDE, || {
            assert_eq!(list_rows(), 3);
            assert!((manual_top() - 398.0).abs() < 0.1, "{}", manual_top());
            assert!((hint_top() - 452.0).abs() < 0.1, "{}", hint_top());
        });
        with_canvas(Canvas::STANDARD, || assert_eq!(list_rows(), 3));
        with_canvas(Canvas::SQUARE, || {
            assert_eq!(list_rows(), 7);
            assert!(
                manual_top() + ROW_H < hint_top(),
                "the manual row runs into the footer"
            );
            assert!(hint_top() + 28.0 <= out_h() as f32 + 0.5);
        });
    }
}
