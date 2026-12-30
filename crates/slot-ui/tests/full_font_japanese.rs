//! Japanese kana must come from the card's post-first-frame full face.
//!
//! The embedded UI subset intentionally stays narrow (the boot path is not
//! touched); the full Noto Sans SC face is augmented with the kana outlines
//! from the bundled Noto Sans CJK SC OTF so descriptions can render Japanese.
//! Kana in this test are written as code points so they do not feed back into
//! tools/subset_font_ui.py, which scans Rust sources for UI glyphs.

const FULL: &[u8] = include_bytes!("../assets/SlotSimplifiedChinese.ttf");
const KANA_SOURCE: &[u8] = include_bytes!("../assets/SlotSimplifiedChinese.otf");

fn font(bytes: &[u8]) -> fontdue::Font {
    fontdue::Font::from_bytes(
        bytes.to_vec(),
        fontdue::FontSettings {
            load_substitutions: false,
            ..fontdue::FontSettings::default()
        },
    )
    .expect("bundled face parses")
}

fn kana_codepoints() -> impl Iterator<Item = u32> {
    (0x3040..0x30A0)
        .chain(0x30A0..0x3100)
        .chain(0x31F0..0x3200)
        .chain(0xFF65..0xFFA0)
}

#[test]
fn full_face_covers_every_kana_available_in_the_source() {
    let full = font(FULL);
    let source = font(KANA_SOURCE);
    let mut wanted = 0usize;
    let mut missing = Vec::new();
    for cp in kana_codepoints() {
        let Some(ch) = char::from_u32(cp) else {
            continue;
        };
        if !source.has_glyph(ch) {
            continue;
        }
        wanted += 1;
        if !full.has_glyph(ch) {
            missing.push(format!("U+{cp:04X}"));
        }
    }
    assert!(wanted >= 171, "source kana coverage shrank to {wanted}");
    assert!(
        missing.is_empty(),
        "full face is missing source kana: {}",
        missing.join(" ")
    );
}

#[test]
fn full_face_rasterises_a_japanese_description_sentence() {
    let full = font(FULL);
    let mut ink = 0usize;
    // "Harobots: Robot Hero Battling!" in katakana, as code points.
    let sample = [
        0x30CFu32, 0x30ED, 0x30DC, 0x30C3, 0x30C4, 0x20, 0x30ED, 0x30DC, 0x30C3, 0x30C8,
        0x30D2, 0x30FC, 0x30ED, 0x30FC, 0x5927, 0x6226, 0x30D0, 0x30C8, 0x30EA, 0x30F3,
        0x30B0, 0xFF01,
    ];
    for cp in sample {
        let ch = char::from_u32(cp).expect("sample code point");
        if ch.is_whitespace() {
            continue;
        }
        assert!(full.has_glyph(ch), "missing raster glyph {ch:?}");
        let (metrics, coverage) = full.rasterize(ch, 20.0);
        assert!(
            metrics.width > 0 && metrics.height > 0,
            "{ch:?} produced empty metrics"
        );
        assert!(
            coverage.iter().any(|alpha| *alpha > 0),
            "{ch:?} produced a blank bitmap"
        );
        ink += coverage.iter().filter(|alpha| **alpha > 0).count();
    }
    assert!(ink > 1_000, "the Japanese sample drew almost no pixels");
}

#[test]
fn the_embedded_boot_subset_keeps_its_narrow_no_kana_scope() {
    // The UI subset is the boot-critical face.  If this starts failing, kana
    // leaked into the embedded font and the post-first-frame boundary broke.
    let embedded = slot_ui::text::label_font().expect("embedded UI face");
    let full = font(FULL);
    assert!(full.has_glyph('\u{3042}'));
    assert!(full.has_glyph('\u{30A2}'));
    assert!(!embedded.has_glyph('\u{3042}'));
    assert!(!embedded.has_glyph('\u{30A2}'));
    assert!(embedded.glyph_count() < 2_000);
}
