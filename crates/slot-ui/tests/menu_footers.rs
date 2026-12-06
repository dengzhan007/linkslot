//! The menu footers are keycap bars now, not dim sentences: the Wi-Fi screen is
//! the reference, and the rest share the same `draw_hint_bar`.

use slot_i18n::Language;
use slot_ui::network::{wifi_panel, WifiEntry, WifiPanelView};
use slot_ui::{draw_hint_bar, HintCap};

fn bright(face: &slot_ui::UndoFace, x: u32, y: u32, w: u32, h: u32) -> usize {
    let mut count = 0;
    for row in y..(y + h).min(face.h) {
        for col in x..(x + w).min(face.w) {
            let at = ((row * face.w + col) * 4) as usize;
            let px = &face.rgba[at..at + 4];
            if px[0] >= 0xE0 && px[1] >= 0xDC && px[2] >= 0xD4 {
                count += 1;
            }
        }
    }
    count
}

fn entry(ssid: &str, signal: i32) -> WifiEntry {
    WifiEntry {
        ssid: ssid.to_string(),
        signal,
        secured: true,
        saved: true,
    }
}

#[test]
fn the_wifi_footer_is_a_keycap_bar() {
    let rows = [entry("HomeWiFi", 82), entry("Neighbour-5G", 47)];
    let view = WifiPanelView {
        connected: Some("HomeWiFi"),
        status: "已连接",
        error: None,
        rows: &rows,
        offset: 0,
        selected: 0,
        manual_row: false,
        connecting: None,
        radio_on: true,
        radio_known: true,
        auto_off_label: "10 分钟",
        prompt: None,
    };
    let face = wifi_panel(&view, Language::ZhCn);
    // The old footer was one dim sentence (#8E8E96-ish): no cream pixels at all.
    // A row of five keycaps gives hundreds.
    let caps = bright(&face, 24, 450, 672, 26);
    assert!(
        caps > 500,
        "the Wi-Fi footer has no keycap bar ({caps} bright pixels)"
    );
}

#[test]
fn the_hint_bar_shrinks_to_fit_and_stays_inside() {
    let mut face = slot_ui::UndoFace {
        rgba: vec![0u8; 200 * 40 * 4],
        w: 200,
        h: 40,
    };
    draw_hint_bar(
        &mut face,
        0.0,
        8.0,
        200.0,
        &[
            (HintCap::Key("A"), "开关/选择"),
            (HintCap::Arrows, "自动关闭"),
            (HintCap::Key("X"), "改密码"),
            (HintCap::Key("Y"), "刷新"),
            (HintCap::Key("B"), "返回"),
        ],
    );
    // Everything the bar drew lives inside the row it was given.
    let drawn = face
        .rgba
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, px)| px[3] != 0)
        .map(|(i, _)| i as u32 % 200)
        .max()
        .unwrap_or(0);
    assert!(
        drawn < 200,
        "the bar overflowed its width: right edge {drawn}"
    );
    let lit = bright(&face, 0, 0, 200, 40);
    assert!(
        lit > 300,
        "the fitted bar lost its keycaps ({lit} bright pixels)"
    );
}

/// The on-screen keyboard ends in the same bar instead of a dim sentence.
#[test]
fn the_keyboard_footer_is_a_keycap_bar() {
    use slot_ui::{HintCap, Language};
    let hints: Vec<(HintCap<'static>, &str)> = vec![
        (HintCap::Key("A"), "输入"),
        (HintCap::Key("B"), "删除"),
        (HintCap::Key("Y"), "切换布局"),
        (HintCap::Key("START"), "确定"),
        (HintCap::Key("X"), "取消"),
    ];
    let face = slot_ui::keyboard::panel(0, "WiFi 密码", &hints, Language::ZhCn);
    // The keyboard spends its bottom 52 px on the footer (428..480).
    let caps = bright(&face, 24, 430, 672, 40);
    assert!(
        caps > 400,
        "the keyboard footer has no keycap bar ({caps} bright pixels)"
    );
}

/// The ↕ keycap used to rasterise two private-use glyphs at 8 px; they merged
/// into one dark smudge, so the hint read as an empty box.  It is drawn now.
#[test]
fn the_vertical_dpad_cap_shows_two_separate_arrows() {
    let face = slot_ui::vertical_arrows_hint_face("选择");
    let dark_row = |y: u32| {
        (0..20.min(face.w)).any(|x| {
            let at = ((y * face.w + x) * 4) as usize;
            face.rgba[at] < 0x60
        })
    };
    // The 20 px cap is vertically centred in the 24 px hint row.
    let top = (face.h - 20) / 2;
    assert!(
        dark_row(top + 4) && dark_row(top + 6),
        "the up arrow is missing"
    );
    assert!(
        dark_row(top + 14) && dark_row(top + 16),
        "the down arrow is missing"
    );
    assert!(
        !dark_row(top + 10) && !dark_row(top + 11),
        "the two arrows merged into one shape"
    );
    // ...and the cap behind them is still the cream keycap.
    let at = (((top + 10) * face.w + 2) * 4) as usize;
    assert!(face.rgba[at] > 0xE0, "the keycap fill is not cream");
}

/// 热点频段 used to end in three dim text labels; it is a keycap bar now.
#[test]
fn the_hotspot_band_footer_is_a_keycap_bar() {
    let face = slot_ui::navigation::band_menu(0, 1, true, slot_ui::Language::ZhCn);
    let caps = bright(&face, 24, 420, 672, 40);
    assert!(
        caps > 400,
        "the band footer has no keycap bar ({caps} bright pixels)"
    );
}

/// 关于 closed with a grey pill holding "B / M 返回"; both pages draw a keycap
/// instead now.
#[test]
fn the_about_footer_uses_keycaps_for_b_and_m() {
    let fields = slot_ui::AboutFields {
        serial: "ABCDEF0",
        date: "2026-11-29 00:10",
        dirty: false,
        device: "RG34XX",
    };
    let face = slot_ui::about_face(&fields, slot_ui::Language::ZhCn);
    // The right-hand close hint sits at x=470..692, y=426..450.
    let close = bright(&face, 470, 426, 222, 26);
    assert!(
        close > 200,
        "the B/M close hint is not a keycap ({close} bright pixels)"
    );
    // The A / 长按 A hints on the left are keycaps too.
    let left = bright(&face, 160, 426, 320, 26);
    assert!(
        left > 200,
        "the A hints are not keycaps ({left} bright pixels)"
    );
}

/// 传输内容 (the cart-transfer content chooser) and the shared list panel used
/// to end in loose dim labels; both are keycap bars now.
#[test]
fn the_transfer_and_panel_footers_are_keycap_bars() {
    let content = slot_ui::navigation::transfer_content_menu(0, 2, slot_ui::Language::ZhCn);
    let caps = bright(&content, 24, 420, 672, 40);
    assert!(
        caps > 400,
        "the transfer content footer has no keycaps ({caps})"
    );

    let rows = vec!["无限命".to_string(), "满金币".to_string()];
    let panel = slot_ui::navigation::panel("金手指", &rows, 0, slot_ui::Language::ZhCn);
    let caps = bright(&panel, 24, 420, 672, 40);
    assert!(caps > 400, "the list panel footer has no keycaps ({caps})");

    // The empty list keeps a bar too, so the screen still shows how to leave.
    let empty = slot_ui::navigation::panel("即时存档", &[], 0, slot_ui::Language::ZhCn);
    let caps = bright(&empty, 24, 420, 672, 40);
    assert!(caps > 150, "the empty panel footer has no keycaps ({caps})");
}

#[test]
fn an_empty_bar_draws_nothing() {
    let mut face = slot_ui::UndoFace {
        rgba: vec![0u8; 64 * 32 * 4],
        w: 64,
        h: 32,
    };
    draw_hint_bar(&mut face, 0.0, 0.0, 64.0, &[]);
    assert!(
        face.rgba.iter().all(|b| *b == 0),
        "an empty bar painted pixels"
    );
}
