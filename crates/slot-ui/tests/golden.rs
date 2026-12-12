//! Wide（720×480）画幅的金标：把一批 CPU 光栅化的整屏 face 走一遍，
//! 对 RGBA 取 FNV-1a 指纹，和 `tests/golden/wide.faces` 比对。
//!
//! 这是 v1.2.0 屏幕适配的"零回归"底线：画布改成运行期之后，Wide 上的
//! 每一个字节都必须和改之前一样。图形路径（Draw 列表 / GL）另有
//! `crates/slot/tests/canvas_bounds.rs` 兜边界。
//!
//! 有意只收录**不含时钟、不含文件系统、不含随机**的 face，否则金标天天误报。
//!
//! 重新生成：`SLOT_GOLDEN_BLESS=1 cargo test -p slot-ui --test golden`

use std::path::Path;

use slot_store::Platform;
use slot_ui::keyboard;
use slot_ui::{
    about_face, guide, navigation, notice, power_card_face, power_panel_face, power_title_face,
    quick_background_face, quick_title_face, rebuild_count_face, rebuild_title_face, search,
    AboutFields, HintCap,
};
use slot_ui::{Language, UndoFace};

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn hint<'a>(key: &'a str, label: &'a str) -> (HintCap<'a>, &'a str) {
    (HintCap::Key(key), label)
}

fn faces() -> Vec<(&'static str, UndoFace)> {
    let zh = Language::ZhCn;
    let en = Language::EnUs;
    let rows = vec![
        "语言".to_string(),
        "WiFi 连接".to_string(),
        "显示".to_string(),
    ];
    let lines: Vec<String> = (0..12)
        .map(|i| format!("第 {i} 行：这一行用来验证攻略页的折行与行高。"))
        .collect();
    vec![
        ("nav.panel.zh", navigation::panel("设置", &rows, 1, zh)),
        ("nav.panel.en", navigation::panel("Settings", &rows, 1, en)),
        (
            "keyboard.lower",
            keyboard::panel(0, "WiFi 密码", &[hint("A", "确定"), hint("B", "取消")], zh),
        ),
        ("keyboard.upper", keyboard::panel(1, "WiFi 密码", &[], zh)),
        ("keyboard.symbols", keyboard::panel(2, "WiFi 密码", &[], zh)),
        (
            "guide.text",
            guide::page_face("攻略", &lines, 3, 20, 1, 4, zh),
        ),
        ("power.panel", power_panel_face()),
        ("power.card.on", power_card_face(true)),
        ("power.card.off", power_card_face(false)),
        ("power.title", power_title_face(zh)),
        ("quick.background", quick_background_face()),
        ("quick.title", quick_title_face(0, zh)),
        ("rebuild.title", rebuild_title_face("正在重建索引")),
        ("rebuild.count", rebuild_count_face("12 / 48")),
        (
            "notice",
            notice::notice_face("同步失败", "请检查网络连接后重试。", None, zh),
        ),
        (
            "about",
            about_face(
                &AboutFields {
                    serial: "160C4",
                    date: "2026-12-06",
                    dirty: false,
                    device: "Anbernic RG34XX",
                },
                zh,
            ),
        ),
        (
            "search.results",
            search::results_face(
                "mario",
                &[(Platform::Gba, "Super Mario Advance".to_string())],
                0,
                0,
                zh,
            ),
        ),
    ]
}

fn digest() -> String {
    let mut out = String::new();
    for (name, face) in faces() {
        out.push_str(&format!(
            "{name} {}x{} {:016x}\n",
            face.w,
            face.h,
            fnv1a(&face.rgba)
        ));
    }
    out
}

#[test]
fn the_wide_faces_match_the_golden_hashes() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/wide.faces");
    let seen = digest();
    if std::env::var_os("SLOT_GOLDEN_BLESS").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        std::fs::write(&golden, &seen).unwrap();
        eprintln!("golden blessed: {}", golden.display());
        return;
    }
    let want = std::fs::read_to_string(&golden).unwrap_or_else(|e| {
        panic!(
            "{}: {e}（首次生成用 SLOT_GOLDEN_BLESS=1）",
            golden.display()
        )
    });
    assert_eq!(
        seen, want,
        "Wide 画幅的整屏 face 变了：这是零回归红线，先确认不是画布改动造成的"
    );
}

#[test]
fn the_wide_canvas_is_still_the_baseline() {
    assert_eq!(slot_ui::out_w(), 720);
    assert_eq!(slot_ui::out_h(), 480);
}
