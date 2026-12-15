mod common;

use slot::app::App;
use slot_input::{Action, Btn};
use slot_store::{write_slot_state, Platform, SlotState};
use slot_ui::{Draw, TexId};

fn frame(app: &App) -> Vec<Draw> {
    let mut out = Vec::new();
    app.draw(&mut out);
    out
}

fn tex_at(out: &[Draw], want: TexId) -> Option<([f32; 4], f32)> {
    out.iter().find_map(|draw| match *draw {
        Draw::Tex {
            x,
            y,
            w,
            h,
            tex,
            alpha,
        } if tex == want => Some(([x, y, w, h], alpha)),
        _ => None,
    })
}

fn lid_alpha(out: &[Draw], want: TexId) -> Option<f32> {
    out.iter().find_map(|draw| match *draw {
        Draw::Turned { tex, alpha, .. } if tex == want => Some(alpha),
        _ => None,
    })
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() < 0.02)
}

fn fake_faces(app: &mut App) -> (TexId, TexId) {
    let id = TexId::from_raw;
    let board = id(980);
    let lid = id(981);
    let chips = vec![id(982), id(983), id(984)];
    let platforms = Platform::ALL.len();
    app.set_core_part_faces(
        vec![id(985), id(986), id(987)],
        vec![chips; platforms],
        vec![id(988); platforms],
        id(989),
    );
    app.set_core_board_faces(board, lid);
    (board, lid)
}

fn check_platform(label: &str, root: tempfile::TempDir, rest: [f32; 4], has_lid: bool) {
    write_slot_state(
        root.path(),
        &SlotState {
            clock_set: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut app = App::boot(root.path());
    let (board, lid) = fake_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));

    let first = frame(&app);
    let (initial, a0) =
        tex_at(&first, board).unwrap_or_else(|| panic!("{label}: no stage on frame zero"));
    assert_eq!(a0, 1.0, "{label}: stage transparent on opening frame zero");
    assert!(
        !near(initial, rest),
        "{label}: stage should begin over the shelf cart, not already at rest"
    );
    if has_lid {
        assert_eq!(
            lid_alpha(&first, lid),
            Some(1.0),
            "{label}: lid transparent on opening frame zero"
        );
    }

    // Mid-slide: the lid has travelled, but a detached-lid platform's back shell stays seated
    // beneath it and fully opaque. MD has no detached lid, so its whole card already moves.
    app.update(0.0805);
    let slide = frame(&app);
    let (slide_stage, slide_alpha) = tex_at(&slide, board).expect("stage missing mid-slide");
    assert_eq!(
        slide_alpha, 1.0,
        "{label}: opening faded through transparency mid-slide"
    );
    if has_lid {
        assert!(
            near(slide_stage, initial),
            "{label}: back shell moved before its lid finished sliding"
        );
        assert_eq!(
            lid_alpha(&slide, lid),
            Some(1.0),
            "{label}: lid faded during the slide"
        );
    } else {
        assert!(
            !near(slide_stage, initial),
            "{label}: lidless cartridge stalled during the slide phase"
        );
        assert!(
            !near(slide_stage, rest),
            "{label}: lidless cartridge snapped to rest instead of morphing"
        );
    }

    // Mid-lift: all platforms are travelling/resizing continuously and remain opaque.
    app.update(0.21);
    let lift = frame(&app);
    let (lift_stage, lift_alpha) = tex_at(&lift, board).expect("stage missing mid-lift");
    assert_eq!(
        lift_alpha, 1.0,
        "{label}: opening faded through transparency mid-lift"
    );
    assert!(
        !near(lift_stage, initial),
        "{label}: stage still at shelf rect mid-lift"
    );
    assert!(
        !near(lift_stage, rest),
        "{label}: stage already snapped to rest mid-lift"
    );
    if has_lid {
        assert_eq!(
            lid_alpha(&lift, lid),
            Some(1.0),
            "{label}: lid faded mid-lift"
        );
    }

    // The continuous morph ends exactly on the approved full-size rest rect.
    app.update(0.5);
    let opened = frame(&app);
    let (final_stage, final_alpha) = tex_at(&opened, board).expect("stage missing at rest");
    assert_eq!(final_alpha, 1.0, "{label}: stage not opaque at rest");
    assert!(
        near(final_stage, rest),
        "{label}: settled at {final_stage:?}, expected {rest:?}"
    );
    if has_lid {
        assert_eq!(
            lid_alpha(&opened, lid),
            Some(1.0),
            "{label}: lid not opaque at rest"
        );
    }
}

#[test]
fn gb_opening_keeps_the_lid_and_casing_opaque_while_morphing() {
    let root = common::tmp_root_with_gb_carts(&["Pocket", "Zzz"]);
    let rest = [
        slot_ui::gb_picker::STAGE_X,
        slot_ui::gb_picker::STAGE_Y,
        slot_ui::gb_picker::STAGE_W,
        slot_ui::gb_picker::STAGE_H,
    ];
    check_platform("GB", root, rest, true);
}

#[test]
fn gbc_opening_keeps_the_lid_and_original_interior_opaque_while_morphing() {
    let root = common::tmp_root_with_gb_carts(&["Crystal", "Zzz"]);
    let gb = root.path().join("Games/GB");
    let gbc = root.path().join("Games/GBC");
    std::fs::rename(&gb, &gbc).expect("move GBC fixture into Games/GBC");
    let rest = [
        slot_ui::gbc_picker::STAGE_X,
        slot_ui::gbc_picker::STAGE_Y,
        slot_ui::gbc_picker::STAGE_W,
        slot_ui::gbc_picker::STAGE_H,
    ];
    check_platform("GBC", root, rest, true);
}

#[test]
fn sfc_opening_keeps_the_lid_and_warm_grey_shell_opaque_while_morphing() {
    let root = common::tmp_root_with_sfc_carts(&["Starfall", "Zzz"]);
    let rest = [
        slot_ui::sfc_picker::STAGE_X,
        slot_ui::sfc_picker::STAGE_Y,
        slot_ui::sfc_picker::STAGE_W,
        slot_ui::sfc_picker::STAGE_H,
    ];
    check_platform("SFC", root, rest, true);
}

#[test]
fn fc_opening_keeps_the_lid_and_golden_shell_opaque_while_morphing() {
    let root = common::tmp_root_with_md_carts(&["Mario", "Zzz"]);
    let fc_dir = root.path().join("Games/FC");
    std::fs::create_dir_all(&fc_dir).unwrap();
    for stem in ["Mario", "Zzz"] {
        std::fs::rename(
            root.path().join(format!("Games/MD/{stem}.md")),
            fc_dir.join(format!("{stem}.nes")),
        )
        .unwrap();
    }
    let rest = [
        slot_ui::fc_picker::STAGE_X,
        slot_ui::fc_picker::STAGE_Y,
        slot_ui::fc_picker::STAGE_W,
        slot_ui::fc_picker::STAGE_H,
    ];
    check_platform("FC", root, rest, true);
}

#[test]
fn md_lidless_opening_moves_the_opaque_charcoal_card_from_the_first_slide_frame() {
    let root = common::tmp_root_with_md_carts(&["Sonic", "Zzz"]);
    let rest = [
        slot_ui::md_picker::STAGE_X,
        slot_ui::md_picker::STAGE_Y,
        slot_ui::md_picker::STAGE_W,
        slot_ui::md_picker::STAGE_H,
    ];
    check_platform("MD", root, rest, false);
}
