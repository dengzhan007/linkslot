use slot_i18n::Language;
use slot_ui::{hint_face, HINT_EDGE, HINT_GAP, OUT_W};

#[test]
fn the_arcade_legend_fits_on_one_row() {
    let lang = Language::ZhCn;
    let left = [
        ("B", slot_i18n::t(lang, "device.app.common.back")),
        ("L1/R1", slot_i18n::t(lang, "device.app.arcade.select_boards")),
        ("A", slot_i18n::t(lang, "device.app.arcade.legend_insert")),
        ("Y", slot_i18n::t(lang, "device.app.common.favorite")),
        ("START", slot_i18n::t(lang, "device.app.arcade.legend_service")),
    ];
    let mut x = 24.0f32;
    for (key, label) in left {
        let face = hint_face(key, label);
        println!("{key} {label}: {} px", face.w);
        x += (face.w as f32 - HINT_EDGE as f32) + HINT_GAP;
    }
    let end = x - HINT_GAP;
    println!("left group ends at {end:.0}");

    let right = hint_face("", slot_i18n::t(lang, "device.app.arcade.free_play"));
    let right_start = OUT_W as f32 - 24.0 - (right.w as f32 - HINT_EDGE as f32);
    println!("free play starts at {right_start:.0}");
    assert!(
        end + 8.0 <= right_start,
        "the arcade legend overlaps FREE PLAY: left ends at {end}, right starts at {right_start}"
    );
}
