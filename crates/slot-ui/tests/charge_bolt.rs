//! The status bar has to say "charging": a bolt in its reserved slot, left of
//! the gauge, whenever the battery reports it is on the charger.

use slot_gfx::TexId;
use slot_model::{Battery, Charge};
use slot_ui::{draw_gauge, gauge_width, Draw, Printed, BOLT_PX, GAUGE_H, GAUGE_W};

fn battery(charge: Charge) -> Battery {
    Battery {
        percent: 62,
        charge,
    }
}

fn drawn(charge: Charge) -> Vec<Draw> {
    let mut out = Vec::new();
    draw_gauge(
        600.0,
        13.0,
        Some(battery(charge)),
        Printed::default(),
        Some(TexId::from_raw(7)),
        &mut out,
    );
    out
}

fn gauge_x(out: &[Draw]) -> f32 {
    // The gauge is the only thing drawn as rects (the bolt is a texture), so its
    // left rail is the leftmost rect.
    out.iter()
        .filter_map(|draw| match draw {
            Draw::Rect { x, .. } => Some(*x),
            _ => None,
        })
        .min_by(|a, b| a.partial_cmp(b).unwrap())
        .expect("no gauge shell")
}

#[test]
fn a_charging_battery_shows_a_bolt_and_a_discharging_one_does_not() {
    let charging = drawn(Charge::Charging);
    let bolt = charging.iter().find_map(|draw| match draw {
        Draw::Tex { x, y, w, h, tex, .. } if *tex == TexId::from_raw(7) => Some((*x, *y, *w, *h)),
        _ => None,
    });
    let (x, y, w, h) = bolt.expect("the charging bolt was not drawn");
    assert!((w - 12.0).abs() < 0.01 && (h - 12.0).abs() < 0.01, "{w}x{h}");
    // Centred on the gauge's own centre line.
    let gauge_centre = 13.0 + GAUGE_H / 2.0;
    assert!(
        (y + h / 2.0 - gauge_centre).abs() < 0.01,
        "bolt centre {} vs gauge centre {gauge_centre}",
        y + h / 2.0
    );
    assert!((x - 600.0).abs() < 0.01, "the bolt is not in its slot");

    assert!(
        !drawn(Charge::Discharging)
            .iter()
            .any(|draw| matches!(draw, Draw::Tex { .. })),
        "a discharging battery drew a bolt"
    );
    // Full-but-plugged-in still counts as charging.
    assert!(drawn(Charge::Full)
        .iter()
        .any(|draw| matches!(draw, Draw::Tex { .. })));
}

#[test]
fn the_gauge_starts_after_the_bolt_slot_in_every_state() {
    let plugged = gauge_x(&drawn(Charge::Charging));
    let unplugged = gauge_x(&drawn(Charge::Discharging));
    assert!(
        (plugged - unplugged).abs() < 0.01,
        "the gauge moved when the charger was plugged in: {plugged} vs {unplugged}"
    );
    assert!(
        plugged > 600.0,
        "the gauge overlaps the bolt slot: {plugged}"
    );
}

#[test]
fn the_bolt_never_leaves_the_reported_width() {
    // The reserved slot is part of the width the status bar right-aligns by.
    let plain = gauge_width(Printed::default());
    assert!(
        plain >= 12.0 + 5.0 + GAUGE_W,
        "gauge_width forgot the bolt slot: {plain}"
    );
    let _ = BOLT_PX;
}
