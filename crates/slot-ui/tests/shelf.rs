use slot_model::{Battery, Charge};
use slot_store::{Cart, Platform};
use slot_ui::{
    bt_face, cart_box, draw_shelf_legend, drop_to_clear, gauge_width, hint_face, label_colour,
    rest_y, wifi_face, Draw, GbShell, Printed, Shelf, StatusBar, TexId, BT_PX, CART_W, GAUGE_H,
    GB_CART_H, GB_CART_W, HINT_H, OUT_W, STATUS_H, STATUS_MARGIN, WIFI_PX,
};

fn shelf_with(n: usize) -> Shelf {
    Shelf::new(
        (0..n)
            .map(|i| Cart {
                platform: Platform::Gba,
                stem: format!("Game {i}"),
                rom: format!("Games/GBA/Game {i}.gba").into(),
                label: None,
                code: String::new(),
                shell: None,
                title: format!("GAME {i}"),
                model: Default::default(),
                front: None,
            })
            .collect(),
    )
}

/// The row's boxes in screen order.  The row draws the selected cart last so
/// it stays in front, so tests that talk about "left / middle / right" have
/// to sort by x instead of trusting the draw order.
fn placed(s: &Shelf) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
    let mut row: Vec<(f32, f32)> = out
        .iter()
        .map(|d| match *d {
            Draw::Rect { x, w, .. } => (x, w),
            Draw::Tex { x, w, .. } => (x, w),
            Draw::Turned { x, w, .. } => (x, w),
            Draw::Game | Draw::Glow | Draw::Shot { .. } => (0.0, OUT_W as f32),
        })
        .collect();
    row.sort_by(|a, b| a.0.total_cmp(&b.0));
    row
}

fn xw(d: &Draw) -> (f32, f32) {
    match *d {
        Draw::Rect { x, w, .. } | Draw::Tex { x, w, .. } | Draw::Turned { x, w, .. } => (x, w),
        Draw::Game | Draw::Glow | Draw::Shot { .. } => (0.0, OUT_W as f32),
    }
}

fn settle(s: &mut Shelf) {
    for _ in 0..600 {
        s.update(1.0 / 60.0);
    }
}

/// Which cart each drawn box belongs to, in screen order (left to right).
fn drawn_cart_indices(out: &[Draw]) -> Vec<usize> {
    let keys: Vec<[u8; 3]> = (0..16)
        .map(|i| label_colour(&format!("Game {i}")))
        .collect();
    let mut row: Vec<(f32, usize)> = out
        .iter()
        .map(|d| {
            let Draw::Rect { x, colour, .. } = d else {
                panic!("a cart with no face should draw as a rect");
            };
            let rgb = [0, 1, 2].map(|c| (colour[c] * 255.0).round() as u8);
            let index = keys
                .iter()
                .position(|k| *k == rgb)
                .unwrap_or_else(|| panic!("quad {rgb:?} belongs to no cart"));
            (*x, index)
        })
        .collect();
    row.sort_by(|a, b| a.0.total_cmp(&b.0));
    row.into_iter().map(|(_, index)| index).collect()
}

/// A GB cart beside an Advance one is narrower but sits at its own centre
/// distance, so the two overlap; the selected cartridge has to be the one in
/// front.
#[test]
fn the_selected_cart_is_drawn_on_top_of_its_neighbours() {
    let cart = |platform: Platform, stem: &str| Cart {
        platform,
        stem: stem.to_string(),
        rom: format!("Games/{}/{stem}.gba", platform.dir_name()).into(),
        label: None,
        code: String::new(),
        shell: None,
        title: stem.to_uppercase(),
        model: Default::default(),
        front: None,
    };
    let mut s = Shelf::new(vec![
        cart(Platform::Gba, "Advance"),
        cart(Platform::Gb, "Brick"),
        cart(Platform::Gba, "Other"),
    ]);
    let faces: Vec<TexId> = (0..3).map(|i| TexId::from_raw(400 + i)).collect();
    s.set_faces(faces.clone());

    let mut out = Vec::new();
    s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
    let rect = |tex: TexId| {
        out.iter().find_map(|d| match *d {
            Draw::Tex { x, w, tex: t, .. } if t == tex => Some((x, w)),
            _ => None,
        })
    };
    let at = |tex: TexId| {
        out.iter()
            .position(|d| matches!(*d, Draw::Tex { tex: t, .. } if t == tex))
    };

    let (cx, cw) = rect(faces[0]).expect("no selected face");
    let (rx, rw) = rect(faces[1]).expect("no right neighbour face");
    assert!(
        (cx + cw) > rx,
        "the fixture does not overlap: selected ends at {}, neighbour starts at {}",
        cx + cw,
        rx
    );
    assert!(
        at(faces[0]) > at(faces[1]),
        "the selected cartridge was drawn before its neighbour"
    );
    let _ = rw;
}

#[test]
fn the_shelf_wraps_at_both_ends() {
    let mut s = shelf_with(4);
    s.left();
    assert_eq!(
        s.index, 3,
        "going left from the first cart should reach the last"
    );
    s.right();
    assert_eq!(
        s.index, 0,
        "going right from the last cart should reach the first"
    );
}

#[test]
fn wrapping_animates_one_step_not_the_long_way_back() {
    let mut s = shelf_with(8);
    for _ in 0..7 {
        s.right();
    }
    settle(&mut s);
    let before = s.scroll;
    s.right();
    let travel = (s.scroll_target() - before).abs();
    assert!(
        travel < 1.5,
        "the spring is travelling {travel} slots to move one"
    );
}

#[test]
fn a_settled_wrap_still_lands_on_the_selected_cart() {
    let mut s = shelf_with(5);
    s.left();
    settle(&mut s);
    assert_eq!(s.index, 4);
    assert!(
        (s.scroll.rem_euclid(5.0) - 4.0).abs() < 0.01,
        "scroll {} did not settle",
        s.scroll
    );
}

#[test]
fn the_neighbour_of_the_last_cart_is_the_first() {
    let s = shelf_with(4);
    assert_eq!(
        s.cart_at_offset(-1),
        Some(3),
        "left of the first is the last"
    );
    assert_eq!(s.cart_at_offset(1), Some(1));
}

#[test]
fn no_cart_is_drawn_twice_in_a_settled_row_of_three_or_more() {
    for n in [3usize, 4, 7] {
        let s = shelf_with(n);
        let mut out = Vec::new();
        s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
        let drawn = drawn_cart_indices(&out);
        let mut uniq = drawn.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(drawn.len(), uniq.len(), "{n} carts: one is on screen twice");
    }
}

#[test]
fn one_cart_stands_alone_in_the_middle() {
    let s = shelf_with(1);
    let row = placed(&s);
    assert_eq!(row.len(), 1, "a lone cart is not alone on the row");
    let (x, w) = row[0];
    assert!((w - CART_W as f32).abs() < 0.5, "the lone cart is {w} wide");
    let centre = x + w / 2.0;
    assert!(
        (centre - 360.0).abs() < 0.5,
        "the lone cart sits at {centre}"
    );
}

#[test]
fn two_carts_repeat_around_the_ring() {
    let mut s = shelf_with(2);
    settle(&mut s);
    let mut out = Vec::new();
    s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
    assert_eq!(
        drawn_cart_indices(&out),
        vec![1, 0, 1],
        "a row of two is not the other cart, the selection, the other cart again"
    );
    let row = placed(&s);
    let centres: Vec<f32> = row.iter().map(|(x, w)| x + w / 2.0).collect();
    assert!(
        (centres[1] - 360.0).abs() < 0.5,
        "the selected cart sits at {}, not the middle of the screen",
        centres[1]
    );
    for (a, b) in [(centres[0], centres[1]), (centres[1], centres[2])] {
        assert!(
            (b - a - CART_W as f32).abs() < 0.5,
            "the row is {} apart rather than one pitch",
            b - a
        );
    }
    assert!(
        (row[0].1 - row[2].1).abs() < 0.01,
        "the two images of one cart came out at different sizes: {} and {}",
        row[0].1,
        row[2].1
    );
}

#[test]
fn a_press_slides_the_row_rather_than_redrawing_it() {
    let occupied = |s: &Shelf| {
        let mut out = Vec::new();
        s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
        let which = drawn_cart_indices(&out);
        let mut row: Vec<(i64, usize)> = out
            .iter()
            .zip(which)
            .map(|(d, i)| {
                let (x, w) = xw(d);
                (((x + w / 2.0 - 360.0) / 240.0 * 1000.0).round() as i64, i)
            })
            .collect();
        row.sort();
        row
    };
    for n in [2usize, 3, 4, 5, 10] {
        for (name, press) in [
            ("right", Shelf::right as fn(&mut Shelf)),
            ("left", Shelf::left as fn(&mut Shelf)),
        ] {
            let mut s = shelf_with(n);
            settle(&mut s);
            let before = occupied(&s);
            press(&mut s);
            assert_eq!(
                occupied(&s),
                before,
                "{n} carts: the {name} press redrew the row instead of moving it"
            );
        }
    }
}

#[test]
fn a_row_travels_the_way_it_was_pressed() {
    for n in [2usize, 3, 4, 5, 10] {
        for (name, press, way) in [
            ("right", Shelf::right as fn(&mut Shelf), 1.0f32),
            ("left", Shelf::left as fn(&mut Shelf), -1.0),
        ] {
            let mut s = shelf_with(n);
            s.select(if way > 0.0 { n - 1 } else { 0 });
            settle(&mut s);
            let mut aim = s.scroll_target();
            for tap in 0..2 * n {
                press(&mut s);
                let sent = s.scroll_target();
                assert!(
                    (sent - aim - way).abs() < 0.01,
                    "{n} carts, tap {tap} {name}: the row was sent {} from {aim}, not one slot \
                     {name}",
                    sent - aim
                );
                assert_eq!(
                    (sent - s.scroll).signum(),
                    way,
                    "{n} carts, tap {tap} {name}: the row is travelling the other way"
                );
                aim = sent;
                for _ in 0..4 {
                    s.update(1.0 / 60.0);
                }
                assert_eq!(
                    s.scroll_target(),
                    sent,
                    "{n} carts, tap {tap} {name}: the row changed its mind in mid flight"
                );
            }
        }
    }
}

#[test]
fn a_held_scroll_never_travels_against_the_button() {
    for n in [2usize, 3, 4, 5, 10] {
        for (name, hold, way) in [
            ("right", Shelf::hold_right as fn(&mut Shelf, u64), 1.0f32),
            ("left", Shelf::hold_left as fn(&mut Shelf, u64), -1.0),
        ] {
            let mut s = shelf_with(n);
            s.select(if way > 0.0 { n - 1 } else { 0 });
            hold(&mut s, 0);
            let mut was = s.scroll;
            for f in 1..120u64 {
                s.tick(f * 1000 / 60);
                s.update(1.0 / 60.0);
                assert!(
                    (s.scroll - was) * way >= -1e-4,
                    "{n} carts, held {name}: the row travelled {} at frame {f}",
                    s.scroll - was
                );
                was = s.scroll;
            }
            let gone = (s.scroll - (if way > 0.0 { n - 1 } else { 0 }) as f32) * way;
            assert!(
                gone > 14.0,
                "{n} carts, held {name}: two seconds of holding moved the row {gone} pitches"
            );
        }
    }
}

#[test]
fn the_shelf_says_where_its_selected_cart_stands() {
    for n in [1usize, 2, 3, 5] {
        for frames in [0usize, 1, 2, 3, 5, 8, 13, 400] {
            let mut s = shelf_with(n);
            settle(&mut s);
            s.right();
            for _ in 0..frames {
                s.update(1.0 / 60.0);
            }
            let stem = s.carts[s.index].stem.clone();
            let mut whole = Vec::new();
            s.draw_row(None, 0.0, 0.0, 1.0, &mut whole);
            let mut without = Vec::new();
            s.draw_row(Some(&stem), 0.0, 0.0, 1.0, &mut without);
            let dropped: Vec<(f32, f32)> = whole
                .iter()
                .map(xw)
                .filter(|q| !without.iter().map(xw).any(|k| k == *q))
                .collect();
            if n != 2 || frames == 400 {
                assert_eq!(
                    dropped.len(),
                    1,
                    "{n} carts, {frames} frames in: the row drew {} images of its selection",
                    dropped.len()
                );
            }
            let (said_x, scale) = s.selected_at();
            let said = (said_x, CART_W as f32 * scale);
            assert!(
                dropped
                    .iter()
                    .any(|(x, w)| (x - said.0).abs() < 0.01 && (w - said.1).abs() < 0.01),
                "{n} carts, {frames} frames in: the shelf says its selection is at {said:?} and \
                 the row drew it at {dropped:?}"
            );
        }
    }
}

#[test]
fn a_row_of_three_or_more_is_centred_on_its_selection() {
    for n in [3usize, 4, 7] {
        let mut s = shelf_with(n);
        s.right();
        settle(&mut s);
        let (x, w) = placed(&s)
            .into_iter()
            .fold((0.0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        let centre = x + w / 2.0;
        assert!(
            (centre - 360.0).abs() < 0.5,
            "{n} carts: the selected cart sits at {centre}"
        );
    }
}

#[test]
fn shelf_scroll_settles_on_the_selected_index() {
    let mut s = shelf_with(5);
    s.right();
    s.right();
    for _ in 0..600 {
        s.update(1.0 / 60.0);
    }
    assert!(
        (s.scroll - 2.0).abs() < 0.01,
        "scroll {} did not settle",
        s.scroll
    );
}

#[test]
fn scroll_never_overshoots_the_cart_it_lands_on() {
    let mut s = shelf_with(5);
    s.right();
    for _ in 0..600 {
        s.update(1.0 / 60.0);
        assert!(s.scroll <= 1.0 + 1e-4, "overshot to {}", s.scroll);
    }
}

#[test]
fn an_empty_shelf_is_inert() {
    let mut s = shelf_with(0);
    s.right();
    s.left();
    assert_eq!(s.index, 0);
    s.update(1.0 / 60.0);
    assert!(placed(&s).is_empty());
}

#[test]
fn the_selected_cart_is_centred_and_full_size() {
    let mut s = shelf_with(5);
    s.right();
    s.right();
    settle(&mut s);
    let (x, w) = placed(&s)
        .into_iter()
        .fold((0.0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
    assert!((w - CART_W as f32).abs() < 0.5, "selected cart is {w} wide");
    let centre = x + w / 2.0;
    assert!(
        (centre - 360.0).abs() < 0.5,
        "selected cart centre is {centre}"
    );
}

#[test]
fn holding_a_direction_repeats_after_a_delay() {
    let mut s = shelf_with(6);
    s.hold_right(0);
    assert_eq!(s.index, 1, "the first press did not move");
    s.tick(399);
    assert_eq!(s.index, 1, "it repeated before the delay");
    s.tick(400);
    assert_eq!(s.index, 2, "it never repeated");
    s.tick(510);
    assert_eq!(s.index, 3);
    s.release_right();
    s.tick(2_000);
    assert_eq!(s.index, 3, "it kept repeating after release");
}

#[test]
fn a_held_direction_winds_down_to_a_floor() {
    let mut s = shelf_with(40);
    s.hold_right(0);
    assert_eq!(s.index, 1, "the first press did not move");

    let mut at = 400;
    for (rate, want) in [(110, 2), (85, 3), (65, 4), (50, 5)] {
        s.tick(at - 1);
        assert_eq!(s.index, want - 1, "it repeated early on its way to {want}");
        s.tick(at);
        assert_eq!(s.index, want, "it never repeated into {want}");
        at += rate;
    }

    for want in 6..=9 {
        s.tick(at - 1);
        assert_eq!(s.index, want - 1, "the floor gave way before {want}");
        s.tick(at);
        assert_eq!(s.index, want, "the floor stopped repeating at {want}");
        at += 50;
    }
}

#[test]
fn a_new_press_starts_the_repeat_over_at_the_slow_rate() {
    let mut s = shelf_with(40);
    s.hold_right(0);
    let mut at = 400;
    for rate in [110, 85, 65] {
        s.tick(at);
        at += rate;
    }
    assert_eq!(s.index, 4, "the hold did not wind down as expected");

    s.release_right();
    s.hold_right(at);
    assert_eq!(s.index, 5, "the fresh press did not move");
    s.tick(at + 400 - 1);
    assert_eq!(s.index, 5, "the fresh press repeated before the full delay");
    s.tick(at + 400);
    assert_eq!(s.index, 6, "the fresh press never repeated");
    s.tick(at + 400 + 110 - 1);
    assert_eq!(s.index, 6, "the fresh press kept the old hold's fast rate");
}

#[test]
fn the_other_direction_letting_go_does_not_stop_the_repeat() {
    let mut s = shelf_with(6);
    s.hold_right(0);
    s.release_left();
    s.tick(400);
    assert_eq!(s.index, 2, "releasing left stopped a held right");
}

fn spans(out: &[Draw]) -> Vec<(f32, f32, f32)> {
    out.iter()
        .filter_map(|d| match *d {
            Draw::Rect { x, y, w, .. } | Draw::Tex { x, y, w, .. } => Some((x, y, x + w)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_header_prints_the_clock_at_the_left_margin() {
    let clock = Printed {
        face: None,
        w: 40,
        h: 24,
    };
    let mut out = Vec::new();
    StatusBar {
        clock,
        ..StatusBar::default()
    }
    .draw(&mut out);
    let (x, y, right) = *spans(&out).last().expect("no clock printed");
    assert_eq!(x, STATUS_MARGIN, "the clock does not start at the margin");
    assert_eq!(right - x, 40.0, "the clock lost its width");
    assert_eq!(
        y,
        (STATUS_H - HINT_H as f32) / 2.0,
        "the clock is not centred in the header"
    );
}

#[test]
fn the_header_ends_the_battery_at_the_right_margin() {
    let percent = Printed {
        face: None,
        w: 30,
        h: 24,
    };
    let mut out = Vec::new();
    StatusBar {
        battery: Some(Battery {
            percent: 68,
            charge: Charge::Discharging,
        }),
        percent,
        ..StatusBar::default()
    }
    .draw(&mut out);
    let items: Vec<(f32, f32)> = spans(&out)
        .into_iter()
        .filter(|(x, _, right)| *right - *x < OUT_W as f32)
        .map(|(x, _, right)| (x, right))
        .collect();
    let leftmost = items.iter().map(|(a, _)| *a).fold(f32::MAX, f32::min);
    let rightmost = items.iter().map(|(_, b)| *b).fold(0.0, f32::max);
    // The bolt slot is reserved even while discharging, so the ink starts a
    // little after the cluster's left edge; the percent text ends flush.
    let cluster_x = OUT_W as f32 - STATUS_MARGIN - gauge_width(percent);
    assert!(
        leftmost >= cluster_x && leftmost < cluster_x + 40.0,
        "the battery cluster starts at {leftmost}, not around {cluster_x}"
    );
    assert_eq!(
        rightmost,
        OUT_W as f32 - STATUS_MARGIN,
        "the battery does not end at the right margin"
    );
}

#[test]
fn the_wifi_icon_sits_left_of_the_battery_and_dims_when_off() {
    let battery = Battery {
        percent: 68,
        charge: Charge::Charging,
    };
    let percent = Printed {
        face: None,
        w: 30,
        h: 24,
    };
    let wifi = (TexId::from_raw(7), WIFI_PX as u32, WIFI_PX as u32);
    let mut out = Vec::new();
    StatusBar {
        battery: Some(battery),
        percent,
        wifi: Some(wifi),
        wifi_on: true,
        ..StatusBar::default()
    }
    .draw(&mut out);
    let (wx, ww, alpha) = out
        .iter()
        .find_map(|d| match *d {
            Draw::Tex {
                x, w, tex, alpha, ..
            } if tex == wifi.0 => Some((x, w, alpha)),
            _ => None,
        })
        .expect("no Wi-Fi icon drawn");
    let battery_x = OUT_W as f32 - STATUS_MARGIN - gauge_width(percent);
    assert!(
        wx + ww <= battery_x,
        "the Wi-Fi icon overlaps the battery cluster"
    );
    assert_eq!(alpha, 1.0, "a connected Wi-Fi icon was dimmed");

    let mut off = Vec::new();
    StatusBar {
        battery: Some(battery),
        percent,
        wifi: Some(wifi),
        wifi_on: false,
        ..StatusBar::default()
    }
    .draw(&mut off);
    let alpha = off
        .iter()
        .find_map(|d| match *d {
            Draw::Tex { tex, alpha, .. } if tex == wifi.0 => Some(alpha),
            _ => None,
        })
        .expect("no Wi-Fi icon drawn when off");
    assert!(alpha < 1.0, "a disconnected Wi-Fi icon stayed bright");
}

#[test]
fn the_legend_hugs_both_case_margins() {
    let seen = |w: u32| w - 2;
    let left = [(TexId::from_raw(1), 60u32)];
    let right = [(TexId::from_raw(2), 80u32)];
    let mut out = Vec::new();
    draw_shelf_legend(&left, &right, &mut out);
    let items = spans(&out);
    assert_eq!(items.len(), 2, "expected one hint per side: {items:?}");
    assert_eq!(
        items[0].0, STATUS_MARGIN,
        "the left hint is not at the margin"
    );
    assert_eq!(
        items[1].0 + seen(80) as f32,
        OUT_W as f32 - STATUS_MARGIN,
        "the right hint does not end at the right margin"
    );
}

#[test]
fn the_legend_stays_out_of_the_cart_bay() {
    let left =
        [hint_face("Y", "长按同步"), hint_face("X", "检索")].map(|f| (TexId::from_raw(1), f.w));
    let right = [hint_face("A", "长按重新开始游戏")].map(|f| (TexId::from_raw(2), f.w));
    let mut out = Vec::new();
    draw_shelf_legend(&left, &right, &mut out);
    for (x, _y, right) in spans(&out) {
        assert!(
            right <= 224.0 || x >= 496.0,
            "a legend hint runs from {x} to {right}, across the cart bay at 224..496"
        );
    }
}

#[test]
fn the_wifi_face_draws_a_visible_icon() {
    let face = wifi_face(WIFI_PX, [0xf5, 0xf2, 0xef]);
    assert_eq!((face.w, face.h), (WIFI_PX as u32, WIFI_PX as u32));
    assert_eq!(face.rgba.len(), (face.w * face.h * 4) as usize);
    assert!(
        face.rgba.chunks_exact(4).any(|p| p[3] > 0),
        "the Wi-Fi icon is blank"
    );
}

/// 状态栏的 Wi-Fi 图标要和电池表对齐：条里按 36 px 居中、菜单页按电池表中心
/// 线居中，两处都不能靠"固定 y + 图形自己偏下"凑。
#[test]
fn the_wifi_icon_lines_up_with_the_battery_in_both_bars() {
    let (tex, w, h) = (TexId::from_raw(77), WIFI_PX as u32, WIFI_PX as u32);
    let bar = StatusBar {
        battery: Some(Battery {
            percent: 80,
            charge: Charge::Charging,
        }),
        wifi: Some((tex, w, h)),
        wifi_on: true,
        ..StatusBar::default()
    };

    let icon_centre = |bar: &StatusBar, compact: bool| {
        let mut out = Vec::new();
        if compact {
            bar.draw_compact(&mut out);
        } else {
            bar.draw(&mut out);
        }
        out.iter()
            .find_map(|draw| match draw {
                Draw::Tex { y, h: th, .. } if *th == h as f32 => Some(*y + th / 2.0),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no Wi-Fi icon (compact: {compact})"))
    };

    // Menu page: the gauge sits at y + 7, so its centre line is 22.
    let compact = icon_centre(&bar, true);
    let compact_gauge = 10.0 + 7.0 + GAUGE_H / 2.0;
    assert!(
        (compact - compact_gauge).abs() <= 1.0,
        "compact bar: icon centre {compact} vs gauge centre {compact_gauge}"
    );

    // Shelf bar: both are centred in the 36 px band.
    let icon = icon_centre(&bar, false);
    let shelf_gauge = (STATUS_H - GAUGE_H) / 2.0 + GAUGE_H / 2.0;
    assert!(
        (icon - shelf_gauge).abs() <= 1.0,
        "shelf bar: icon centre {icon} vs gauge centre {shelf_gauge}"
    );
    let band_centre = STATUS_H / 2.0;
    assert!(
        (icon - band_centre).abs() <= 1.0,
        "the shelf icon is not centred in its band: {icon} vs {band_centre}"
    );
}

/// 状态栏按纹理高度居中，所以图形本身必须在格子里居中：只要墨迹中心比格子
/// 中心低 2 px，图标在 36 px 的条里就会明显偏低（贴电池那一侧）。
#[test]
fn the_wifi_icon_sits_centred_in_its_own_face() {
    for px in [WIFI_PX, 18.0, WIFI_PX * 0.8] {
        let face = wifi_face(px, [0xf5, 0xf2, 0xef]);
        let mut top = None;
        let mut bottom = 0;
        for y in 0..face.h {
            if (0..face.w).any(|x| face.rgba[((y * face.w + x) * 4 + 3) as usize] > 8) {
                top.get_or_insert(y);
                bottom = y;
            }
        }
        let top = top.expect("blank icon");
        let ink = (top as f32 + bottom as f32) / 2.0;
        let centre = (face.h as f32 - 1.0) / 2.0;
        assert!(
            (ink - centre).abs() <= 1.0,
            "the Wi-Fi ink at {px}px is centred at {ink}, the face at {centre}"
        );
    }
}

#[test]
fn the_bluetooth_face_draws_a_visible_centred_icon() {
    let face = bt_face(BT_PX, [0xf5, 0xf2, 0xef]);
    assert_eq!((face.w, face.h), (BT_PX as u32, BT_PX as u32));
    let mut top = None;
    let mut bottom = 0;
    for y in 0..face.h {
        if (0..face.w).any(|x| face.rgba[((y * face.w + x) * 4 + 3) as usize] > 8) {
            top.get_or_insert(y);
            bottom = y;
        }
    }
    let top = top.expect("the Bluetooth icon is blank");
    let ink = (top as f32 + bottom as f32) / 2.0;
    let centre = (face.h as f32 - 1.0) / 2.0;
    assert!(
        (ink - centre).abs() <= 1.5,
        "the Bluetooth ink is centred at {ink}, the face at {centre}"
    );
}

#[test]
fn the_bluetooth_icon_appears_only_while_on_and_left_of_wifi() {
    let battery = Battery {
        percent: 68,
        charge: Charge::Charging,
    };
    let percent = Printed {
        face: None,
        w: 30,
        h: 24,
    };
    let wifi = (TexId::from_raw(7), WIFI_PX as u32, WIFI_PX as u32);
    let bt = (TexId::from_raw(8), BT_PX as u32, BT_PX as u32);
    let bar = |bt_on: bool| StatusBar {
        battery: Some(battery),
        percent,
        wifi: Some(wifi),
        wifi_on: false,
        bt: Some(bt),
        bt_on,
        ..StatusBar::default()
    };
    let spans = |bar: &StatusBar, compact: bool| {
        let mut out = Vec::new();
        if compact {
            bar.draw_compact(&mut out);
        } else {
            bar.draw(&mut out);
        }
        out
    };

    for compact in [false, true] {
        let out = spans(&bar(true), compact);
        let wifi_draws: Vec<_> = out
            .iter()
            .filter_map(|d| match *d {
                Draw::Tex { x, tex, .. } if tex == wifi.0 => Some(x),
                _ => None,
            })
            .collect();
        assert_eq!(
            wifi_draws.len(),
            1,
            "Wi-Fi drawn twice (compact: {compact})"
        );
        let (bt_x, bt_alpha) = out
            .iter()
            .find_map(|d| match *d {
                Draw::Tex { x, tex, alpha, .. } if tex == bt.0 => Some((x, alpha)),
                _ => None,
            })
            .expect("Bluetooth icon missing while on");
        assert!(
            bt_x + BT_PX <= wifi_draws[0],
            "the Bluetooth icon overlaps Wi-Fi (compact: {compact})"
        );
        assert_eq!(bt_alpha, 1.0, "the Bluetooth icon is dim");

        let off = spans(&bar(false), compact);
        assert!(
            !off.iter()
                .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == bt.0)),
            "the Bluetooth icon is still drawn while off (compact: {compact})"
        );
    }
}

#[test]
fn the_game_menu_corner_has_the_clock_and_battery_but_no_status_icons() {
    let clock = Printed {
        face: Some(TexId::from_raw(21)),
        w: 48,
        h: HINT_H,
    };
    let percent = Printed {
        face: Some(TexId::from_raw(22)),
        w: 30,
        h: HINT_H,
    };
    let battery = Battery {
        percent: 68,
        charge: Charge::Discharging,
    };
    let bar = StatusBar {
        clock,
        battery: Some(battery),
        percent,
        wifi: Some((TexId::from_raw(7), WIFI_PX as u32, WIFI_PX as u32)),
        wifi_on: true,
        bt: Some((TexId::from_raw(8), BT_PX as u32, BT_PX as u32)),
        bt_on: true,
        ..StatusBar::default()
    };
    let mut out = Vec::new();
    bar.draw_corner(&mut out);

    let (clock_x, clock_y) = out
        .iter()
        .find_map(|d| match *d {
            Draw::Tex { x, y, tex, .. } if tex == clock.face.unwrap() => Some((x, y)),
            _ => None,
        })
        .expect("the menu corner has no clock");
    let battery_x = OUT_W as f32 - STATUS_MARGIN - gauge_width(percent);
    assert_eq!(clock_x, STATUS_MARGIN, "the clock did not use the shelf margin");
    assert_eq!(
        clock_y,
        (STATUS_H - HINT_H as f32) / 2.0,
        "the clock did not use the shelf baseline"
    );
    assert!(
        clock_x + clock.w as f32 <= battery_x,
        "the clock overlaps the battery cluster"
    );
    assert!(
        out.iter().any(|d| matches!(*d, Draw::Rect { .. })),
        "the battery gauge did not draw"
    );
    assert!(
        !out.iter().any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == TexId::from_raw(7) || tex == TexId::from_raw(8))),
        "the menu corner must not add Wi-Fi/Bluetooth icons"
    );
}

#[test]
fn a_refusal_moves_the_carts_and_leaves_the_device_where_it_is() {
    let s = shelf_with(3);
    let (mut still, mut shaken) = (Vec::new(), Vec::new());
    s.draw(0.0, &mut still);
    s.draw(9.0, &mut shaken);
    assert_eq!(still.len(), shaken.len(), "the shake changed the row");
    let mut row = Vec::new();
    s.draw_row(None, 0.0, 0.0, 1.0, &mut row);
    let carts = row.len();
    assert!(
        carts > 0 && carts < still.len(),
        "{carts} of {}",
        still.len()
    );
    for (i, (a, b)) in still.iter().zip(&shaken).enumerate() {
        let ((ax, _), (bx, _)) = (xw(a), xw(b));
        if i < carts {
            assert!((bx - ax - 9.0).abs() < 0.01, "a cart stood still");
        } else {
            assert_eq!(ax, bx, "the device moved with the carts");
        }
    }
}

#[test]
fn carts_past_the_edges_of_the_row_are_not_drawn() {
    let mut s = shelf_with(30);
    for _ in 0..8 {
        s.right();
    }
    settle(&mut s);
    let n = placed(&s).len();
    assert!(n > 1, "only {n} carts drawn, the neighbours should peek in");
    assert!(n <= 5, "{n} carts drawn into a 720 px row");
}

#[test]
fn the_neighbours_peek_in_from_both_edges() {
    let s = shelf_with(5);
    let mut out = Vec::new();
    s.draw(0.0, &mut out);
    let mut spans = cart_spans(&out);
    spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    assert_eq!(spans.len(), 3, "expected three carts, got {}", spans.len());
    let (left, mid, right) = (spans[0], spans[1], spans[2]);
    assert!(
        mid.0 >= 0.0 && mid.1 <= OUT_W as f32,
        "the selected cart runs off screen at {mid:?}"
    );
    assert!(
        left.0 < 0.0 && left.1 > 20.0,
        "the left neighbour is not peeking in: {left:?}"
    );
    assert!(
        right.1 > OUT_W as f32 && right.0 < OUT_W as f32 - 20.0,
        "the right neighbour is not peeking in: {right:?}"
    );
}

fn cart_spans(out: &[Draw]) -> Vec<(f32, f32)> {
    out.iter()
        .filter_map(|d| match *d {
            Draw::Rect { x, w, h, .. }
            | Draw::Tex { x, w, h, .. }
            | Draw::Turned { x, w, h, .. } => (h > 60.0).then_some((x, x + w)),
            Draw::Game | Draw::Glow | Draw::Shot { .. } => None,
        })
        .filter(|(x0, x1)| *x1 > 0.0 && *x0 < OUT_W as f32)
        .collect()
}

#[test]
fn the_row_parts_for_the_cart_going_in() {
    let s = shelf_with(5);
    let at = |recede: f32| {
        let mut out = Vec::new();
        s.draw_row(Some("Game 0"), 0.0, recede, 1.0, &mut out);
        out
    };
    let start = at(0.0);
    let part = at(0.5);
    assert_eq!(start.len(), part.len(), "a cart left the row early");

    let centre = OUT_W as f32 / 2.0;
    for (a, b) in start.iter().zip(&part) {
        let (ax, aw) = xw(a);
        let (bx, _) = xw(b);
        let side = (ax + aw / 2.0) - centre;
        assert!(
            (bx - ax).signum() == side.signum(),
            "a cart at {ax} moved to {bx}, which is towards the slot, not away from it"
        );
        assert!((bx - ax).abs() > 1.0, "the cart at {ax} did not move");
    }
    assert!(
        at(1.0).is_empty(),
        "the row is still on screen with the cart seated"
    );
}

#[test]
fn dim_darkens_a_side_carts_face_and_not_the_black_under_it() {
    let mut s = shelf_with(3);
    let shadow = TexId::from_raw(99);
    s.set_shadow(shadow);
    let side = TexId::from_raw(11);
    s.set_faces(vec![TexId::from_raw(10), side, TexId::from_raw(12)]);
    let drawn = |dim: f32| {
        let mut out = Vec::new();
        s.draw_row(Some("Game 0"), 0.0, 0.3, dim, &mut out);
        let (x, face) = out
            .iter()
            .find_map(|d| match *d {
                Draw::Tex { x, tex, alpha, .. } if tex == side => Some((x, alpha)),
                _ => None,
            })
            .expect("the side cart is not drawn");
        let under = out
            .iter()
            .find_map(|d| match *d {
                Draw::Tex {
                    x: at, tex, alpha, ..
                } if tex == shadow && at == x => Some(alpha),
                _ => None,
            })
            .expect("nothing is drawn under the side cart");
        (face, under)
    };
    let (face, under) = drawn(1.0);
    let (dimmed, dimmed_under) = drawn(0.5);
    assert!(
        (dimmed - face * 0.5).abs() < 1e-6,
        "the face went from {face} to {dimmed} at half dim"
    );
    assert_eq!(
        dimmed_under, under,
        "the black under the side cart changed with the dim"
    );
}

fn gb_shelf_with(n: usize) -> Shelf {
    Shelf::new(
        (0..n)
            .map(|i| Cart {
                platform: Platform::Gb,
                stem: format!("Pak {i}"),
                rom: format!("Games/GB/Pak {i}.gb").into(),
                label: None,
                code: String::new(),
                shell: None,
                title: format!("PAK {i}"),
                model: Default::default(),
                front: None,
            })
            .collect(),
    )
}

#[test]
fn the_row_draws_a_game_boy_pak_at_its_own_height() {
    let mut s = gb_shelf_with(3);
    settle(&mut s);
    s.set_faces((0..3).map(|i| TexId::from_raw(20 + i)).collect());
    let mut out = Vec::new();
    s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
    let (h, y) = out
        .iter()
        .find_map(|d| match *d {
            Draw::Tex { y, w, h, .. } if (w - GB_CART_W as f32).abs() < 0.01 => Some((h, y)),
            _ => None,
        })
        .expect("no cart is drawn at full size");
    assert_eq!(h, GB_CART_H as f32, "the pak was drawn at the GBA height");
    assert_eq!(
        y,
        rest_y(GB_CART_H as f32),
        "the pak is not centred on the carousel"
    );
}

#[test]
fn a_game_boy_row_backs_its_carts_with_the_game_boy_shadow() {
    let mut s = gb_shelf_with(3);
    settle(&mut s);
    s.set_faces((0..3).map(|i| TexId::from_raw(20 + i)).collect());
    let gba = TexId::from_raw(98);
    s.set_shadow(gba);
    let drawn = |s: &Shelf| {
        let mut out = Vec::new();
        s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
        out
    };
    assert!(
        !drawn(&s)
            .iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == gba)),
        "the GBA silhouette was stretched under a Game Boy pak"
    );
    let gb = TexId::from_raw(97);
    s.set_gb_shadow(GbShell::Notched, gb);
    assert!(
        drawn(&s)
            .iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == gb)),
        "nothing backs the dimmed paks once their own shadow is uploaded"
    );
}

#[test]
fn a_colour_pak_and_a_grey_one_are_backed_by_their_own_shells() {
    let d = tempfile::tempdir().expect("tempdir");
    let games = d.path().join("Games/GB");
    std::fs::create_dir_all(&games).expect("create games dir");
    let carts: Vec<Cart> = [("Grey", 0x00u8), ("Clear", 0xc0)]
        .iter()
        .map(|(stem, cgb)| {
            let mut rom = vec![0u8; 0x150];
            rom[0x143] = *cgb;
            let path = games.join(format!("{stem}.gb"));
            std::fs::write(&path, rom).expect("write rom");
            Cart {
                platform: Platform::Gb,
                stem: (*stem).into(),
                rom: path,
                label: None,
                code: String::new(),
                shell: None,
                title: (*stem).to_uppercase(),
                model: Default::default(),
                front: None,
            }
        })
        .collect();

    let notched = TexId::from_raw(90);
    let rounded = TexId::from_raw(91);
    for (selected, neighbour_shell) in [(0usize, rounded), (1, notched)] {
        let mut s = Shelf::new(carts.clone());
        s.select(selected);
        settle(&mut s);
        s.set_faces(vec![TexId::from_raw(20), TexId::from_raw(21)]);
        s.set_gb_shadow(GbShell::Notched, notched);
        s.set_gb_shadow(GbShell::Rounded, rounded);
        let mut out = Vec::new();
        s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
        let backings: Vec<TexId> = out
            .iter()
            .filter_map(|d| match *d {
                Draw::Tex { tex, .. } if tex == notched || tex == rounded => Some(tex),
                _ => None,
            })
            .collect();
        assert_eq!(
            backings,
            vec![neighbour_shell; 2],
            "with the {} pak selected, its neighbour was backed by the wrong shell",
            carts[selected].stem
        );
    }
}

#[test]
fn a_cart_pushed_onto_the_row_draws_rather_than_stopping_the_device() {
    let mut s = gb_shelf_with(2);
    let gb = TexId::from_raw(97);
    let gba = TexId::from_raw(98);
    s.set_shadow(gba);
    s.set_gb_shadow(GbShell::Notched, gb);
    settle(&mut s);
    let backed = |s: &Shelf| {
        let mut out = Vec::new();
        s.draw_row(None, 0.0, 0.0, 1.0, &mut out);
        out.iter()
            .filter(|d| matches!(**d, Draw::Tex { tex, .. } if tex == gb || tex == gba))
            .count()
    };
    assert_eq!(backed(&s), 2, "the neighbour was not backed to begin with");

    s.carts.push(Cart {
        platform: Platform::Gb,
        stem: "Pushed".into(),
        rom: "Games/GB/Pushed.gb".into(),
        label: None,
        code: String::new(),
        shell: None,
        title: "PUSHED".into(),
        model: Default::default(),
        front: None,
    });
    settle(&mut s);
    assert_eq!(
        backed(&s),
        2,
        "the row holding a cart the shells never heard of did not draw both its neighbours"
    );
}

/// The transfer room's header ends at 116; this is the same clearance the app
/// asks for (card bottom + 8 px of air).
const ROOM_CLEAR: f32 = 124.0;

#[test]
fn a_tall_cart_is_the_one_that_needs_the_room_lift() {
    let gb = drop_to_clear(Platform::Gb, ROOM_CLEAR);
    let fc = drop_to_clear(Platform::Fc, ROOM_CLEAR);
    let sfc = drop_to_clear(Platform::Sfc, ROOM_CLEAR);
    let md = drop_to_clear(Platform::Md, ROOM_CLEAR);
    assert!(
        gb > fc && fc > sfc && sfc > md && md > 0.0,
        "the room lift does not follow the cassette heights: {gb}, {fc}, {sfc}, {md}"
    );
    assert_eq!(
        drop_to_clear(Platform::Gba, ROOM_CLEAR),
        0.0,
        "the room moved an Advance cartridge that already clears the header"
    );

    let gb_h = cart_box(Platform::Gb).1 as f32;
    assert!(
        (rest_y(gb_h) + gb - ROOM_CLEAR).abs() < 0.01,
        "the Game Boy pak still reaches the room header"
    );
}

#[test]
fn a_room_lift_drops_the_whole_row_by_the_same_amount() {
    let mut s = gb_shelf_with(3);
    settle(&mut s);
    s.set_faces((0..3).map(|i| TexId::from_raw(20 + i)).collect());
    let boxes = |lift: f32| {
        let mut out = Vec::new();
        s.draw_row_lifted(None, 0.0, 0.0, 1.0, lift, &mut out);
        out.iter()
            .filter_map(|d| match *d {
                Draw::Tex { x, y, w, h, .. } => Some((x, y, w, h)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let plain = boxes(0.0);
    let lifted = boxes(40.0);
    assert_eq!(
        plain.len(),
        lifted.len(),
        "the room lift changed how many cartridges are on the row"
    );
    for (flat, down) in plain.iter().zip(lifted.iter()) {
        assert_eq!(flat.0, down.0, "the room lift moved a cartridge sideways");
        assert_eq!(flat.2, down.2, "the room lift resized a cartridge");
        assert!(
            (down.1 - (flat.1 + 40.0)).abs() < 0.01,
            "a cartridge did not drop with the row: {} against {}",
            down.1,
            flat.1
        );
    }

    let (_, y, _, _) = s.selected_rect_lifted(40.0).expect("no selection");
    let (_, plain_y, _, _) = s.selected_rect().expect("no selection");
    assert!(
        (y - (plain_y + 40.0)).abs() < 0.01,
        "the selected box did not follow the lifted row"
    );
}
