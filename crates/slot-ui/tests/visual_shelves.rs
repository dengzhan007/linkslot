use slot_gfx::{Draw, TexId};
use slot_ui::sync_menu::{SyncMenuRow, SyncMenuView};
use slot_ui::Language;
use slot_ui::{collection_overlay_face, shelf_backdrop_face, CollectionKind};

#[test]
fn the_generated_shelf_ground_is_a_full_opaque_frame() {
    let face = shelf_backdrop_face();
    assert_eq!((face.w, face.h), (720, 480));
    assert_eq!(face.rgba.len(), (720 * 480 * 4) as usize);
    assert!(face.rgba.chunks(4).all(|pixel| pixel[3] == 255));
    // The single shipped theme is warm ink; the generated ground must be a
    // dark cabinet rather than a flat black rectangle.
    let top = &face.rgba[..4];
    assert!(
        top[0] < 80 && top[1] < 80 && top[2] < 80,
        "warm shelf ground is not dark: {top:?}"
    );
}

#[test]
fn the_sync_menu_gate_is_visible_as_grey_and_white_states() {
    let rows = [
        SyncMenuRow {
            name: "家里",
            detail: "https://home.example/dav · /home",
            active: true,
            password_set: true,
        },
        SyncMenuRow {
            name: "公司",
            detail: "https://work.example/dav · /work",
            active: false,
            password_set: true,
        },
    ];
    let view = SyncMenuView {
        rows: &rows,
        selected: 1,
        test_ready: true,
        testing: false,
        active: false,
        can_switch: false,
        status: Some("按 A 测试当前同步方式"),
        error: None,
        needs_setup: false,
    };
    let locked = slot_ui::sync_menu::sync_menu_face(&view, Language::ZhCn);
    assert_eq!((locked.w, locked.h), (720, 480));
    assert!(
        locked.rgba.chunks(4).all(|pixel| pixel[3] == 255),
        "sync page must be opaque so the previous screen cannot bleed through"
    );
    assert!(locked.rgba.chunks(4).any(|pixel| pixel[3] > 0));

    let unlocked = slot_ui::sync_menu::sync_menu_face(
        &SyncMenuView {
            can_switch: true,
            ..view
        },
        Language::ZhCn,
    );
    assert_eq!(unlocked.rgba.len(), locked.rgba.len());
    assert_ne!(unlocked.rgba, locked.rgba, "switch state is not rendered");

    let setup = slot_ui::sync_menu::sync_menu_face(&SyncMenuView {
        rows: &[],
        selected: 0,
        test_ready: false,
        testing: false,
        active: false,
        can_switch: false,
        status: Some("首次使用：请先启动网络服务器配置同步方式"),
        error: None,
        needs_setup: true,
    }, Language::ZhCn);
    assert_eq!((setup.w, setup.h), (720, 480));
    assert!(
        setup.rgba.chunks(4).all(|pixel| pixel[3] == 255),
        "the first-use page must be opaque"
    );
    assert_ne!(
        setup.rgba,
        locked.rgba,
        "first-use guidance is not rendered"
    );
}

#[test]
fn the_sync_actions_put_the_primary_action_on_accent() {
    use slot_ui::switch_style as sw;
    let rows = [SyncMenuRow {
        name: "家里",
        detail: "https://home.example/dav · /home",
        active: false,
        password_set: true,
    }];
    let view = SyncMenuView {
        rows: &rows,
        selected: 0,
        test_ready: true,
        testing: false,
        active: false,
        can_switch: false,
        status: None,
        error: None,
        needs_setup: false,
    };
    let face = slot_ui::sync_menu::sync_menu_face(&view, Language::ZhCn);
    let at = |x: u32, y: u32| {
        let i = ((y * face.w + x) * 4) as usize;
        [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]]
    };
    // Test card (A, primary, enabled) sits at y 330..378: it must be the accent
    // block, not a bare outline.
    assert_eq!(
        at(664, 354),
        sw::accent(),
        "the primary A action is not the accent block"
    );
    // Switch card (X) is gated off, so it is the page ground with a faded edge,
    // never a hardcoded near-black slab.
    assert_eq!(
        at(664, 412),
        [sw::bg()[0], sw::bg()[1], sw::bg()[2]],
        "a locked action is not the neutral disabled card"
    );
    assert_ne!(
        at(664, 412),
        [0x1a, 0x1a, 0x1f],
        "the locked action is back on the hardcoded near-black fill"
    );

    // Once the gate opens, the switch card becomes a normal surface card — the
    // primary action keeps the accent, so the hierarchy does not invert.
    let unlocked = slot_ui::sync_menu::sync_menu_face(
        &SyncMenuView {
            can_switch: true,
            ..view
        },
        Language::ZhCn,
    );
    let at = |x: u32, y: u32| {
        let i = ((y * unlocked.w + x) * 4) as usize;
        [unlocked.rgba[i], unlocked.rgba[i + 1], unlocked.rgba[i + 2]]
    };
    assert_eq!(at(664, 354), sw::accent(), "the primary action lost its fill");
    assert_eq!(
        at(664, 412),
        [sw::surface()[0], sw::surface()[1], sw::surface()[2]],
        "the enabled switch card is not a neutral surface card"
    );
}

#[test]
fn the_backdrop_fallback_draws_a_ground_and_collection_wash() {
    let mut out = Vec::new();
    slot_ui::draw_backdrop(
        None,
        None,
        [0x4f, 0x6b, 0xff],
        slot_ui::CollectionKind::Gba,
        None,
        &mut out,
    );
    assert!(matches!(out[0], Draw::Rect { .. }));
    assert!(out.len() >= 2);
}

#[test]
fn every_collection_has_a_sparse_overlay_with_a_clear_centre() {
    for kind in CollectionKind::ALL {
        let face = collection_overlay_face(kind);
        assert_eq!((face.w, face.h), (720, 480));
        assert!(
            face.rgba.chunks(4).any(|pixel| pixel[3] > 0),
            "{kind:?} overlay is blank"
        );
        assert!(
            face.rgba.chunks(4).any(|pixel| pixel[3] == 0),
            "{kind:?} overlay has no transparent areas"
        );
        for y in 140..330 {
            for x in 220..450 {
                let at = ((y * face.w + x) * 4) as usize;
                assert_eq!(
                    face.rgba[at + 3], 0,
                    "{kind:?} motif enters the cartridge centre at ({x},{y})"
                );
            }
        }
    }
}

#[test]
fn the_backdrop_uses_the_current_collection_overlay() {
    let overlay = TexId::from_raw(7);
    let mut out = Vec::new();
    slot_ui::draw_backdrop(
        None,
        None,
        [0x20, 0x6b, 0xc4],
        CollectionKind::Gba,
        Some(overlay),
        &mut out,
    );
    assert!(out.iter().any(|draw| matches!(
        draw,
        Draw::Tex { tex, .. } if *tex == overlay
    )));

    let wallpaper = TexId::from_raw(8);
    let mut wallpapered = Vec::new();
    slot_ui::draw_backdrop(
        Some(wallpaper),
        None,
        [0x20, 0x6b, 0xc4],
        CollectionKind::Gba,
        Some(overlay),
        &mut wallpapered,
    );
    assert!(!wallpapered.iter().any(|draw| matches!(
        draw,
        Draw::Tex { tex, .. } if *tex == overlay
    )));
}

#[test]
fn favorites_keep_their_star_overlay() {
    let stars = slot_ui::favorite_stars_face();
    assert_eq!((stars.w, stars.h), (720, 480));
    assert!(stars.rgba.chunks(4).any(|pixel| pixel[3] > 0));
    assert!(stars.rgba.chunks(4).any(|pixel| pixel[3] == 0));
    assert_eq!(
        collection_overlay_face(CollectionKind::Favorites).rgba,
        stars.rgba
    );
}

#[test]
fn the_backdrop_fallback_without_an_overlay_has_no_texture_draw() {
    let mut out = Vec::new();
    slot_ui::draw_backdrop(
        None,
        None,
        [0x4f, 0x6b, 0xff],
        CollectionKind::Gba,
        None,
        &mut out,
    );
    assert!(matches!(out[0], Draw::Rect { .. }));
    assert!(!out.iter().any(|draw| matches!(draw, Draw::Tex { .. })));
}

#[test]
fn the_favorite_star_has_gold_ink_and_a_dark_rim() {
    let star = slot_ui::favorite_star_face();
    assert_eq!((star.w, star.h), (40, 40));
    let pixel = |x: u32, y: u32| {
        let at = ((y * star.w + x) * 4) as usize;
        [
            star.rgba[at],
            star.rgba[at + 1],
            star.rgba[at + 2],
            star.rgba[at + 3],
        ]
    };
    assert_eq!(pixel(0, 0)[3], 0, "the badge corner is transparent");
    let centre = pixel(20, 20);
    assert!(
        centre[0] > 230 && centre[1] > 190 && centre[3] > 240,
        "the gold star disappeared: {centre:?}"
    );
    assert!(
        star.rgba
            .chunks_exact(4)
            .any(|p| p[0] < 120 && p[1] < 100 && p[3] > 80),
        "the dark rim/shadow was not drawn"
    );
    assert!((slot_ui::FAVORITE_STAR_INK_RATIO - 0.8).abs() < 1e-6);
}
