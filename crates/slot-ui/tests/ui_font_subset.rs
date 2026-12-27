//! The embedded `slot-ui` face is the narrow source/translation subset: every
//! fixed UI string still has a glyph, while arbitrary dynamic title glyphs are
//! only supplied later by the card's full face.

use std::collections::BTreeSet;
use std::path::PathBuf;

const FULL: &[u8] = include_bytes!("../assets/SlotSimplifiedChinese.ttf");

fn label_font() -> &'static fontdue::Font {
    slot_ui::text::label_font().expect("embedded label font")
}

fn full_font() -> fontdue::Font {
    fontdue::Font::from_bytes(
        FULL.to_vec(),
        fontdue::FontSettings {
            load_substitutions: false,
            ..fontdue::FontSettings::default()
        },
    )
    .expect("full source face")
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_embedded_face_covers_ascii_punctuation_and_fixed_ui_text() {
    let font = label_font();
    for ch in (0x20u32..0x7F).filter_map(char::from_u32) {
        if ch == ' ' {
            continue;
        }
        assert!(font.has_glyph(ch), "printable ASCII {ch:?} is missing");
    }
    let mut wanted = [0x89C9u32, 0x8010, 0x7834, 0x9B42, 0x6708, 0x221A]
        .into_iter()
        .map(|cp| char::from_u32(cp).unwrap());
    for ch in wanted.by_ref() {
        assert!(font.has_glyph(ch), "fixed UI character {ch} is missing");
    }
    for text in [
        "ONS 视觉小说 · 已安装 / 待安装 / 安装不完整",
        "请耐心等待",
        "不会破坏原压缩包",
    ] {
        for ch in text.chars().filter(|ch| *ch != ' ') {
            assert!(font.has_glyph(ch), "{ch:?} from {text:?} is missing");
        }
    }
    // Preserved punctuation ranges: every glyph the full face actually has
    // must be in the subset.
    let full = full_font();
    for (start, end) in [(0x2000u32, 0x2070), (0x3000, 0x3040)] {
        for cp in start..end {
            let Some(ch) = char::from_u32(cp) else {
                continue;
            };
            if full.has_glyph(ch) {
                assert!(font.has_glyph(ch), "punctuation U+{cp:04X} is missing");
            }
        }
    }
}

#[test]
fn all_translation_glyphs_are_present() {
    let dir = workspace_root().join("translations");
    let mut files = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect::<Vec<_>>();
    files.sort();
    assert_eq!(files.len(), 12, "expected all 12 translation files");

    let font = label_font();
    let full = full_font();
    let mut missing = BTreeSet::new();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("read translation");
        for ch in text.chars() {
            if ch.is_whitespace() || ch.is_ascii() {
                continue;
            }
            // Emoji such as 🔒 are not in the Noto source face at all; only
            // require glyphs the full face can actually provide.
            if full.has_glyph(ch) && !font.has_glyph(ch) {
                missing.insert(ch);
            }
        }
    }
    assert!(missing.is_empty(), "translation glyphs missing: {missing:?}");
}

#[test]
fn the_subset_no_longer_carries_the_whole_gb2312_repertoire() {
    let font = label_font();
    assert!(
        font.glyph_count() < 2_000,
        "the narrow subset should be ~1.5k glyphs, got {}",
        font.glyph_count()
    );
    // Dynamic game-name glyphs must not be baked into the narrow subset.  Use
    // code points instead of literals so this test itself does not feed them
    // back into tools/subset_font_ui.py's source scan.
    for cp in [0x7130u32, 0x5E7B, 0x7267, 0x9F8D] {
        let rare_title = char::from_u32(cp).unwrap();
        assert!(
            !font.has_glyph(rare_title),
            "U+{cp:04X} is a dynamic game-name glyph and must wait for the full face"
        );
    }
}
