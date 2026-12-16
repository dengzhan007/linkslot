//! App-level 三画幅边界护栏（续）：街机主界面。
//!
//! 街机界面是"柜子 + 右栏"的整块构图，448 高的柜子与右栏的卡槽卡都按 720x480 手摆坐标。
//! 这条用例把 App 直接推进 `Phase::Arcade`，确认右栏（卡槽卡 / 邻居 / 滚动条）跟着画布
//! 偏移走，而不是留在屏幕中间压住选中封面。

mod common;

use common::{boot, clocked};
use slot_gfx::{Canvas, Draw};

fn rect_of(item: &Draw) -> Option<(f32, f32, f32, f32)> {
    match *item {
        Draw::Rect { x, y, w, h, .. } => Some((x, y, w, h)),
        Draw::Tex { x, y, w, h, .. } => Some((x, y, w, h)),
        Draw::Turned { x, y, w, h, .. } => Some((x, y, w, h)),
        Draw::Game | Draw::Glow | Draw::Shot { .. } => None,
    }
}

/// 一张最小的街机卡：平台包记录 + DAT + 一个 zip。
fn arcade_root() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let write = |rel: &str, bytes: &[u8]| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    write("Games/Arcade/tmnt.zip", b"PK\x03\x04 fake rom");
    write(
        "System/linkSlot/cores/fbneo/fbneo_libretro.so",
        b"\x7fELF fake fbneo",
    );
    write(
        "linkSlot/Config/packs/installed.json",
        br#"[{"id":"arcade-neogeo","kind":"platform","name":"Arcade","version":"1.0.0",
             "installed_at":1700000000,"platforms":["arcade"],"cores":["fbneo"],"files":[]}]"#,
    );
    write(
        "System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade.dat.json",
        br#"{"schema":1,"platform":"arcade","generated_from":{"dat":"test","version":"1"},
             "sets":[{"set":"tmnt","title":"Teenage Mutant Ninja Turtles","system":"Konami",
                      "year":"1989","players":4,"orientation":"horizontal","parent":"",
                      "is_bios":false}]}"#,
    );
    d
}

/// 卡槽卡的矩形：`slot_ui::cabinet::Rect::new(348.0, 320.0 + tall_offset(), 364.0, 108.0)`。
fn cart_card(out: &[Draw]) -> Option<(f32, f32, f32, f32)> {
    out.iter().filter_map(rect_of).find(|(_, _, w, h)| {
        (w - 364.0).abs() < 0.5 && (h - 108.0).abs() < 0.5
    })
}

#[test]
fn the_arcade_right_column_follows_the_canvas_offset() {
    let d = arcade_root();
    clocked(d.path());
    let mut app = boot(d.path());
    // 书架选中柜子后 `update` 会切进街机主界面。
    app.update(0.05);

    for canvas in Canvas::ALL {
        let mut out = Vec::new();
        slot_ui::with_canvas(canvas, || app.draw(&mut out));
        let Some((x, y, _, _)) = cart_card(&out) else {
            panic!("{canvas}: 没找到街机卡槽卡，界面没进街机相位？");
        };
        let oy = ((canvas.h() as f32 - 480.0) * 0.5).max(0.0);
        assert!(
            (x - 348.0).abs() < 0.5 && (y - (320.0 + oy)).abs() < 0.5,
            "{canvas}: 卡槽卡应在 (348, {})，实际 ({x}, {y})",
            320.0 + oy
        );
        // 卡槽卡不越出画布底边（它 108 高）。
        assert!(y + 108.0 <= canvas.h() as f32 + 8.0, "{canvas}: 卡槽卡出界");
    }
}
