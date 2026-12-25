//! Generated cart labels crossfade as an overlay over the held base face; the
//! overlay uses the base face's exact transform/alpha and is promoted cleanly.

use slot::app::App;
use slot_gfx::{Draw, TexId};
use slot_store::{Cart, Platform};
use slot_ui::LabelTitleMode;

fn cart(stem: &str) -> Cart {
    Cart {
        platform: Platform::Gba,
        stem: stem.into(),
        rom: format!("/x/{stem}.gba").into(),
        label: None,
        title: String::new(),
        code: String::new(),
        shell: None,
        model: Default::default(),
        front: None,
    }
}

fn draws_for(out: &[Draw], tex: TexId) -> Vec<(f32, f32, f32, f32, f32)> {
    out.iter()
        .filter_map(|draw| match draw {
            Draw::Tex {
                x,
                y,
                w,
                h,
                tex: id,
                alpha,
            } if *id == tex => Some((*x, *y, *w, *h, *alpha)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_staged_overlay_is_drawn_over_the_same_rect_and_alpha_as_its_base() {
    let mut app = App::new(vec![cart("A"), cart("B"), cart("C")]);
    let shelf = app.face_wants_all()[0].shelf;
    let base = TexId::from_raw(101);
    let side_base = TexId::from_raw(102);
    let overlay = TexId::from_raw(201);
    let side_overlay = TexId::from_raw(202);
    app.set_cart_face(shelf, 0, base);
    app.set_cart_face(shelf, 1, side_base);

    assert_eq!(app.cart_label_revision(), 0);
    app.begin_cart_label_rebuild(LabelTitleMode::Full, true);
    assert_eq!(app.cart_label_revision(), 1);

    // Staging starts at alpha 0: the placeholder base stays alone on screen.
    app.set_cart_face_overlay(shelf, 0, overlay);
    app.set_cart_face_overlay(shelf, 1, side_overlay);
    assert!(app.has_cart_face_overlays());
    let mut out = Vec::new();
    app.draw(&mut out);
    assert_eq!(draws_for(&out, base).len(), 1);
    assert!(draws_for(&out, overlay).is_empty(), "alpha 0 must hide the overlay");
    let side_base_draw = draws_for(&out, side_base);
    assert_eq!(side_base_draw.len(), 1);
    assert!(draws_for(&out, side_overlay).is_empty());

    app.set_cart_overlay_alpha(0.5);
    out.clear();
    app.draw(&mut out);
    let base_draw = draws_for(&out, base);
    let overlay_draw = draws_for(&out, overlay);
    assert_eq!(base_draw.len(), 1);
    assert_eq!(overlay_draw.len(), 1);
    let (bx, by, bw, bh, ba) = base_draw[0];
    let (ox, oy, ow, oh, oa) = overlay_draw[0];
    assert_eq!((bx, by, bw, bh), (ox, oy, ow, oh), "selected rect must match");
    assert!((oa - ba * 0.5).abs() < 1e-4, "overlay alpha {oa} vs base {ba}");

    // Side carts scale and dim; both layers must still share the transform.
    let (sbx, sby, sbw, sbh, sba) = side_base_draw[0];
    let (sox, soy, sow, soh, soa) = draws_for(&out, side_overlay)[0];
    assert_eq!((sbx, sby, sbw, sbh), (sox, soy, sow, soh));
    assert!(
        (sbw, sbh) != (bw, bh),
        "sanity: side cart is scaled differently"
    );
    assert!((soa - sba * 0.5).abs() < 1e-4);

    app.set_cart_overlay_alpha(1.0);
    let old = app.finish_cart_overlay_transition();
    assert_eq!(old.len(), 2, "both base textures are returned for recycling");
    assert!(old.contains(&base) && old.contains(&side_base));
    assert!(!app.has_cart_face_overlays());
    assert!(!app.cart_face_overlay_staging());

    out.clear();
    app.draw(&mut out);
    assert_eq!(draws_for(&out, overlay).len(), 1, "overlay became the base face");
    assert_eq!(draws_for(&out, base).len(), 0, "placeholder must not draw");
    assert_eq!(draws_for(&out, side_overlay).len(), 1);
    assert!(draws_for(&out, side_base).is_empty());
}
