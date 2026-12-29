mod common;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use slot::app::{App, Phase, EJECT_S, INSERT_S, SEATED_AT};
use slot::audio::Sfx;
use slot::emu::{EmuHandle, Speed};
use slot::session::Session;
use slot::video_mode::{video_mode_for, VideoMode, VIDEO_MODE_FILE};
use slot_gfx::WHOLE_TEXTURE;
use slot_input::{Action, Btn, RawEvent};
use slot_retro::ButtonMask;
use slot_store::{write_slot_state, Cart, Core, Platform, SlotState};
use slot_ui::{
    display_box, grown, lid_at, lid_from, opening, shelf_cart_at, Draw, Icon, Placed, TexId,
    CART_H, CART_W, HINT_EDGE, HINT_H, LID_TURN, SLIDE_UP, TURN_PAD,
};

fn play(a: &mut App) {
    a.apply(Action::GbaDown(Btn::A));
    a.apply(Action::GbaUp(Btn::A));
}

fn app_with_carts(stems: &[&str]) -> App {
    App::new(
        stems
            .iter()
            .map(|stem| Cart {
                platform: Platform::Gba,
                stem: (*stem).to_string(),
                rom: format!("Games/GBA/{stem}.gba").into(),
                label: None,
                code: String::new(),
                shell: None,
                title: stem.to_uppercase(),
                model: Default::default(),
                front: None,
            })
            .collect(),
    )
}

fn is_mouth(d: &Draw) -> bool {
    match *d {
        Draw::Rect { colour, .. } => (0..3).all(|i| (colour[i] - opening()[i]).abs() < 0.001),
        _ => false,
    }
}

fn playing(stem: &str) -> App {
    let mut a = app_with_carts(&[stem, "Zzz"]);
    a.apply(Action::Insert);
    a.on_core_ready();
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    a
}

#[test]
fn insert_waits_for_the_core_even_after_the_animation_floor() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::Insert);
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    assert!(
        matches!(a.phase(), Phase::Inserting { .. }),
        "advanced without the core"
    );
    a.on_core_ready();
    a.update(1.0 / 60.0);
    assert!(matches!(a.phase(), Phase::Playing { .. }));
}

#[test]
fn insert_does_not_advance_before_the_animation_floor_even_if_the_core_is_instant() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::Insert);
    a.on_core_ready();
    a.update(1.0 / 60.0);
    assert!(matches!(a.phase(), Phase::Inserting { .. }));
}

fn seconds_until(a: &mut App, done: fn(&App) -> bool) -> f32 {
    let mut t = 0.0;
    while !done(a) && t < 5.0 {
        a.update(1.0 / 60.0);
        t += 1.0 / 60.0;
    }
    t
}

#[test]
fn the_insert_reads_as_a_push_and_the_eject_takes_the_same_time() {
    let mut a = app_with_carts(&["Emerald", "Zzz"]);
    a.apply(Action::Insert);
    a.on_core_ready();
    let insert = seconds_until(&mut a, |a| matches!(a.phase(), Phase::Playing { .. }));
    a.apply(Action::Eject);
    let eject = seconds_until(&mut a, |a| matches!(a.phase(), Phase::Shelf));
    assert!(insert >= 0.4, "insert is {insert}s, still a wipe");
    assert!(
        eject > EJECT_S,
        "the eject is {eject}s, so the cart moved before the picture was out"
    );
}

#[test]
fn the_game_does_not_appear_the_instant_the_cart_seats() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::Insert);
    a.on_core_ready();
    while a.seat() < 1.0 {
        a.update(1.0 / 60.0);
    }
    assert!(
        matches!(a.phase(), Phase::Inserting { .. }),
        "revealed on the same frame it seated"
    );
    let beat = ((INSERT_S - SEATED_AT) * 60.0).ceil() as u32 + 1;
    for _ in 0..beat {
        a.update(1.0 / 60.0);
    }
    assert!(matches!(a.phase(), Phase::Playing { .. }));
}

#[test]
fn the_game_does_not_draw_during_the_insert() {
    let d = common::tmp_root_with_real_carts(&["Emerald", "Fusion"]);
    common::clocked(d.path());
    let mut s = common::boot_session(d.path().to_path_buf());
    s.feed([RawEvent::Down(Btn::A), RawEvent::Up(Btn::A)], 16);
    for i in 0..120 {
        s.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
        if matches!(s.app().phase(), Phase::Inserting { .. }) {
            assert!(
                !s.game_visible(),
                "frame {i}: the game is playing behind the cart"
            );
        }
    }
    assert!(
        s.game_visible(),
        "the core never published, so the insert proved nothing"
    );
}

#[test]
fn the_reveal_waits_for_the_power_on_to_finish() {
    // Two carts so boot stays on the shelf (a single-cart library boots
    // straight in and skips the insert reveal this test exercises).
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut a = App::boot(d.path());
    a.apply(Action::Insert);
    a.on_core_ready();
    while a.seat() < 1.0 {
        a.update(1.0 / 60.0);
    }
    assert!(
        a.screen_power() < 1.0,
        "the screen was already on when the cart landed"
    );
    // The cart still has to finish the rest of the insert beat after seating,
    // then the screen fades on; 20 frames only covered the fade itself.
    for _ in 0..45 {
        a.update(1.0 / 60.0);
    }
    assert!((a.screen_power() - 1.0).abs() < 0.01);
}

#[test]
fn the_cart_sounds_when_it_reaches_the_slot_and_not_when_it_starts_moving() {
    let mut a = app_with_carts(&["Emerald", "Zzz"]);
    a.apply(Action::Insert);
    a.update(1.0 / 60.0);
    assert_eq!(a.take_sfx(), None, "it sounded before it touched anything");
    let mut heard = None;
    while a.seat() < 1.0 && heard.is_none() {
        a.update(1.0 / 60.0);
        heard = a.take_sfx();
    }
    assert_eq!(heard, Some(Sfx::Insert));
}

#[test]
fn a_resumed_cart_makes_no_sound() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    write_slot_state(
        d.path(),
        &SlotState {
            cart: Some("Emerald".into()),
            clock_set: true,
            utc_offset_min: 0,
            ..Default::default()
        },
    )
    .unwrap();
    let mut a = App::boot(d.path());
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    assert_eq!(a.take_sfx(), None);
}

#[test]
fn the_cart_sounds_as_it_comes_free_and_not_before_the_screen_is_out() {
    let mut a = playing("Emerald");
    a.take_sfx();
    a.apply(Action::Eject);
    assert_eq!(a.take_sfx(), None, "it sounded over a live picture");
    let mut heard = None;
    for _ in 0..120 {
        a.update(1.0 / 60.0);
        if let Some(s) = a.take_sfx() {
            heard = Some(s);
            break;
        }
    }
    assert_eq!(heard, Some(Sfx::Eject));
    assert_eq!(a.screen_power(), 0.0, "the picture was still going out");
}

#[test]
fn a_cart_that_fails_to_load_returns_to_the_shelf() {
    let mut a = app_with_carts(&["Broken"]);
    a.apply(Action::Insert);
    a.on_core_failed();
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    assert!(matches!(a.phase(), Phase::Shelf));
}

#[test]
fn a_refused_cart_pushes_back_out_from_where_it_caught() {
    let mut a = app_with_carts(&["Broken"]);
    a.apply(Action::Insert);
    for _ in 0..6 {
        a.update(1.0 / 60.0);
    }
    let caught = a.seat();
    assert!(
        caught > 0.05 && caught < 0.95,
        "test needs a part seated cart, got {caught}"
    );
    a.on_core_failed();
    assert!(
        (a.seat() - caught).abs() < 1e-3,
        "cart jumped from {caught} to {}",
        a.seat()
    );
}

#[test]
fn an_empty_shelf_has_nothing_to_insert() {
    let mut a = app_with_carts(&[]);
    a.apply(Action::Insert);
    assert!(matches!(a.phase(), Phase::Shelf));
}

#[test]
fn face_buttons_drive_the_shelf_only_while_it_is_showing() {
    let mut a = app_with_carts(&["Emerald", "Wars"]);
    a.apply(Action::GbaDown(Btn::Right));
    play(&mut a);
    let Phase::Inserting { cart, .. } = a.phase() else {
        panic!("A on the shelf did not insert: {:?}", a.phase())
    };
    assert_eq!(cart, "Wars");

    a.on_core_ready();
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    a.apply(Action::GbaDown(Btn::Left));
    a.apply(Action::Eject);
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    a.apply(Action::Insert);
    let Phase::Inserting { cart, .. } = a.phase() else {
        panic!("insert after eject did nothing: {:?}", a.phase())
    };
    assert_eq!(cart, "Wars", "the game's d-pad moved the shelf behind it");
}

#[test]
fn a_held_direction_walks_the_shelf_and_a_release_stops_it() {
    let mut a = app_with_carts(&["A", "B", "C", "D", "E", "F", "G"]);
    a.apply(Action::GbaDown(Btn::Right));
    for _ in 0..30 {
        a.update(1.0 / 60.0);
    }
    a.apply(Action::GbaUp(Btn::Right));
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    play(&mut a);
    let Phase::Inserting { cart, .. } = a.phase() else {
        panic!("A on the shelf did not insert: {:?}", a.phase())
    };
    assert_eq!(cart, "C", "one press and one repeat, then nothing");
}

fn app_with_platforms(carts: &[(Platform, &str)]) -> App {
    App::new(
        carts
            .iter()
            .map(|(platform, stem)| Cart {
                platform: *platform,
                stem: (*stem).to_string(),
                rom: format!(
                    "Games/{}/{stem}.{}",
                    platform.dir_name(),
                    platform.extensions()[0]
                )
                .into(),
                label: None,
                code: String::new(),
                shell: None,
                title: stem.to_uppercase(),
                model: Default::default(),
                front: None,
            })
            .collect(),
    )
}

fn tap(a: &mut App, btn: Btn) {
    a.apply(Action::GbaDown(btn));
    a.apply(Action::GbaUp(btn));
}

#[test]
fn platform_collection_names_use_their_identity_ink() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Emerald"),
        (Platform::Gb, "Tetris"),
        (Platform::Gbc, "Chromatic"),
    ]);
    assert_eq!(
        a.shelf_collection_ink(),
        slot_ui::collection_style::GBA.on_dark
    );
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.shelf_collection_ink(),
        slot_ui::collection_style::GB.on_dark
    );
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.shelf_collection_ink(),
        slot_ui::collection_style::GBC.on_dark
    );
}

#[test]
fn l2_jumps_from_a_platform_shelf_to_favorites() {
    let mut a = app_with_platforms(&[(Platform::Gba, "Emerald"), (Platform::Gb, "Tetris")]);
    assert_eq!(a.selected_stem(), Some("Emerald"));
    assert_eq!(
        a.shelf_collection_ink(),
        slot_ui::collection_style::GBA.on_dark
    );

    a.apply(Action::FfStart);
    assert_eq!(
        a.shelf_collection_ink(),
        slot_ui::collection_style::GBA.on_dark,
        "starring a cart must not leave the current shelf"
    );

    a.apply(Action::RewindStart);
    assert_eq!(a.selected_stem(), Some("Emerald"));
    assert_eq!(
        a.shelf_collection_ink(),
        slot_ui::collection_style::favorites().on_dark,
        "L2 did not land on the Favorites rack"
    );
}

#[test]
fn the_shoulders_ring_over_the_shelves() {
    let mut a = app_with_platforms(&[(Platform::Gba, "Emerald"), (Platform::Gb, "Tetris")]);
    assert_eq!(a.selected_stem(), Some("Emerald"));
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.selected_stem(),
        Some("Tetris"),
        "R1 did not reach the GB shelf"
    );
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.selected_stem(),
        Some("Emerald"),
        "the ring did not come back round"
    );
    tap(&mut a, Btn::L1);
    assert_eq!(
        a.selected_stem(),
        Some("Tetris"),
        "L1 did not reach the GB shelf"
    );
}

#[test]
fn a_colour_cart_stands_on_a_shelf_of_its_own() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Emerald"),
        (Platform::Gb, "Tetris"),
        (Platform::Gbc, "Chromatic"),
    ]);
    tap(&mut a, Btn::R1);
    assert_eq!(a.selected_stem(), Some("Tetris"));
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.selected_stem(),
        Some("Chromatic"),
        "the Colour cart shares the GB shelf"
    );
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.selected_stem(),
        Some("Emerald"),
        "three shelves did not ring back round to the first"
    );
    tap(&mut a, Btn::L1);
    assert_eq!(a.selected_stem(), Some("Chromatic"));
}

#[test]
fn every_shelf_keeps_the_cart_it_was_left_on() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Emerald"),
        (Platform::Gba, "Fusion"),
        (Platform::Gb, "Tetris"),
        (Platform::Gb, "Zelda"),
    ]);
    tap(&mut a, Btn::Right);
    assert_eq!(a.selected_stem(), Some("Fusion"));
    tap(&mut a, Btn::R1);
    assert_eq!(a.selected_stem(), Some("Tetris"));
    tap(&mut a, Btn::Right);
    assert_eq!(a.selected_stem(), Some("Zelda"));

    tap(&mut a, Btn::L1);
    assert_eq!(
        a.selected_stem(),
        Some("Fusion"),
        "the GBA shelf forgot where it was"
    );
    tap(&mut a, Btn::R1);
    assert_eq!(
        a.selected_stem(),
        Some("Zelda"),
        "the GB shelf forgot where it was"
    );
}

#[test]
fn a_shelf_comes_back_settled_where_it_was_left() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Aaa"),
        (Platform::Gba, "Bbb"),
        (Platform::Gba, "Ccc"),
        (Platform::Gb, "Tetris"),
    ]);
    let faces: Vec<TexId> = (0..4).map(|i| TexId::from_raw(700 + i)).collect();
    a.set_faces(faces.clone());
    tap(&mut a, Btn::Right);
    tap(&mut a, Btn::Right);
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    let settled = tex_at(&frame(&a), faces[2])
        .expect("no face for the selected cart")
        .1;

    tap(&mut a, Btn::R1);
    assert!(
        tex_at(&frame(&a), faces[3]).is_some(),
        "the GB cart has no face of its own"
    );
    tap(&mut a, Btn::L1);
    a.update(1.0 / 60.0);
    let back = tex_at(&frame(&a), faces[2])
        .expect("no face on the way back")
        .1;
    assert!(
        (back[0] - settled[0]).abs() < 1.0,
        "the row came back at {} rather than settled at {}",
        back[0],
        settled[0]
    );
}

#[test]
fn the_shoulders_do_nothing_when_there_is_one_shelf_to_be_on() {
    let mut a = app_with_platforms(&[(Platform::Gba, "Emerald"), (Platform::Gba, "Fusion")]);
    for btn in [Btn::L1, Btn::R1] {
        tap(&mut a, btn);
        assert_eq!(
            a.selected_stem(),
            Some("Emerald"),
            "{btn:?} moved a shelf with no neighbour"
        );
        assert_eq!(
            a.toast(),
            None,
            "{btn:?} said something about doing nothing"
        );
        assert_eq!(
            a.shelf_shake(),
            0.0,
            "{btn:?} refused where it should have done nothing"
        );
    }
}

#[test]
fn the_switch_changes_the_name_on_the_band_and_says_nothing() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Emerald"),
        (Platform::Gb, "Tetris"),
        (Platform::Gbc, "Chromatic"),
    ]);
    assert_eq!(
        a.shelf_platform_name(),
        Some("GBA"),
        "the card did not open on the GBA"
    );
    for (btn, want) in [
        (Btn::R1, "GB"),
        (Btn::R1, "GBC"),
        (Btn::R1, "GBA"),
        (Btn::L1, "GBC"),
    ] {
        a.apply_at(Action::GbaDown(btn), 1_000);
        assert_eq!(
            a.shelf_platform_name(),
            Some(want),
            "{btn:?} left the wrong name on the case"
        );
        assert_eq!(a.toast(), None, "{btn:?} put a banner up over the carts");
    }
    a.update(5.0);
    assert_eq!(a.shelf_platform_name(), Some("GBC"), "the name faded");
}

#[test]
fn a_card_names_its_platform_even_when_it_holds_one_platform() {
    let mut alone = app_with_platforms(&[(Platform::Gba, "Emerald"), (Platform::Gba, "Fusion")]);
    assert_eq!(
        alone.shelf_platform_name(),
        Some("GBA"),
        "a card with only GBA carts did not name its platform"
    );
    for btn in [Btn::L1, Btn::R1] {
        alone.apply_at(Action::GbaDown(btn), 1_000);
        assert_eq!(
            alone.shelf_platform_name(),
            Some("GBA"),
            "{btn:?} lost the name on a card that has one platform"
        );
    }

    let two = app_with_platforms(&[(Platform::Gba, "Emerald"), (Platform::Gb, "Tetris")]);
    assert_eq!(
        two.shelf_platform_name(),
        Some("GBA"),
        "a card with two shelves did not say which one it was on"
    );
}

#[test]
fn the_carousel_opens_on_a_shelf_that_has_carts() {
    let a = app_with_platforms(&[(Platform::Gbc, "Chromatic")]);
    assert_eq!(a.selected_stem(), Some("Chromatic"));
}

#[test]
fn the_shoulders_belong_to_the_game_while_one_is_playing() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Emerald"),
        (Platform::Gba, "Fusion"),
        (Platform::Gb, "Tetris"),
    ]);
    a.apply(Action::Insert);
    a.on_core_ready();
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    tap(&mut a, Btn::R1);
    assert_eq!(a.toast(), None, "the game's shoulder button named a shelf");
    assert_eq!(
        a.selected_stem(),
        Some("Emerald"),
        "the game's shoulder button switched the shelf behind it"
    );
}

#[test]
fn a_held_direction_does_not_follow_the_shelf_it_was_pressed_on() {
    let mut a = app_with_platforms(&[
        (Platform::Gba, "Aaa"),
        (Platform::Gba, "Bbb"),
        (Platform::Gba, "Ccc"),
        (Platform::Gb, "Tetris"),
    ]);
    a.apply_at(Action::GbaDown(Btn::Right), 0);
    assert_eq!(a.selected_stem(), Some("Bbb"));
    a.apply_at(Action::GbaDown(Btn::R1), 10);
    a.apply_at(Action::GbaDown(Btn::L1), 20);
    for _ in 0..120 {
        a.update(1.0 / 60.0);
    }
    assert_eq!(
        a.selected_stem(),
        Some("Bbb"),
        "the row walked on by itself once the shelf came back"
    );
}

#[test]
fn a_cart_in_flight_is_not_also_left_standing_on_the_shelf() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::Insert);
    a.update(0.2);
    let mut out = Vec::new();
    a.draw(&mut out);
    let carts = out
        .iter()
        .filter(|d| match **d {
            Draw::Rect { w, h, .. } | Draw::Tex { w, h, .. } | Draw::Turned { w, h, .. } => {
                w > 200.0
                    && w <= CART_W as f32 + 0.01
                    && (w / h - CART_W as f32 / CART_H as f32).abs() < 0.05
            }
            Draw::Game | Draw::Glow | Draw::Shot { .. } => false,
        })
        .count();
    assert_eq!(
        carts, 1,
        "the shelf still holds the cart the slot is taking"
    );
}

#[test]
fn holding_b_lifts_the_cart_and_shows_the_progress_bar() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::GbaDown(Btn::B));
    a.update(0.30);
    let intro = a.game_intro().expect("the preview never started");
    assert!(
        !intro.armed,
        "the intro committed before the one-second hold finished"
    );
    let mut out = Vec::new();
    a.draw(&mut out);
    let bars: Vec<f32> = out
        .iter()
        .filter_map(|draw| match *draw {
            Draw::Rect { w, h, .. } if (h - 6.0).abs() < 0.01 && w >= 20.0 => Some(w),
            _ => None,
        })
        .collect();
    assert!(
        bars.iter().any(|w| (w - 150.0).abs() < 0.01),
        "the progress track is missing: {bars:?}"
    );
    assert!(
        bars.iter().any(|w| (w - 56.25).abs() < 1.0),
        "the progress fill did not reach the 300 ms mark: {bars:?}"
    );
    a.update(1.00);
    assert!(
        a.game_intro().is_some_and(|intro| intro.armed),
        "the one-second hold never committed the intro"
    );
}

#[test]
fn the_shelf_navigation_title_hides_behind_the_intro() {
    let mut a = app_with_carts(&["Emerald"]);
    assert!(a.navigation_visible(), "the shelf has no navigation title");
    a.apply(Action::GbaDown(Btn::B));
    assert!(
        !a.navigation_visible(),
        "the shelf title still draws over the intro page"
    );
    assert!(
        a.rom_title().is_none(),
        "the game title leaked onto the card"
    );
    a.update(1.3);
    assert!(a.game_intro().is_some_and(|intro| intro.armed));
    assert!(
        !a.navigation_visible(),
        "the open intro exposed the shelf title"
    );
    a.apply(Action::GbaUp(Btn::B));
    a.apply(Action::GbaDown(Btn::B));
    a.update(0.5);
    assert!(a.game_intro().is_none(), "the card never closed");
    assert!(
        a.navigation_visible(),
        "the shelf title did not come back after closing"
    );
}

#[test]
fn releasing_b_early_plays_the_preview_back() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::GbaDown(Btn::B));
    a.update(0.30);
    assert!(a.game_intro().is_some(), "the preview never started");
    a.apply(Action::GbaUp(Btn::B));
    a.update(0.30);
    assert!(
        a.game_intro().is_none(),
        "an early release left the preview on screen"
    );
}

#[test]
fn opening_the_intro_flips_the_cart_before_the_card_appears() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::GbaDown(Btn::B));
    a.update(0.05);
    let intro = a.game_intro().expect("the preview never started");
    assert!(
        !intro.armed,
        "the intro committed before the one-second hold finished"
    );

    let mut out = Vec::new();
    a.draw(&mut out);
    let dim = |out: &[Draw]| -> f32 {
        out.iter()
            .rev()
            .find_map(|draw| match *draw {
                Draw::Rect { x, y, w, h, colour }
                    if x == 0.0
                        && y == 0.0
                        && w > 700.0
                        && h > 470.0
                        && colour[0] < 0.05
                        && colour[1] < 0.05
                        && colour[2] < 0.05 =>
                {
                    Some(colour[3])
                }
                _ => None,
            })
            .unwrap_or(-1.0)
    };
    assert!(
        dim(&out) < 0.05,
        "the screen dimmed before the flip started (alpha {})",
        dim(&out)
    );

    a.update(0.55);
    let mut mid = Vec::new();
    a.draw(&mut mid);
    assert!(
        mid.iter()
            .any(|draw| matches!(draw, Draw::Tex { .. } | Draw::Rect { .. })),
        "the flip drew nothing"
    );
    assert!(
        a.game_intro().is_some_and(|intro| !intro.armed),
        "the intro committed before the one-second hold finished"
    );

    a.update(0.70);
    let mut end = Vec::new();
    a.draw(&mut end);
    assert!(
        a.game_intro().is_some_and(|intro| intro.armed),
        "the one-second hold never committed the intro"
    );
    assert!(
        dim(&end) > 0.6,
        "the card never reached its full dim (alpha {})",
        dim(&end)
    );
}

#[test]
fn the_shelf_shows_the_empty_slot() {
    let a = app_with_carts(&["Emerald", "Zzz"]);
    let mut out = Vec::new();
    a.draw(&mut out);
    assert!(
        out.iter().any(is_mouth),
        "the shelf has no slot, so the cart has nowhere visible to go"
    );
}

#[test]
fn inserting_still_has_a_mouth_to_go_into() {
    let mut a = app_with_carts(&["Emerald"]);
    a.apply(Action::Insert);
    a.update(1.0 / 60.0);
    let mut out = Vec::new();
    a.draw(&mut out);
    assert!(
        out.iter().any(is_mouth),
        "the cart has nothing to slide into"
    );
}

#[test]
fn eject_returns_to_the_shelf_only_once_the_cart_is_out() {
    let mut a = playing("Emerald");
    a.apply(Action::Eject);
    dark(&mut a);
    while a.seat() > 0.0 {
        assert!(
            matches!(a.phase(), Phase::Ejecting { .. }),
            "the shelf came back with the cart {} of the way in",
            a.seat()
        );
        a.update(1.0 / 60.0);
    }
    a.update(1.0 / 60.0);
    assert!(matches!(a.phase(), Phase::Shelf));
}

fn dark(a: &mut App) {
    for _ in 0..300 {
        if a.screen_power() == 0.0 {
            return;
        }
        a.update(1.0 / 60.0);
    }
    panic!("the screen never went dark");
}

fn lists_game(a: &App) -> bool {
    let mut out = Vec::new();
    a.draw(&mut out);
    out.iter().any(|d| matches!(d, Draw::Game))
}

#[test]
fn the_game_layer_is_listed_only_once_the_screen_is_up() {
    let mut a = app_with_carts(&["Emerald", "Zzz"]);
    a.set_game_ready(true);
    a.apply(Action::Insert);
    a.on_core_ready();
    while a.seat() < 1.0 {
        a.update(1.0 / 60.0);
        assert!(
            !lists_game(&a),
            "the picture is drawn while the cart is still going in"
        );
    }
    for _ in 0..30 {
        a.update(1.0 / 60.0);
    }
    assert!(lists_game(&a), "the game never reached the draw list");
}

#[test]
fn the_cart_waits_for_the_screen_to_go_dark() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut a = common::app_playing_in(d.path(), "Emerald");
    a.apply(Action::Eject);
    while a.screen_power() > 0.0 {
        assert_eq!(
            a.seat(),
            1.0,
            "the cart started leaving while the screen was still lit"
        );
        a.update(1.0 / 60.0);
        assert!(a.now() < 5_000, "the screen never went dark");
    }
    for _ in 0..40 {
        a.update(1.0 / 60.0);
    }
    assert!(
        a.seat() < 1.0,
        "the cart never left once the screen was dark"
    );
}

#[test]
fn eject_is_the_insert_backwards() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut a = common::app_playing_in(d.path(), "Emerald");
    a.apply(Action::Eject);
    let first = a.screen_power();
    a.update(1.0 / 60.0);
    assert!(a.screen_power() < first, "the screen is not closing");
}

#[test]
fn the_quick_menu_opens_from_the_shelf_and_nowhere_else() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut s, _motor) = common::session_with_platform(d.path());

    assert!(
        matches!(s.app().phase(), slot::app::Phase::Shelf),
        "not on the shelf: {:?}",
        s.app().phase()
    );
    s.app_mut().apply(slot_input::Action::QuickMenu);
    assert!(matches!(
        s.app().phase(),
        slot::app::Phase::QuickMenu { .. }
    ));

    s.app_mut()
        .apply(slot_input::Action::GbaDown(slot_input::Btn::B));
    s.app_mut().apply(slot_input::Action::Insert);
    s.app_mut().apply(slot_input::Action::QuickMenu);
    assert!(
        !matches!(s.app().phase(), slot::app::Phase::QuickMenu { .. }),
        "a menu opened over a seated cart"
    );
}

#[test]
fn both_b_and_menu_take_the_about_screen_back_to_the_quick_menu() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    for out in [
        slot_input::Action::GbaDown(slot_input::Btn::B),
        slot_input::Action::QuickMenu,
    ] {
        let (mut s, _motor) = common::session_with_platform(d.path());
        s.app_mut().apply(slot_input::Action::QuickMenu);
        for _ in 0..slot_ui::QuickRow::SystemSettings.position() {
            s.app_mut()
                .apply(slot_input::Action::GbaDown(slot_input::Btn::Down));
        }
        s.app_mut()
            .apply(slot_input::Action::GbaDown(slot_input::Btn::A));
        for _ in 0..slot_ui::QuickRow::About.position() {
            s.app_mut()
                .apply(slot_input::Action::GbaDown(slot_input::Btn::Down));
        }
        s.app_mut()
            .apply(slot_input::Action::GbaDown(slot_input::Btn::A));
        assert!(matches!(s.app().phase(), slot::app::Phase::About));
        s.app_mut().apply(out);
        assert_eq!(
            s.app().quick_menu(),
            Some(slot_ui::QuickRow::About),
            "{out:?} did not take the label back to the menu"
        );
    }
}

#[test]
fn holding_a_on_about_no_longer_enables_debug_logging() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let (mut s, _motor) = common::session_with_platform(d.path());
    slot::linkcfg::write_log_level(d.path(), slot::linkcfg::LogLevel::Info).expect("set info");
    let a = s.app_mut();
    a.apply(slot_input::Action::QuickMenu);
    for _ in 0..slot_ui::QuickRow::SystemSettings.position() {
        a.apply(slot_input::Action::GbaDown(slot_input::Btn::Down));
    }
    a.apply(slot_input::Action::GbaDown(slot_input::Btn::A));
    for _ in 0..slot_ui::QuickRow::About.position() {
        a.apply(slot_input::Action::GbaDown(slot_input::Btn::Down));
    }
    a.apply(slot_input::Action::GbaDown(slot_input::Btn::A));
    assert!(matches!(a.phase(), Phase::About));

    a.apply(slot_input::Action::GbaDown(slot_input::Btn::A));
    for _ in 0..70 {
        a.update(1.0 / 60.0);
    }

    assert_eq!(
        slot::linkcfg::read_log_level(d.path()),
        slot::linkcfg::LogLevel::Info,
        "holding A on About still changed the log level"
    );
    assert_eq!(a.about_page(), slot_ui::AboutPage::Thanks);
    assert_eq!(a.toast(), None, "holding A on About showed a debug banner");
}

#[test]
fn short_a_on_about_opens_the_thanks_page() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let (mut s, _motor) = common::session_with_platform(d.path());
    let a = s.app_mut();
    a.apply(slot_input::Action::QuickMenu);
    for _ in 0..slot_ui::QuickRow::SystemSettings.position() {
        a.apply(slot_input::Action::GbaDown(slot_input::Btn::Down));
    }
    a.apply(slot_input::Action::GbaDown(slot_input::Btn::A));
    for _ in 0..slot_ui::QuickRow::About.position() {
        a.apply(slot_input::Action::GbaDown(slot_input::Btn::Down));
    }
    a.apply(slot_input::Action::GbaDown(slot_input::Btn::A));
    assert!(matches!(a.phase(), Phase::About));
    a.apply(slot_input::Action::GbaUp(slot_input::Btn::A));
    a.apply(slot_input::Action::GbaDown(slot_input::Btn::A));
    a.apply(slot_input::Action::GbaUp(slot_input::Btn::A));
    assert_eq!(a.about_page(), slot_ui::AboutPage::Thanks);

    a.apply(slot_input::Action::GbaDown(slot_input::Btn::B));
    assert_eq!(a.about_page(), slot_ui::AboutPage::Main);
    assert!(matches!(a.phase(), Phase::About));

    a.apply(slot_input::Action::GbaDown(slot_input::Btn::B));
    assert_eq!(a.quick_menu(), Some(slot_ui::QuickRow::About));
}

fn on_shelf(stems: &[&str]) -> (tempfile::TempDir, App) {
    booted_on_shelf(common::tmp_root_with_carts(stems))
}

fn on_shelf_gb(stems: &[&str]) -> (tempfile::TempDir, App) {
    booted_on_shelf(common::tmp_root_with_gb_carts(stems))
}

fn on_shelf_gbc(stems: &[&str]) -> (tempfile::TempDir, App) {
    let d = common::tmp_root_with_gb_carts(stems);
    let gb = d.path().join("Games/GB");
    let gbc = d.path().join("Games/GBC");
    let _ = std::fs::remove_dir(&gbc);
    std::fs::rename(&gb, &gbc).expect("move fixture cartridges into Games/GBC");
    booted_on_shelf(d)
}

fn booted_on_shelf(d: tempfile::TempDir) -> (tempfile::TempDir, App) {
    write_slot_state(
        d.path(),
        &SlotState {
            clock_set: true,
            ..Default::default()
        },
    )
    .unwrap();
    let app = App::boot(d.path());
    (d, app)
}

fn let_it_close(app: &mut App) {
    app.update(0.4);
}

fn let_it_hop(app: &mut App) {
    app.update(0.25);
}

fn start_on(mut pressed: App, mut untouched: App) -> (Option<Core>, f32, bool) {
    fake_picker_faces(&mut pressed);
    fake_picker_faces(&mut untouched);
    pressed.apply(Action::GbaDown(Btn::Start));
    let_it_hop(&mut pressed);
    let_it_hop(&mut untouched);
    let moved = frame(&pressed) != frame(&untouched);
    (pressed.core_picker(), pressed.shelf_shake(), moved)
}

#[test]
fn start_opens_a_single_core_picker_on_a_game_boy_cart() {
    let (_d, gb) = on_shelf_gb(&["Tetris", "Zzz"]);
    let (_twin, gb_twin) = on_shelf_gb(&["Tetris", "Zzz"]);
    let (picker, shake, moved) = start_on(gb, gb_twin);
    assert_eq!(picker, Some(Core::Mgba), "GB should show its one core");
    assert_eq!(shake, 0.0, "GB's single core picker should not shake");
    assert!(moved, "START should still lift the GB board");
}

#[test]
fn start_on_the_shelf_opens_the_core_picker_on_the_carts_current_core() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    assert_eq!(app.selected_stem(), Some("Emerald"));

    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(
        app.core_picker(),
        Some(Core::Mgba),
        "a cart with no line of its own runs the default core"
    );
    app.apply(Action::GbaDown(Btn::B));
    let_it_close(&mut app);

    slot_store::write_selected_core(d.path(), "Emerald", Core::Gpsp).unwrap();
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(
        app.core_picker(),
        Some(Core::Gpsp),
        "the chip should start in the core the cart already uses"
    );
}

#[test]
fn shoulders_do_not_switch_carts_while_the_core_picker_is_open() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    assert!(app.core_picker().is_some());

    app.apply(Action::GbaDown(Btn::L1));
    app.apply(Action::GbaDown(Btn::R1));

    assert_eq!(
        app.selected_stem(),
        Some("Emerald"),
        "L1/R1 moved the shelf while the core picker owned the input"
    );
    assert!(
        app.core_picker().is_some(),
        "the core picker closed on a shoulder press"
    );
}

#[test]
fn choosing_a_core_writes_it_and_closes() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::A));

    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Gpsp);
    assert_eq!(
        slot_store::core_for(d.path(), "Zzz"),
        Core::Mgba,
        "the choice landed on a cart the shelf was not on"
    );
    app.update(0.6);
    assert!(app.core_picker().is_some(), "the 900 ms exchange + close is still playing at 0.6 s");
    app.update(0.7);
    assert_eq!(
        app.core_picker(),
        None,
        "the picker stayed open after a choice"
    );
}

#[test]
fn gb_uses_the_single_main_model_with_gba_family_standbys_and_persists_swap() {
    use slot::core_picker::GbaFocus;
    // The standard fixture installs mGBA and gpSP; GB's shared companion board shows gpSP.
    let (d, mut app) = on_shelf_gb(&["Tetris", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Gpsp]);
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        app.core_picker(),
        Some(Core::Gpsp),
        "focus moved to the standby chip"
    );
    assert_eq!(
        app.core_picker_active(),
        Some(Core::Mgba),
        "arrow keys do not live-switch"
    );
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));

    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(
        app.core_picker_standby(),
        vec![Core::Mgba],
        "outgoing core returns to standby"
    );
    app.update(0.6);
    assert!(app.core_picker().is_some(), "GB swap is still playing at 0.6 s");
    app.update(0.7);
    assert_eq!(app.core_picker(), None);
    assert_eq!(slot_store::core_for(d.path(), "Tetris"), Core::Gpsp);

    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(
        app.core_picker(),
        Some(Core::Gpsp),
        "GB reopens on the persisted choice"
    );
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba]);
}

#[test]
fn gb_shared_companion_board_lists_gpsp_and_optional_arqgba_and_focus_wraps() {
    use slot::core_picker::GbaFocus;
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    install_arqgba(d.path());
    let (_d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Gpsp, Core::Arqgba]);
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(1)));
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        app.core_picker(),
        Some(Core::Mgba),
        "focus wraps back to the main core"
    );
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));
    app.apply(Action::GbaDown(Btn::Left));
    assert_eq!(
        app.core_picker(),
        Some(Core::Arqgba),
        "left wraps to the bottom standby"
    );
}

#[test]
fn gb_picker_draws_photographic_labels_and_restored_companion_modules_with_shared_gbc_chrome() {
    use slot::core_picker::GbaFocus;
    use slot_ui::gb_picker as gp;
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    install_arqgba(d.path());
    let (_d, mut app) = booted_on_shelf(d);
    let f = fake_picker_faces(&mut app);
    let swap = fake_swap_faces(&mut app);
    let highlight = TexId::from_raw(940);
    let caret = TexId::from_raw(942);
    let extension = TexId::from_raw(943);
    let modules: Vec<TexId> = (0..Core::EVERY.len())
        .map(|i| TexId::from_raw(950 + i))
        .collect();
    app.set_gbc_art_faces(extension, modules.clone(), highlight, caret);
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));
    let out = frame(&app);

    // New full-size photographic GB plate, original lid and restored right-hand companion board.
    let (_, stage) = tex_at(&out, f.board).expect("GB photographic stage drawn");
    assert!(near(
        stage,
        [gp::STAGE_X, gp::STAGE_Y, gp::STAGE_W, gp::STAGE_H]
    ));
    let (_, ext) = tex_at(&out, extension).expect("restored sage-olive expansion board drawn");
    assert!(near(
        ext,
        [
            gp::EXTENSION_X.round(),
            gp::EXTENSION_Y.round(),
            gp::EXTENSION_W,
            gp::EXTENSION_H
        ]
    ));
    assert!((alpha_of(&out, extension).unwrap() - 1.0).abs() < 1e-4);

    // Only the active-core label is overlaid on the baked GB motherboard. The cloud-save QFP
    // and both core photographs are already part of the approved stage art.
    let (_, label) = tex_at(&out, f.chips[0]).expect("active mGBA photographic label drawn");
    assert!(near(
        label,
        [
            gp::CORE_LABEL_X,
            gp::CORE_LABEL_Y,
            gp::CORE_LABEL_W,
            gp::CORE_LABEL_H
        ]
    ));
    // arqGBA prefers the upper bay, gpSP the lower; both are installed in this fixture.
    let (_, arm) = tex_at(&out, modules[Core::Arqgba.index()]).expect("upper arqGBA module drawn");
    let (ax, ay, aw, ah) = gp::extension_bay_rect(0);
    assert!(near(arm, [ax.round(), ay.round(), aw, ah]));
    let (_, gpsp) = tex_at(&out, modules[Core::Gpsp.index()]).expect("lower gpSP module drawn");
    let (gx, gy, gw, gh) = gp::extension_bay_rect(1);
    assert!(near(gpsp, [gx.round(), gy.round(), gw, gh]));
    assert!((alpha_of(&out, modules[Core::Arqgba.index()]).unwrap() - gp::STANDBY_REST_ALPHA).abs() < 1e-4);
    assert!((alpha_of(&out, modules[Core::Gpsp.index()]).unwrap() - gp::STANDBY_REST_ALPHA).abs() < 1e-4);
    assert!(tex_at(&out, modules[Core::Mgba.index()]).is_none(), "mGBA lives on the GB motherboard, not the tray");

    // GBC's own white rounded bracket and caret frame the photographic mGBA QFP full-size.
    let (_, ring) = tex_at(&out, highlight).expect("shared GBC full-size bracket drawn");
    assert!(near(
        ring,
        [
            gp::CORE_FRAME_X,
            gp::CORE_FRAME_Y,
            gp::CORE_FRAME_W,
            gp::CORE_FRAME_H
        ]
    ));
    let (_, arrow) = tex_at(&out, caret).expect("shared downward caret drawn above mGBA");
    assert!(near(arrow, [gp::CARET_X, gp::CARET_Y, gp::CARET_W, gp::CARET_H]));

    // Right moves focus to gpSP in the physically lower bay: it lifts and brightens, its bracket
    // is the shared rotated caret variant, and the active main label stays painted on mGBA.
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    let out = frame(&app);
    let (_, lower) = tex_at(&out, modules[Core::Gpsp.index()]).expect("focused gpSP module drawn");
    assert!(near(
        lower,
        [
            gpsp[0],
            (gy - gp::STANDBY_LIFT).round(),
            gpsp[2],
            gpsp[3]
        ]
    ));
    assert!((alpha_of(&out, modules[Core::Gpsp.index()]).unwrap() - 1.0).abs() < 1e-4);
    let (bx, by, bw, bh) = gp::extension_bay_box(1);
    let (_, standby_ring) = tex_at(&out, highlight).expect("GBC bracket around focused gpSP");
    assert!(near(
        standby_ring,
        [bx.round(), (by - gp::STANDBY_LIFT).round(), bw, bh]
    ));
    let (_, _, turn) = turned_at(&out, caret).expect("turned GBC caret beside focused gpSP");
    assert!((turn + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert!(tex_at(&out, f.chips[0]).is_some(), "focusing gpSP does not promote or relabel it yet");

    // A starts the 900 ms dual-chip exchange: the baked main label is hidden under the empty
    // socket, arqGBA stays untouched on the upper bay, and both swapping sprites fly.
    app.apply(Action::GbaDown(Btn::A));
    app.update(0.03);
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba, Core::Arqgba]);
    let out = frame(&app);
    assert!(
        tex_at(&out, f.chips[Core::Gpsp.index()]).is_none(),
        "old main label patch must be hidden during the exchange"
    );
    assert!(tex_at(&out, swap.socket).is_some(), "empty main QFP socket covers the baked chip");
    assert!(
        tex_at(&out, modules[Core::Arqgba.index()]).is_some(),
        "untouched arqGBA remains on the upper bay"
    );
    assert!(
        tex_at(&out, modules[Core::Mgba.index()]).is_none(),
        "outgoing mGBA is drawn by the swap overlay instead of the idle standby texture"
    );
    let (_, incoming_on) = swap.pair(Platform::Gb, Core::Gpsp);
    assert!(turned_at(&out, swap.pair(Platform::Gb, Core::Mgba).0).is_some());
    assert!(turned_at(&out, incoming_on).is_some(), "at press the lit overlay is still fading");

    // Mid-flight: incoming gpSP is on the upper lane, outgoing mGBA on the lower lane.
    app.update(0.39);
    let out = frame(&app);
    let (_, in_rect, _) = turned_at(&out, swap.pair(Platform::Gb, Core::Gpsp).0)
        .expect("incoming gpSP off-LED sprite");
    let (_, out_rect, _) = turned_at(&out, swap.pair(Platform::Gb, Core::Mgba).0)
        .expect("outgoing mGBA off-LED sprite");
    let in_cy = in_rect[1] + in_rect[3] / 2.0;
    let out_cy = out_rect[1] + out_rect[3] / 2.0;
    assert!(in_cy < out_cy - 80.0, "upper/lower lanes too close: {in_cy} vs {out_cy}");

    // Landed: lit sprites and the new main bracket lock in before the lid closes.
    app.update(0.40);
    let out = frame(&app);
    assert!(turned_at(&out, incoming_on).is_some(), "promoted gpSP sits in U1 with LED on");
    assert!(turned_at(&out, swap.pair(Platform::Gb, Core::Mgba).1).is_some());
    let (_, promoted, _) = turned_at(&out, incoming_on).expect("landed gpSP");
    let (mx, my) = (gp::CORE_FRAME_X, gp::CORE_FRAME_Y);
    assert!(
        (promoted[0] + promoted[2] / 2.0 - (mx + gp::CORE_FRAME_W / 2.0)).abs() < 2.0
            && (promoted[1] + promoted[3] / 2.0 - (my + gp::CORE_FRAME_H / 2.0)).abs() < 12.0,
        "promoted sprite should rest over the GB main QFP: {promoted:?}"
    );
    assert!(tex_at(&out, highlight).is_some(), "main white bracket locks on after landing");
    app.update(0.6);
    assert_eq!(app.core_picker(), None);
}

#[test]
fn gb_single_mgba_still_shows_the_empty_expansion_board() {
    use slot_ui::gb_picker as gp;
    let (d, mut app) = on_shelf_gb(&["Tetris", "Zzz"]);
    let _ = std::fs::remove_dir_all(d.path().join(slot::root::SYSTEM_CORES).join("gpsp"));
    let f = fake_picker_faces(&mut app);
    let highlight = TexId::from_raw(940);
    let caret = TexId::from_raw(942);
    let extension = TexId::from_raw(943);
    let modules: Vec<TexId> = (0..Core::EVERY.len())
        .map(|i| TexId::from_raw(950 + i))
        .collect();
    app.set_gbc_art_faces(extension, modules.clone(), highlight, caret);
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert!(app.core_picker_standby().is_empty());
    let out = frame(&app);
    assert!(tex_at(&out, f.board).is_some());
    let (_, ext) = tex_at(&out, extension).expect("expansion board remains visible with only mGBA");
    assert!(near(
        ext,
        [
            gp::EXTENSION_X.round(),
            gp::EXTENSION_Y.round(),
            gp::EXTENSION_W,
            gp::EXTENSION_H
        ]
    ));
    assert!(modules.iter().all(|id| tex_at(&out, *id).is_none()), "bare expansion must not draw invented standby modules");
    let (_, ring) = tex_at(&out, highlight).expect("mGBA remains selected on the main board");
    assert!(near(
        ring,
        [
            gp::CORE_FRAME_X,
            gp::CORE_FRAME_Y,
            gp::CORE_FRAME_W,
            gp::CORE_FRAME_H
        ]
    ));
}

#[test]
fn gbc_shared_companion_board_lists_installed_gba_family_standbys_and_persists_swap() {
    use slot::core_picker::GbaFocus;
    // Standard fixture: mGBA + gpSP installed; arqGBA is the optional third chip.
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    let gb = d.path().join("Games/GB");
    let gbc = d.path().join("Games/GBC");
    let _ = std::fs::remove_dir(&gbc);
    std::fs::rename(&gb, &gbc).expect("move fixture cartridges into Games/GBC");
    install_arqgba(d.path());
    let (_d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Gpsp, Core::Arqgba]);
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    assert_eq!(
        app.core_picker_active(),
        Some(Core::Mgba),
        "arrows do not live-switch"
    );
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(1)));
    app.apply(Action::GbaDown(Btn::Left));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));

    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba, Core::Arqgba]);
    app.update(0.6);
    assert!(app.core_picker().is_some(), "GBC swap is still playing at 0.6 s");
    app.update(0.7);
    assert_eq!(app.core_picker(), None);
    assert_eq!(slot_store::core_for(_d.path(), "Tetris"), Core::Gpsp);

    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(
        app.core_picker_active(),
        Some(Core::Gpsp),
        "GBC reopens on the persisted chip"
    );
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba, Core::Arqgba]);
}

#[test]
fn gbc_picker_draws_photographic_extension_and_runtime_selected_cores() {
    use slot::core_picker::GbaFocus;
    use slot_ui::gbc_picker as gp;
    let (_d, mut app) = on_shelf_gbc(&["Tetris", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    let ext = TexId::from_raw(950);
    let bracket = TexId::from_raw(951);
    let caret = TexId::from_raw(952);
    let standby_arm = TexId::from_raw(953);
    let standby_gpsp = TexId::from_raw(954);
    let standby_mgba = TexId::from_raw(955);
    let mut standby = vec![TexId::from_raw(0); Core::EVERY.len()];
    standby[Core::Arqgba.index()] = standby_arm;
    standby[Core::Gpsp.index()] = standby_gpsp;
    standby[Core::Mgba.index()] = standby_mgba;
    app.set_gbc_art_faces(ext, standby.clone(), bracket, caret);

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));
    let out = frame(&app);
    let (_, stage) = tex_at(&out, f.board).expect("GBC photographic stage drawn");
    assert!(near(
        stage,
        [gp::STAGE_X, gp::STAGE_Y, gp::STAGE_W, gp::STAGE_H]
    ));
    let (_, board) = tex_at(&out, ext).expect("sage GBC extension board drawn");
    assert!(near(
        board,
        [
            gp::EXTENSION_X.round(),
            gp::EXTENSION_Y.round(),
            gp::EXTENSION_W,
            gp::EXTENSION_H
        ]
    ));
    // mGBA keeps the photographed QFP lettering (label patch) at the approved seat.
    let (_, active) = tex_at(&out, f.chips[0]).expect("mGBA active label patch drawn");
    assert!(near(
        active,
        [
            gp::CORE_LABEL_X,
            gp::CORE_LABEL_Y,
            gp::CORE_LABEL_W,
            gp::CORE_LABEL_H
        ]
    ));
    // Standard fixture installs gpSP: it occupies the lower physical QFP bay. arqGBA is absent
    // and the clean photographic base already contains its unpopulated upper footprint.
    let (bx, by, bw, bh) = gp::extension_bay_rect(1);
    let (_, gp_chip) = tex_at(&out, standby_gpsp).expect("standby gpSP photo sprite drawn");
    assert!(near(gp_chip, [bx.round(), by.round(), bw, bh]));
    assert!(
        tex_at(&out, standby_arm).is_none(),
        "absent arqGBA must not be painted"
    );
    // Approved white rounded bracket frame and downward caret around the active main chip.
    let (_, ring) = tex_at(&out, bracket).expect("white rounded frame drawn");
    assert!(near(
        ring,
        [
            gp::CORE_FRAME_X,
            gp::CORE_FRAME_Y,
            gp::CORE_FRAME_W,
            gp::CORE_FRAME_H
        ]
    ));
    let (_, arrow) = tex_at(&out, caret).expect("white caret drawn");
    assert!(near(
        arrow,
        [gp::CARET_X, gp::CARET_Y, gp::CARET_W, gp::CARET_H]
    ));

    // Focus gpSP: lower-bay sprite lifts, bracket uses the lower QFP body and caret turns right.
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    let out = frame(&app);
    let (_, gp_chip) = tex_at(&out, standby_gpsp).expect("focused gpSP sprite still drawn");
    assert!(near(
        gp_chip,
        [bx.round(), (by - gp::STANDBY_LIFT).round(), bw, bh]
    ));
    let (fx, fy, fw, fh) = gp::extension_bay_box(1);
    let (_, ring) = tex_at(&out, bracket).expect("standby bracket drawn");
    assert!(near(
        ring,
        [fx.round(), (fy - gp::STANDBY_LIFT).round(), fw, fh]
    ));
    let (_, _, turn) = turned_at(&out, caret).expect("standby caret turned right");
    assert!((turn + std::f32::consts::FRAC_PI_2).abs() < 1e-5);

    // Confirm gpSP: the 900 ms dual-chip exchange runs before any close. Both baked label patches
    // are hidden under the empty socket / swap overlay; the idle standby texture is not drawn.
    let swap = fake_swap_faces(&mut app);
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba]);
    let out = frame(&app);
    assert!(tex_at(&out, f.chips[0]).is_none() && tex_at(&out, f.chips[1]).is_none());
    assert!(tex_at(&out, swap.socket).is_some(), "empty QFP socket drawn over the baked main chip");
    assert!(tex_at(&out, ext).is_some(), "clean extension base remains visible");
    assert!(tex_at(&out, standby_mgba).is_none(), "outgoing mGBA uses the swap sprite");
    assert!(turned_at(&out, swap.pair(Platform::Gbc, Core::Gpsp).1).is_some());
    assert!(turned_at(&out, swap.pair(Platform::Gbc, Core::Mgba).0).is_some());

    // Crossing: incoming gpSP above, outgoing mGBA below.
    app.update(0.39);
    let out = frame(&app);
    let (_, in_rect, in_turn) = turned_at(&out, swap.pair(Platform::Gbc, Core::Gpsp).0)
        .expect("incoming gpSP off-LED sprite");
    let (_, out_rect, out_turn) = turned_at(&out, swap.pair(Platform::Gbc, Core::Mgba).0)
        .expect("outgoing mGBA off-LED sprite");
    let in_cy = in_rect[1] + in_rect[3] / 2.0;
    let out_cy = out_rect[1] + out_rect[3] / 2.0;
    assert!(in_cy < out_cy - 75.0, "GBC arcs too close: {in_cy} vs {out_cy}");
    assert!(in_turn < 0.0 && out_turn > 0.0, "opposite banking");

    // Landed: both lit sprites at rest, white bracket locks onto the new main core.
    app.update(0.40);
    let out = frame(&app);
    let (_, incoming_on) = swap.pair(Platform::Gbc, Core::Gpsp);
    let (_, outgoing_on) = swap.pair(Platform::Gbc, Core::Mgba);
    let (_, landed_in, _) = turned_at(&out, incoming_on).expect("promoted gpSP lit in main");
    let (_, landed_out, _) = turned_at(&out, outgoing_on).expect("outgoing mGBA lit in lower bay");
    assert!((landed_in[0] + landed_in[2] / 2.0 - 222.8).abs() < 2.0);
    assert!((landed_in[1] + landed_in[3] / 2.0 - 264.5).abs() < 2.0);
    assert!((landed_out[0] + landed_out[2] / 2.0 - 500.8).abs() < 2.0);
    assert!((landed_out[1] + landed_out[3] / 2.0 - 301.5).abs() < 2.0);
    assert!(tex_at(&out, bracket).is_some(), "main bracket locks after landing");
    app.update(0.6);
    assert_eq!(app.core_picker(), None);
}

#[test]
fn gbc_photographic_extension_base_stays_visible_when_only_mgba_is_installed() {
    use slot::core_picker::GbaFocus;
    use slot_ui::gbc_picker as gp;
    let (d, mut app) = on_shelf_gbc(&["Tetris", "Zzz"]);
    std::fs::remove_dir_all(d.path().join(slot::root::SYSTEM_CORES).join("gpsp")).unwrap();
    let f = fake_picker_faces(&mut app);
    let ext = TexId::from_raw(956);
    let bracket = TexId::from_raw(957);
    let caret = TexId::from_raw(958);
    let standby = vec![TexId::from_raw(959); Core::EVERY.len()];
    app.set_gbc_art_faces(ext, standby.clone(), bracket, caret);
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_standby(), Vec::<Core>::new());
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));
    let out = frame(&app);
    let (_, board) = tex_at(&out, ext).expect("GBC never hides its companion board");
    assert!(near(
        board,
        [
            gp::EXTENSION_X.round(),
            gp::EXTENSION_Y.round(),
            gp::EXTENSION_W,
            gp::EXTENSION_H
        ]
    ));
    let (_, active) = tex_at(&out, f.chips[0]).expect("mGBA remains on the GBC card");
    assert!(near(
        active,
        [
            gp::CORE_LABEL_X,
            gp::CORE_LABEL_Y,
            gp::CORE_LABEL_W,
            gp::CORE_LABEL_H
        ]
    ));
    assert!(
        standby.iter().all(|id| tex_at(&out, *id).is_none()),
        "no standby module may be painted when none is installed"
    );
    // Both unpopulated QFP footprints come from the clean photographic extension base itself.
    assert!(
        tex_at(&out, f.blank).is_none(),
        "legacy outline socket overlay is not used"
    );
}

#[test]
fn gbc_photographic_art_faces_are_non_empty_and_distinct() {
    use slot_ui::gbc_picker as gp;
    assert_eq!(gp::extension_face().w, 392);
    assert!(gp::core_chip_face(Core::Mgba).rgba.iter().any(|v| *v != 0));
    assert!(gp::selection_frame_face().rgba.iter().any(|v| *v != 0));
    assert!(gp::selection_caret_face().rgba.iter().any(|v| *v != 0));
}

#[test]
fn gbc_runtime_overlays_stay_attached_on_standard_and_square_canvases() {
    use slot_ui::gbc_picker as gp;
    let ext = TexId::from_raw(960);
    let bracket = TexId::from_raw(961);
    let caret = TexId::from_raw(962);
    let standby_gpsp = TexId::from_raw(963);
    for canvas in [slot_ui::Canvas::STANDARD, slot_ui::Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let (_d, mut app) = on_shelf_gbc(&["Tetris", "Zzz"]);
            let f = fake_picker_faces(&mut app);
            let mut standby = vec![TexId::from_raw(0); Core::EVERY.len()];
            standby[Core::Gpsp.index()] = standby_gpsp;
            app.set_gbc_art_faces(ext, standby, bracket, caret);
            app.apply(Action::GbaDown(Btn::Start));
            app.update(0.5);
            let out = frame(&app);
            let (dx, dy) = gp::offset();
            let (_, stage) = tex_at(&out, f.board).expect("stage on offset canvas");
            assert!(near(
                stage,
                [gp::STAGE_X + dx, gp::STAGE_Y + dy, gp::STAGE_W, gp::STAGE_H]
            ));
            // The photographed mGBA patch must coincide with the baked QFP lettering. A missing
            // offset here would draw a second shifted "mGBA" on the 640-wide/squared canvas.
            let (_, label) = tex_at(&out, f.chips[0]).expect("active label on offset canvas");
            assert!(near(
                label,
                [
                    gp::CORE_LABEL_X + dx,
                    gp::CORE_LABEL_Y + dy,
                    gp::CORE_LABEL_W,
                    gp::CORE_LABEL_H
                ]
            ));
            let (_, ring) = tex_at(&out, bracket).expect("bracket on offset canvas");
            assert!(near(
                ring,
                [
                    gp::CORE_FRAME_X + dx,
                    gp::CORE_FRAME_Y + dy,
                    gp::CORE_FRAME_W,
                    gp::CORE_FRAME_H
                ]
            ));
            let (_, arrow) = tex_at(&out, caret).expect("caret on offset canvas");
            assert!(near(
                arrow,
                [gp::CARET_X + dx, gp::CARET_Y + dy, gp::CARET_W, gp::CARET_H]
            ));
            let (_, board) = tex_at(&out, ext).expect("extension on offset canvas");
            assert!(near(
                board,
                [
                    (gp::EXTENSION_X + dx).round(),
                    (gp::EXTENSION_Y + dy).round(),
                    gp::EXTENSION_W,
                    gp::EXTENSION_H
                ]
            ));
            let (bx, by, bw, bh) = gp::extension_bay_rect(1);
            let (_, chip) = tex_at(&out, standby_gpsp).expect("standby on offset canvas");
            assert!(near(chip, [(bx + dx).round(), (by + dy).round(), bw, bh]));
        });
    }
}

/// The six cartridge platforms whose opened PCB used to switch cloud-save chips through
/// platform-specific photographic zoom choosers.
#[derive(Clone, Copy, Debug)]
enum PopupPlatform {
    Gba,
    Gb,
    Gbc,
    Fc,
    Sfc,
    Md,
}

fn on_shelf_fc(stems: &[&str]) -> (tempfile::TempDir, App) {
    let d = common::tmp_root_with_md_carts(&[]);
    for stem in stems {
        std::fs::write(
            d.path().join(format!("Games/FC/{stem}.nes")),
            vec![0u8; 0x200],
        )
        .expect("write fc rom");
    }
    booted_on_shelf(d)
}

/// Boot a real shelf/app for one platform and give the opened PCB all of its photographic
/// art faces, so the legacy popup assertions cannot pass merely because photo art was missing.
fn sync_popup_app(platform: PopupPlatform) -> (tempfile::TempDir, App, PickerFaces) {
    let (_d, mut app) = match platform {
        PopupPlatform::Gba => on_shelf(&["Emerald", "Zzz"]),
        PopupPlatform::Gb => on_shelf_gb(&["Tetris", "Zzz"]),
        PopupPlatform::Gbc => on_shelf_gbc(&["Tetris", "Zzz"]),
        PopupPlatform::Fc => on_shelf_fc(&["Mario", "Zzz"]),
        PopupPlatform::Sfc => {
            let d = common::tmp_root_with_sfc_carts(&["STARFALL", "ZELDA"]);
            install_core(d.path(), "supafaust");
            booted_on_shelf(d)
        }
        PopupPlatform::Md => booted_on_shelf(common::tmp_root_with_md_carts(&["matcha", "oolong"])),
    };
    let f = fake_picker_faces(&mut app);
    match platform {
        PopupPlatform::Gba => app.set_gba_tray_face(TexId::from_raw(960)),
        PopupPlatform::Gb | PopupPlatform::Gbc => app.set_gbc_art_faces(
            TexId::from_raw(961),
            Vec::new(),
            TexId::from_raw(962),
            TexId::from_raw(963),
        ),
        PopupPlatform::Fc => app.set_fc_tray_face(TexId::from_raw(964)),
        PopupPlatform::Sfc => app.set_sfc_tray_face(TexId::from_raw(965)),
        PopupPlatform::Md => {
            app.set_md_tray_face(TexId::from_raw(966));
            app.set_md_sync_face(TexId::from_raw(967));
        }
    }
    // These were the photographic chooser's reticle/tag props; with the legacy popup they
    // must stay unused while the centre card shows the marked/lit network-chip face.
    app.set_core_highlight_face(TexId::from_raw(968));
    (_d, app, f)
}

/// The legacy Y-key popup dims the whole canvas with RGB (0.01, 0.02, 0.03) and alpha 0.78.
fn sync_popup_dim(out: &[Draw]) -> Option<(usize, f32)> {
    let w = slot_ui::out_w() as f32;
    let h = slot_ui::out_h() as f32;
    out.iter().enumerate().rev().find_map(|(index, draw)| match *draw {
        Draw::Rect {
            x,
            y,
            w: rw,
            h: rh,
            colour,
        } if x.abs() < 0.01
            && y.abs() < 0.01
            && (rw - w).abs() < 0.01
            && (rh - h).abs() < 0.01
            && (colour[0] - 0.01).abs() < 1e-5
            && (colour[1] - 0.02).abs() < 1e-5
            && (colour[2] - 0.03).abs() < 1e-5 =>
        {
            Some((index, colour[3]))
        }
        _ => None,
    })
}

#[test]
fn every_platform_pcb_uses_the_legacy_centred_foreground_chip_popup_for_sync_routing() {
    let chip_plain = TexId::from_raw(973);
    let chip_lit = TexId::from_raw(974);
    for platform in [
        PopupPlatform::Gba,
        PopupPlatform::Gb,
        PopupPlatform::Gbc,
        PopupPlatform::Fc,
        PopupPlatform::Sfc,
        PopupPlatform::Md,
    ] {
        let (_d, mut app, f) = sync_popup_app(platform);
        app.set_sync_picker_faces(chip_plain, None, Some(chip_lit));
        app.apply(Action::GbaDown(Btn::Start));
        app.update(0.5);
        let before = frame(&app);
        let rest_board = tex_at(&before, f.board)
            .unwrap_or_else(|| panic!("{platform:?}: opened PCB face missing before Y"))
            .1;
        assert!(!app.sync_picker_open());
        app.apply(Action::GbaDown(Btn::Y));
        assert!(
            app.sync_picker_open(),
            "{platform:?}: Y in the opened PCB must open cloud-sync chip routing"
        );

        // At t=0 the legacy popup already owns the centre chip card and dim layer, but both
        // start transparent and small; the underlying PCB is drawn only once at its rest seat.
        let start = frame(&app);
        let (start_chip_idx, start_chip) = tex_at(&start, chip_lit)
            .unwrap_or_else(|| panic!("{platform:?}: foreground network-chip card missing"));
        assert!(tex_at(&start, chip_plain).is_none(), "{platform:?}: lit card preferred");
        let (start_dim_idx, start_dim) = sync_popup_dim(&start)
            .unwrap_or_else(|| panic!("{platform:?}: legacy dim layer missing"));
        let start_board_idx = tex_at(&start, f.board)
            .unwrap_or_else(|| panic!("{platform:?}: regular PCB should remain underneath"))
            .0;
        assert!(start_board_idx < start_dim_idx && start_dim_idx < start_chip_idx,
            "{platform:?}: dim layer and popup chip must sit in front of the opened PCB");
        assert_eq!(tex_all(&start, f.board).len(), 1,
            "{platform:?}: PCB must not be redrawn as a zoomed photo chooser");
        assert!((alpha_of(&start, chip_lit).unwrap()).abs() < 1e-6);
        assert!(start_dim.abs() < 1e-6);

        // Legacy geometry: target card is (out_w - 180) capped at 360 wide, 60:46 aspect,
        // centred on the canvas and vertically anchored at y=230-h/2.
        let out_w = slot_ui::out_w() as f32;
        let target_w = (out_w - 180.0).min(360.0);
        let target_h = target_w * slot_ui::NETWORK_H as f32 / slot_ui::NETWORK_W as f32;
        let start_w = target_w * 0.72;
        let start_h = target_h * 0.72;
        assert!(near(start_chip, [
            ((out_w - start_w) / 2.0).round(),
            (230.0 - start_h / 2.0).round(),
            start_w.round(),
            start_h.round(),
        ]), "{platform:?}: first popup frame was not the old centred card: {start_chip:?}");

        // Halfway through the 400 ms grow: the card itself is animating in the foreground.
        app.update(0.2);
        let mid = frame(&app);
        let lift = slot_ui::ease(0.5);
        let mid_w = target_w * (0.72 + 0.28 * lift);
        let mid_h = target_h * (0.72 + 0.28 * lift);
        let mid_chip = tex_at(&mid, chip_lit).unwrap().1;
        assert!(near(mid_chip, [
            ((out_w - mid_w) / 2.0).round(),
            (230.0 - mid_h / 2.0).round(),
            mid_w.round(),
            mid_h.round(),
        ]), "{platform:?}: popup chip did not grow about the centre: {mid_chip:?}");
        assert!((alpha_of(&mid, chip_lit).unwrap() - lift).abs() < 1e-4);
        assert!((sync_popup_dim(&mid).unwrap().1 - 0.78 * lift).abs() < 1e-4);

        // Settled: the old large centred network-chip popup, not a camera push-in on a QFP.
        app.update(0.2);
        let done = frame(&app);
        let (settled_chip_idx, settled_chip) = tex_at(&done, chip_lit)
            .unwrap_or_else(|| panic!("{platform:?}: settled legacy chip popup missing"));
        assert!(near(settled_chip, [
            ((out_w - target_w) / 2.0).round(),
            (230.0 - target_h / 2.0).round(),
            target_w.round(),
            target_h.round(),
        ]), "{platform:?}: settled popup is not the legacy centred chip: {settled_chip:?}");
        assert!((alpha_of(&done, chip_lit).unwrap() - 1.0).abs() < 1e-4);
        let (settled_dim_idx, settled_dim) = sync_popup_dim(&done).expect("legacy dim layer");
        assert!((settled_dim - 0.78).abs() < 1e-4, "{platform:?}: dim alpha {settled_dim}");
        assert!(settled_dim_idx < settled_chip_idx);
        assert_eq!(tex_all(&done, f.board).len(), 1,
            "{platform:?}: legacy popup must leave the opened PCB as a single dimmed backdrop");
        assert!(near_px(tex_at(&done, f.board).unwrap().1, rest_board),
            "{platform:?}: popup moved the PCB instead of using a foreground card");
        assert!(tex_at(&done, chip_plain).is_none());
        assert!(settled_chip[0] >= 0.0 && settled_chip[0] + settled_chip[2] <= out_w);
        assert!(settled_chip[1] > 0.0 && settled_chip[1] + settled_chip[3] < 386.0,
            "{platform:?}: popup chip overlaps the bottom legend");
        let (cancel_idx, cancel) = *tex_all(&done, f.legend[0].0)
            .last()
            .expect("legacy popup legend drawn above the dimmed picker");
        assert!(near(cancel, [44.0, 386.0, f.legend[0].1 as f32, HINT_H as f32]));
        let cancel_alpha = match done[cancel_idx] {
            Draw::Tex { alpha, .. } => alpha,
            _ => unreachable!("tex_at returned a non-text draw"),
        };
        assert!((cancel_alpha - 1.0).abs() < 1e-4);

        // B dismisses the foreground popup and returns to the regular opened PCB.
        app.apply(Action::GbaDown(Btn::B));
        assert!(!app.sync_picker_open(), "{platform:?}: B must close the popup");
        let closed = frame(&app);
        assert!(tex_at(&closed, chip_lit).is_none());
        assert!(sync_popup_dim(&closed).is_none());
    }
}

#[test]
fn legacy_sync_popup_stays_centred_on_wide_standard_and_square_canvases() {
    for canvas in [
        slot_ui::Canvas::WIDE,
        slot_ui::Canvas::STANDARD,
        slot_ui::Canvas::SQUARE,
    ] {
        slot_ui::with_canvas(canvas, || {
            let chip_lit = TexId::from_raw(974);
            let (_d, mut app, f) = sync_popup_app(PopupPlatform::Gb);
            app.set_sync_picker_faces(TexId::from_raw(973), None, Some(chip_lit));
            app.apply(Action::GbaDown(Btn::Start));
            app.update(0.5);
            app.apply(Action::GbaDown(Btn::Y));
            app.update(0.4);
            assert!(app.sync_picker_open());
            let out = frame(&app);
            let w = slot_ui::out_w() as f32;
            let h = slot_ui::out_h() as f32;
            let target_w = (w - 180.0).min(360.0);
            let target_h = target_w * slot_ui::NETWORK_H as f32 / slot_ui::NETWORK_W as f32;
            let chip = tex_at(&out, chip_lit).expect("legacy foreground chip popup").1;
            assert!(near(chip, [
                ((w - target_w) / 2.0).round(),
                (230.0 - target_h / 2.0).round(),
                target_w.round(),
                target_h.round(),
            ]), "{canvas:?}: popup off centre: {chip:?} on {w}x{h}");
            let (dim_idx, dim) = sync_popup_dim(&out).expect("full-canvas legacy dim layer");
            assert!(dim_idx < tex_at(&out, chip_lit).unwrap().0);
            assert!((dim - 0.78).abs() < 1e-4);
            assert_eq!(tex_all(&out, f.board).len(), 1);
            let cancel = tex_all(&out, f.legend[0].0)
                .last()
                .expect("legacy popup legend")
                .1;
            assert!(near(cancel, [44.0, 386.0, f.legend[0].1 as f32, HINT_H as f32]));
        });
    }
}

#[test]
fn legacy_sync_popup_slides_the_chip_cards_vertically_when_switching() {
    let plain = TexId::from_raw(973);
    let lit = TexId::from_raw(974);
    let next_plain = TexId::from_raw(983);
    let next_lit = TexId::from_raw(984);
    let (_d, mut app, _f) = sync_popup_app(PopupPlatform::Gba);
    app.set_sync_picker_faces(plain, None, Some(lit));
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    app.apply(Action::GbaDown(Btn::Y));
    app.update(0.4);
    let settled = frame(&app);
    assert!(near(tex_at(&settled, lit).expect("settled lit chip").1, [180.0, 92.0, 360.0, 276.0]));

    // The frontend publishes the newly highlighted chip together with the one it replaces.
    app.set_sync_picker_faces(next_plain, Some(plain), Some(next_lit));
    let switched_at = app.now();
    app.update(0.09);
    let now = app.now();
    let swap = ((now.saturating_sub(switched_at) as f32 / 1000.0) / 0.18).clamp(0.0, 1.0);
    assert!(swap > 0.0 && swap < 1.0, "expected to sample mid-swap, got {swap}");
    let give = slot_ui::ease(swap);
    let slide = 26.0 * (1.0 - give);
    let mid = frame(&app);
    let outgoing = tex_at(&mid, plain).expect("outgoing chip sliding out");
    let incoming = tex_at(&mid, next_plain).expect("incoming chip sliding in");
    assert!(near(outgoing.1, [
        180.0,
        (92.0 - slide).round(),
        (360.0 * (1.0 - 0.05 * give)).round(),
        (276.0 * (1.0 - 0.05 * give)).round(),
    ]), "outgoing chip rect {:?}", outgoing.1);
    assert!(near(incoming.1, [
        180.0,
        (92.0 + slide * 0.6).round(),
        360.0,
        276.0,
    ]), "incoming chip rect {:?}", incoming.1);
    assert!(incoming.1[1] > outgoing.1[1], "up/down switching slides vertically");
    assert!((alpha_of(&mid, plain).unwrap() - (1.0 - give)).abs() < 1e-4);
    assert!((alpha_of(&mid, next_plain).unwrap() - give).abs() < 1e-4);
    assert!(tex_at(&mid, lit).is_none() && tex_at(&mid, next_lit).is_none(),
        "mid-swap should show the two sliding cards, not the settled lit card");

    app.update(0.1);
    let done = frame(&app);
    assert!(tex_at(&done, plain).is_none() && tex_at(&done, next_plain).is_none());
    let settled_next = tex_at(&done, next_lit).expect("new chip settled and lit");
    assert!(near(settled_next.1, [180.0, 92.0, 360.0, 276.0]));
    assert!((alpha_of(&done, next_lit).unwrap() - 1.0).abs() < 1e-4);
}



#[test]
fn gb_long_press_opens_the_photo_card_and_sweeps_ice_blue_light_across_its_cloud_lens() {
    use slot::app::ShelfSync;
    use slot::sync_job::SYNC_HOLD_MS;
    use slot_ui::gb_picker as gp;
    let (_d, mut app) = on_shelf_gb(&["Tetris", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    app.set_gbc_art_faces(
        TexId::from_raw(980),
        Vec::new(),
        TexId::from_raw(981),
        TexId::from_raw(982),
    );
    let leds: Vec<TexId> = (0..gp::CLOUD_LED_SWEEP_FRAMES)
        .map(|i| TexId::from_raw(1100 + i))
        .collect();
    app.set_gb_cloud_led_frames(leds.clone());

    app.apply(Action::GbaDown(Btn::Y));
    assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
    // Early in the long press the photo cartridge is opening continuously. Its baked mint lens
    // is still untouched because the animated preview window has not started yet.
    app.update(0.2);
    let early = frame(&app);
    let early_board = tex_at(&early, f.board).expect("photographic GB board during hold");
    assert!((alpha_of(&early, f.board).unwrap() - 1.0).abs() < 1e-6);
    assert!(!near(
        early_board.1,
        [gp::STAGE_X, gp::STAGE_Y, gp::STAGE_W, gp::STAGE_H]
    ));
    assert!(leds.iter().all(|id| tex_at(&early, *id).is_none()));

    // At 1.0 s the preview is active (starts at 518 ms): the ice-blue packet frame is drawn on
    // the right QFP's lens, mapped through the settled stage rectangle, and no legacy chip opens.
    app.update(0.8);
    let now = 1_000u64;
    assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
    const SYNC_PREVIEW_MS: u64 = 1_100;
    let preview_start = SYNC_HOLD_MS - SYNC_PREVIEW_MS;
    let activity = |elapsed_ms: u64| -> (f32, f32, f32) {
        let q = ((elapsed_ms.saturating_sub(preview_start)) as f32 / SYNC_PREVIEW_MS as f32)
            .clamp(0.0, 1.0);
        let entry = (q / 0.04).clamp(0.0, 1.0);
        let finish = slot_ui::ease(((q - 0.72) / 0.28).clamp(0.0, 1.0));
        let cycles = q * 1_100.0 / 1_000.0 / 1.10;
        (cycles, entry * (1.0 - finish), finish)
    };
    let (cycles, alpha, _) = activity(now);
    let pos = 0.5 - 0.5 * (cycles * std::f32::consts::TAU).cos();
    let frame_at = |cycles: f32| -> usize {
        let pos = 0.5 - 0.5 * (cycles * std::f32::consts::TAU).cos();
        (pos * (gp::CLOUD_LED_SWEEP_FRAMES - 1) as f32).round() as usize
    };
    let sweep = frame(&app);
    let expected_index = frame_at(cycles);
    assert_eq!((pos * 23.0).round() as usize, expected_index);
    let (_, lens) = tex_at(&sweep, leds[expected_index]).expect("ice-blue LED frame drawn");
    assert!(near(
        lens,
        [
            gp::STAGE_X + gp::STAGE_W * gp::CLOUD_LED_TEX_X as f32 / gp::TEX_W,
            gp::STAGE_Y + gp::STAGE_H * gp::CLOUD_LED_TEX_Y as f32 / gp::TEX_H,
            gp::STAGE_W * gp::CLOUD_LED_TEX_W as f32 / gp::TEX_W,
            gp::STAGE_H * gp::CLOUD_LED_TEX_H as f32 / gp::TEX_H
        ]
    ));
    assert!((alpha_of(&sweep, leds[expected_index]).unwrap() - alpha).abs() < 1e-4);
    assert!(
        (alpha - 1.0).abs() < 1e-4,
        "full ice-blue preview at {now} ms"
    );
    assert!(leds
        .iter()
        .enumerate()
        .all(|(i, id)| i == expected_index || alpha_of(&sweep, *id).is_none()));
    assert!(
        tex_at(&sweep, f.board).is_some(),
        "photo board stays behind LED overlay"
    );

    // Into the last 28%: the packet fades out over the original green photo as the preview
    // prepares to accept. The envelope is shared with GBA, but GB needs no full-stage overlay
    // because its master photo already bakes the solid mint end state.
    app.update(0.4);
    let fade_ms = 1_400u64;
    assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
    let (cycles, fading, _) = activity(fade_ms);
    let fading_index = frame_at(cycles);
    let fading_frame = frame(&app);
    let fading_alpha = alpha_of(&fading_frame, leds[fading_index]).expect("fading LED frame");
    assert!((fading_alpha - fading).abs() < 1e-4);
    assert!(
        fading_alpha > 0.5 && fading_alpha < 0.99,
        "alpha {fading_alpha}"
    );

    // Releasing before the threshold cancels: the frozen packet fades with the closing shell,
    // then disappears completely back onto the original lit green photograph.
    app.apply(Action::GbaUp(Btn::Y));
    assert!(matches!(app.shelf_sync(), ShelfSync::Unholding { .. }));
    app.update(0.16);
    let closing = frame(&app);
    let closing_alpha = alpha_of(&closing, leds[fading_index]).expect("fading during close");
    assert!((closing_alpha - fading_alpha * 0.5).abs() < 1e-3);
    app.update(0.2);
    let idle = frame(&app);
    assert!(leds.iter().all(|id| alpha_of(&idle, *id).is_none()));
}

#[test]
fn custom_sync_qfp_art_pauses_the_opaque_gb_and_gbc_master_photo_lens_patches() {
    // GB: its sweep frames are opaque patches cut from the baked 云存档 photo. With a mod's
    // replacement QFP already painted into the board, drawing one would restore the old chip.
    let (_d, mut gb) = on_shelf_gb(&["Tetris", "Zzz"]);
    let gb_faces = fake_picker_faces(&mut gb);
    gb.set_gbc_art_faces(
        TexId::from_raw(2100),
        Vec::new(),
        TexId::from_raw(2101),
        TexId::from_raw(2102),
    );
    let gb_leds: Vec<TexId> = (0..slot_ui::gb_picker::CLOUD_LED_SWEEP_FRAMES)
        .map(|i| TexId::from_raw(2110 + i))
        .collect();
    gb.set_gb_cloud_led_frames(gb_leds.clone());
    gb.set_sync_qfp_custom(true);
    gb.apply(Action::GbaDown(Btn::Y));
    gb.update(1.0);
    let gb_frame = frame(&gb);
    assert!(
        tex_at(&gb_frame, gb_faces.board).is_some(),
        "the custom-QFP GB photo board must stay on screen"
    );
    assert!(
        gb_leds
            .iter()
            .all(|id| tex_at(&gb_frame, *id).is_none()),
        "the opaque GB master-photo patch would paint over custom sync QFP artwork"
    );

    // GBC uses its own opaque patches at a different QFP seat, with the same protection.
    let (_d, mut gbc) = on_shelf_gbc(&["Tetris", "Zzz"]);
    let gbc_faces = fake_picker_faces(&mut gbc);
    gbc.set_gbc_art_faces(
        TexId::from_raw(2160),
        Vec::new(),
        TexId::from_raw(2161),
        TexId::from_raw(2162),
    );
    let gbc_leds: Vec<TexId> = (0..slot_ui::gbc_picker::CLOUD_LED_SWEEP_FRAMES)
        .map(|i| TexId::from_raw(2170 + i))
        .collect();
    gbc.set_gbc_cloud_led_frames(gbc_leds.clone());
    gbc.set_sync_qfp_custom(true);
    gbc.apply(Action::GbaDown(Btn::Y));
    gbc.update(1.0);
    let gbc_frame = frame(&gbc);
    assert!(
        tex_at(&gbc_frame, gbc_faces.board).is_some(),
        "the custom-QFP GBC photo board must stay on screen"
    );
    assert!(
        gbc_leds
            .iter()
            .all(|id| tex_at(&gbc_frame, *id).is_none()),
        "the opaque GBC master-photo patch would paint over custom sync QFP artwork"
    );
}

#[test]
fn gb_long_press_photo_and_led_overlay_follow_standard_and_square_canvas_offsets() {
    use slot_ui::gb_picker as gp;
    for canvas in [slot_ui::Canvas::STANDARD, slot_ui::Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let (_d, mut app) = on_shelf_gb(&["Tetris", "Zzz"]);
            let f = fake_picker_faces(&mut app);
            app.set_gbc_art_faces(
                TexId::from_raw(996),
                Vec::new(),
                TexId::from_raw(997),
                TexId::from_raw(998),
            );
            let leds: Vec<TexId> = (0..gp::CLOUD_LED_SWEEP_FRAMES)
                .map(|i| TexId::from_raw(1300 + i))
                .collect();
            app.set_gb_cloud_led_frames(leds.clone());
            app.apply(Action::GbaDown(Btn::Y));
            app.update(1.0);
            let out = frame(&app);
            let (dx, dy) = gp::offset();
            let board = tex_at(&out, f.board).expect("opened offset photo board").1;
            assert!(near(
                board,
                [gp::STAGE_X + dx, gp::STAGE_Y + dy, gp::STAGE_W, gp::STAGE_H]
            ));
            let led = leds
                .iter()
                .find_map(|id| tex_at(&out, *id).map(|(_, rect)| rect))
                .expect("activity packet on offset canvas");
            assert!(near(
                led,
                [
                    gp::STAGE_X + dx + gp::STAGE_W * gp::CLOUD_LED_TEX_X as f32 / gp::TEX_W,
                    gp::STAGE_Y + dy + gp::STAGE_H * gp::CLOUD_LED_TEX_Y as f32 / gp::TEX_H,
                    gp::STAGE_W * gp::CLOUD_LED_TEX_W as f32 / gp::TEX_W,
                    gp::STAGE_H * gp::CLOUD_LED_TEX_H as f32 / gp::TEX_H
                ]
            ));
        });
    }
}



#[test]
fn gbc_long_press_opens_the_photo_card_and_sweeps_ice_blue_light_across_its_cloud_lens() {
    use slot::app::ShelfSync;
    use slot::sync_job::SYNC_HOLD_MS;
    use slot_ui::gbc_picker as gp;
    let (_d, mut app) = on_shelf_gbc(&["Tetris", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    app.set_gbc_art_faces(
        TexId::from_raw(980),
        Vec::new(),
        TexId::from_raw(981),
        TexId::from_raw(982),
    );
    let leds: Vec<TexId> = (0..gp::CLOUD_LED_SWEEP_FRAMES)
        .map(|i| TexId::from_raw(1100 + i))
        .collect();
    app.set_gbc_cloud_led_frames(leds.clone());

    app.apply(Action::GbaDown(Btn::Y));
    assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
    // Early in the long press the photo cartridge is opening continuously. Its baked mint lens
    // is still untouched because the animated preview window has not started yet.
    app.update(0.2);
    let early = frame(&app);
    let early_board = tex_at(&early, f.board).expect("photographic GBC board during hold");
    assert!((alpha_of(&early, f.board).unwrap() - 1.0).abs() < 1e-6);
    assert!(!near(
        early_board.1,
        [gp::STAGE_X, gp::STAGE_Y, gp::STAGE_W, gp::STAGE_H]
    ));
    assert!(leds.iter().all(|id| tex_at(&early, *id).is_none()));

    // At 1.0 s the preview is active (starts at 518 ms): the ice-blue packet frame is drawn on
    // the right QFP's lens, mapped through the settled stage rectangle, and no legacy chip opens.
    app.update(0.8);
    let now = 1_000u64;
    assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
    const SYNC_PREVIEW_MS: u64 = 1_100;
    let preview_start = SYNC_HOLD_MS - SYNC_PREVIEW_MS;
    let activity = |elapsed_ms: u64| -> (f32, f32, f32) {
        let q = ((elapsed_ms.saturating_sub(preview_start)) as f32 / SYNC_PREVIEW_MS as f32)
            .clamp(0.0, 1.0);
        let entry = (q / 0.04).clamp(0.0, 1.0);
        let finish = slot_ui::ease(((q - 0.72) / 0.28).clamp(0.0, 1.0));
        let cycles = q * 1_100.0 / 1_000.0 / 1.10;
        (cycles, entry * (1.0 - finish), finish)
    };
    let (cycles, alpha, _) = activity(now);
    let pos = 0.5 - 0.5 * (cycles * std::f32::consts::TAU).cos();
    let frame_at = |cycles: f32| -> usize {
        let pos = 0.5 - 0.5 * (cycles * std::f32::consts::TAU).cos();
        (pos * (gp::CLOUD_LED_SWEEP_FRAMES - 1) as f32).round() as usize
    };
    let sweep = frame(&app);
    let expected_index = frame_at(cycles);
    assert_eq!((pos * 23.0).round() as usize, expected_index);
    let (_, lens) = tex_at(&sweep, leds[expected_index]).expect("ice-blue LED frame drawn");
    assert!(near(
        lens,
        [
            gp::STAGE_X + gp::STAGE_W * gp::CLOUD_LED_TEX_X as f32 / gp::TEX_W,
            gp::STAGE_Y + gp::STAGE_H * gp::CLOUD_LED_TEX_Y as f32 / gp::TEX_H,
            gp::STAGE_W * gp::CLOUD_LED_TEX_W as f32 / gp::TEX_W,
            gp::STAGE_H * gp::CLOUD_LED_TEX_H as f32 / gp::TEX_H
        ]
    ));
    assert!((alpha_of(&sweep, leds[expected_index]).unwrap() - alpha).abs() < 1e-4);
    assert!(
        (alpha - 1.0).abs() < 1e-4,
        "full ice-blue preview at {now} ms"
    );
    assert!(leds
        .iter()
        .enumerate()
        .all(|(i, id)| i == expected_index || alpha_of(&sweep, *id).is_none()));
    assert!(
        tex_at(&sweep, f.board).is_some(),
        "photo board stays behind LED overlay"
    );

    // Into the last 28%: the packet fades out over the original green photo as the preview
    // prepares to accept. The envelope is shared with GBA, but GBC needs no full-stage overlay
    // because its master photo already bakes the solid mint end state.
    app.update(0.4);
    let fade_ms = 1_400u64;
    assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
    let (cycles, fading, _) = activity(fade_ms);
    let fading_index = frame_at(cycles);
    let fading_frame = frame(&app);
    let fading_alpha = alpha_of(&fading_frame, leds[fading_index]).expect("fading LED frame");
    assert!((fading_alpha - fading).abs() < 1e-4);
    assert!(
        fading_alpha > 0.5 && fading_alpha < 0.99,
        "alpha {fading_alpha}"
    );

    // Releasing before the threshold cancels: the frozen packet fades with the closing shell,
    // then disappears completely back onto the original lit green photograph.
    app.apply(Action::GbaUp(Btn::Y));
    assert!(matches!(app.shelf_sync(), ShelfSync::Unholding { .. }));
    app.update(0.16);
    let closing = frame(&app);
    let closing_alpha = alpha_of(&closing, leds[fading_index]).expect("fading during close");
    assert!((closing_alpha - fading_alpha * 0.5).abs() < 1e-3);
    app.update(0.2);
    let idle = frame(&app);
    assert!(leds.iter().all(|id| alpha_of(&idle, *id).is_none()));
}

#[test]
fn gbc_long_press_photo_and_led_overlay_follow_standard_and_square_canvas_offsets() {
    use slot_ui::gbc_picker as gp;
    for canvas in [slot_ui::Canvas::STANDARD, slot_ui::Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let (_d, mut app) = on_shelf_gbc(&["Tetris", "Zzz"]);
            let f = fake_picker_faces(&mut app);
            app.set_gbc_art_faces(
                TexId::from_raw(996),
                Vec::new(),
                TexId::from_raw(997),
                TexId::from_raw(998),
            );
            let leds: Vec<TexId> = (0..gp::CLOUD_LED_SWEEP_FRAMES)
                .map(|i| TexId::from_raw(1300 + i))
                .collect();
            app.set_gbc_cloud_led_frames(leds.clone());
            app.apply(Action::GbaDown(Btn::Y));
            app.update(1.0);
            let out = frame(&app);
            let (dx, dy) = gp::offset();
            let board = tex_at(&out, f.board).expect("opened offset photo board").1;
            assert!(near(
                board,
                [gp::STAGE_X + dx, gp::STAGE_Y + dy, gp::STAGE_W, gp::STAGE_H]
            ));
            let led = leds
                .iter()
                .find_map(|id| tex_at(&out, *id).map(|(_, rect)| rect))
                .expect("activity packet on offset canvas");
            assert!(near(
                led,
                [
                    gp::STAGE_X + dx + gp::STAGE_W * gp::CLOUD_LED_TEX_X as f32 / gp::TEX_W,
                    gp::STAGE_Y + dy + gp::STAGE_H * gp::CLOUD_LED_TEX_Y as f32 / gp::TEX_H,
                    gp::STAGE_W * gp::CLOUD_LED_TEX_W as f32 / gp::TEX_W,
                    gp::STAGE_H * gp::CLOUD_LED_TEX_H as f32 / gp::TEX_H
                ]
            ));
        });
    }
}

fn install_arqgba(root: &Path) {
    install_core(root, "arqgba");
}

fn install_core(root: &Path, name: &str) {
    let dylib = if name == "arqgba" { "arq_gba" } else { name };
    let core_dir = root.join(slot::root::SYSTEM_CORES).join(name);
    std::fs::create_dir_all(&core_dir).unwrap();
    std::fs::write(
        core_dir.join(format!(
            "{dylib}_libretro.{}",
            std::env::consts::DLL_EXTENSION
        )),
        b"",
    )
    .unwrap();
}

#[test]
fn a_third_gba_core_is_selectable_and_written() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    install_arqgba(d.path());

    let mut app = App::boot(d.path());
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Gpsp, Core::Arqgba]);
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(
        app.core_picker_gba_focus(),
        Some(slot::core_picker::GbaFocus::Main)
    );

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(
        app.core_picker_gba_focus(),
        Some(slot::core_picker::GbaFocus::Standby(0))
    );
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(
        app.core_picker_gba_focus(),
        Some(slot::core_picker::GbaFocus::Standby(1))
    );

    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        slot_store::core_for(d.path(), "Emerald"),
        Core::Arqgba,
        "confirming arqGBA did not make it the cart's core"
    );
    assert_eq!(
        app.core_picker_active(),
        Some(Core::Arqgba),
        "arqGBA did not move into the single running-core seat U1"
    );
    assert_eq!(
        app.core_picker_standby(),
        vec![Core::Mgba, Core::Gpsp],
        "mGBA did not return to the expansion board as a standby"
    );
    app.update(0.7);
    assert!(app.core_picker().is_some(), "the swap is still in flight at 0.7 s");
    app.update(0.6);
    assert_eq!(app.core_picker(), None);
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_active(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba, Core::Gpsp]);
}

#[test]
fn the_three_core_picker_draws_through_the_swap() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    install_arqgba(d.path());
    let mut app = App::boot(d.path());
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let _ = frame(&app);
    app.apply(Action::GbaDown(Btn::Right));
    let _ = frame(&app);
    app.apply(Action::GbaDown(Btn::Right));
    let _ = frame(&app);
    app.apply(Action::GbaDown(Btn::A));
    let _ = frame(&app);
}

struct BrightPickerFaces {
    base: TexId,
    variants: Vec<TexId>,
    white_frame: TexId,
    white_caret: TexId,
    legacy_ring: TexId,
    legacy_glow: TexId,
    legacy_caret: TexId,
}

/// Wire the production bright-emerald GBA picker textures (fake GPU ids) into a test app.
fn fake_bright_picker_faces(app: &mut App) -> BrightPickerFaces {
    use slot_ui::gba_picker as gp;
    fake_picker_faces(app);
    let variants: Vec<TexId> = (0..gp::BRIGHT_TRAY_LAYOUTS.len())
        .map(|index| TexId::from_raw(970 + index))
        .collect();
    let white_frame = TexId::from_raw(980);
    let white_caret = TexId::from_raw(981);
    app.set_gbc_art_faces(TexId::from_raw(982), Vec::new(), white_frame, white_caret);
    // Distinct legacy textures prove the bright picker never draws the old mint rim,
    // teal underglow or teal-filled caret.
    let legacy_ring = TexId::from_raw(983);
    let legacy_glow = TexId::from_raw(984);
    let legacy_caret = TexId::from_raw(985);
    app.set_core_highlight_face(legacy_ring);
    app.set_core_selection_glow(legacy_glow);
    app.set_core_selection_caret(legacy_caret);
    app.set_gba_tray_face(TexId::from_raw(960));
    app.set_gba_tray_variants(variants.clone());
    BrightPickerFaces {
        base: TexId::from_raw(960),
        variants: variants.clone(),
        white_frame,
        white_caret,
        legacy_ring,
        legacy_glow,
        legacy_caret,
    }
}

#[test]
fn gba_bright_picker_swaps_labels_and_keeps_every_standby_bay_focusable() {
    use slot::core_picker::GbaFocus;
    use slot_ui::gba_picker as gp;
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    install_arqgba(d.path());
    let mut app = App::boot(d.path());
    let f = fake_bright_picker_faces(&mut app);
    let swap = fake_swap_faces(&mut app);
    let (dx, dy) = gp::offset();
    let ex_cx = gp::BRIGHT_EXPANSION_CENTER_X + dx;
    let expected_standby_ring = |bay: usize| -> [f32; 4] {
        let cy = gp::BRIGHT_BAY_CENTERS_Y[bay] + dy - gp::STANDBY_LIFT;
        [
            (ex_cx - gp::WHITE_FRAME_STANDBY_W / 2.0).round(),
            (cy - gp::WHITE_FRAME_STANDBY_H / 2.0).round(),
            gp::WHITE_FRAME_STANDBY_W,
            gp::WHITE_FRAME_STANDBY_H,
        ]
    };
    let ring = |out: &[Draw]| -> [f32; 4] {
        tex_at(out, f.white_frame).expect("focused module has a white selection frame").1
    };

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    let out = frame(&app);
    assert!(tex_at(&out, f.variants[0]).is_some(), "default: arqGBA upper + gpSP lower");
    assert!(tex_at(&out, f.base).is_none(), "live state selects a dedicated variant texture");
    let expected_main = [
        gp::BRIGHT_U1_CENTER_X + dx - gp::WHITE_FRAME_MAIN_W / 2.0,
        gp::BRIGHT_U1_CENTER_Y + dy - gp::WHITE_FRAME_MAIN_H / 2.0,
        gp::WHITE_FRAME_MAIN_W,
        gp::WHITE_FRAME_MAIN_H,
    ];
    assert!(
        near(ring(&out), expected_main),
        "the bright GBA picker must frame U1 with the shared GB/GBC white bracket texture"
    );
    assert!(tex_at(&out, f.white_caret).is_some(), "white downward caret sits above main U1");
    assert!(turned_at(&out, f.white_caret).is_none(), "main caret is not rotated");
    assert!(tex_at(&out, f.legacy_ring).is_none(), "old mint rounded outline must not be drawn");
    assert!(tex_at(&out, f.legacy_glow).is_none(), "old teal underglow must not be drawn");
    assert!(tex_at(&out, f.legacy_caret).is_none(), "old teal-filled caret must not be drawn");
    assert!(turned_at(&out, f.legacy_caret).is_none());

    // Focus order is the picker's stable installed order: gpSP (lower), arqGBA (upper), U1.
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    let out = frame(&app);
    assert!(
        near(ring(&out), expected_standby_ring(1)),
        "gpSP white bracket must sit on the physically lower bay"
    );
    let (_, _, turn) = turned_at(&out, f.white_caret).expect("focused standby gets the white caret");
    assert!((turn + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert!(tex_at(&out, f.white_caret).is_none(), "standby caret is turned, not drawn downward");
    assert!(tex_at(&out, f.legacy_ring).is_none() && tex_at(&out, f.legacy_glow).is_none());
    assert!(tex_at(&out, f.legacy_caret).is_none() && turned_at(&out, f.legacy_caret).is_none());
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(1)));
    assert!(
        near(ring(&frame(&app)), expected_standby_ring(0)),
        "arqGBA white bracket must sit on the physically upper bay"
    );

    // A confirms arqGBA into U1. The outgoing mGBA takes the upper bay arqGBA vacated;
    // the second standby keeps its lower gpSP module instead of duplicating arqGBA.
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.core_picker_active(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba, Core::Gpsp]);
    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Arqgba);
    let out = frame(&app);
    assert!(
        tex_at(&out, swap.bare_gba).is_some(),
        "swap uses the bare emerald companion board, not a baked variant"
    );
    assert!(tex_at(&out, f.variants[0]).is_none() && tex_at(&out, f.variants[2]).is_none());
    assert!(tex_at(&out, swap.socket).is_some(), "empty socket covers baked U1");
    let (_, arm_on) = swap.pair(Platform::Gba, Core::Arqgba);
    let (arm_off, _) = swap.pair(Platform::Gba, Core::Arqgba);
    let (m_out_off, m_out_on) = swap.pair(Platform::Gba, Core::Mgba);
    let (_, gpsp_on) = swap.pair(Platform::Gba, Core::Gpsp);
    assert!(
        tex_at(&out, gpsp_on).is_some(),
        "untouched gpSP stays on the lower bay as a static sprite"
    );
    assert!(turned_at(&out, m_out_off).is_some(), "outgoing mGBA is a flying sprite");
    assert!(turned_at(&out, arm_on).is_some(), "incoming arqGBA starts lit while the LED fades out");

    // Crossing: incoming arqGBA (upper arc, foreground) above outgoing mGBA (lower arc, background).
    app.update(0.42);
    let out = frame(&app);
    let (_, in_rect, in_turn) = turned_at(&out, arm_off).expect("incoming arqGBA off-LED sprite");
    let (_, out_rect, out_turn) = turned_at(&out, m_out_off).expect("outgoing mGBA off-LED sprite");
    let in_cy = in_rect[1] + in_rect[3] / 2.0;
    let out_cy = out_rect[1] + out_rect[3] / 2.0;
    assert!(in_cy < out_cy - 100.0, "GBA arcs need clear separation: {in_cy} vs {out_cy}");
    assert!(in_turn < 0.0 && out_turn > 0.0, "two chips bank in opposite directions");
    assert!(tex_at(&out, swap.socket).is_some());
    assert!(tex_at(&out, swap.shadow).is_some(), "airborne chips cast soft shadows");
    assert!(tex_at(&out, swap.bare_gba).is_some());

    // Touchdown (~720 ms): lit sprites at rest, mint bloom pulses, bracket has not locked yet.
    app.update(0.30);
    let out = frame(&app);
    assert!(turned_at(&out, arm_on).is_some() && turned_at(&out, m_out_on).is_some());
    assert!(turned_at(&out, m_out_off).is_none(), "outgoing LED is lit after touchdown");
    assert!(tex_at(&out, swap.glow).is_some(), "main LED bloom pulses after touchdown");
    assert!(tex_at(&out, f.white_frame).is_none(), "bracket returns only at lock-in");

    // Locked (~820 ms): both lit sprites at rest, white bracket frames the new main core.
    app.update(0.10);
    let out = frame(&app);
    assert!(near(ring(&out), expected_main), "bracket locks onto U1 after landing");
    assert!(tex_at(&out, f.variants[2]).is_none(), "bare board stays through the swap");
    app.update(0.5);
    assert_eq!(app.core_picker(), None, "swap 900 ms + close 320 ms finished");

    // Reopen: the panel is the dynamic mGBA/gpSP board, and both bays are reachable.
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Arqgba));
    let out = frame(&app);
    assert!(tex_at(&out, f.variants[2]).is_some());
    assert!(near(ring(&out), expected_main), "reopened picker frames the new main core");
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert_eq!(app.core_picker_active(), Some(Core::Arqgba), "arrows never live-switch");
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    assert!(
        near(ring(&frame(&app)), expected_standby_ring(0)),
        "mGBA standby must be focusable in the upper bay that arqGBA vacated"
    );
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(1)));
    assert!(
        near(ring(&frame(&app)), expected_standby_ring(1)),
        "gpSP keeps the lower bay"
    );
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main), "focus wraps to U1");
    app.apply(Action::GbaDown(Btn::B));
}

#[test]
fn gba_bright_picker_shows_only_installed_two_core_standby_after_gpsp_is_active() {
    use slot::core_picker::GbaFocus;
    use slot_ui::gba_picker as gp;
    // Standard two-core fixture: mGBA + gpSP, no optional arqGBA pack installed.
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    slot_store::write_selected_core(d.path(), "Emerald", Core::Gpsp).unwrap();
    let mut app = App::boot(d.path());
    let f = fake_bright_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba]);
    let out = frame(&app);
    assert!(
        tex_at(&out, f.variants[6]).is_some(),
        "gpSP active with only mGBA installed: lower mGBA module, upper bay empty"
    );
    assert!(tex_at(&out, f.variants[0]).is_none(), "uninstalled arqGBA must not be displayed");
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    let (dx, dy) = gp::offset();
    let cy = gp::BRIGHT_BAY_CENTERS_Y[1] + dy - gp::STANDBY_LIFT;
    let expected = [
        (gp::BRIGHT_EXPANSION_CENTER_X + dx - gp::WHITE_FRAME_STANDBY_W / 2.0).round(),
        (cy - gp::WHITE_FRAME_STANDBY_H / 2.0).round(),
        gp::WHITE_FRAME_STANDBY_W,
        gp::WHITE_FRAME_STANDBY_H,
    ];
    let out = frame(&app);
    assert!(near(tex_at(&out, f.white_frame).expect("white standby bracket").1, expected));
    assert!(turned_at(&out, f.white_caret).is_some(), "standby uses the rotated white caret");
    assert!(tex_at(&out, f.legacy_ring).is_none() && tex_at(&out, f.legacy_glow).is_none());
    assert!(tex_at(&out, f.legacy_caret).is_none() && turned_at(&out, f.legacy_caret).is_none());
    app.apply(Action::GbaDown(Btn::B));
}

#[test]
fn sfc_picker_uses_gbc_white_brackets_and_caret_on_main_and_standby() {
    use slot::core_picker::GbaFocus;
    use slot_ui::sfc_picker as sp;
    let d = common::tmp_root_with_sfc_carts(&["STARFALL", "ZELDA"]);
    install_core(d.path(), "supafaust");
    let (_d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    let white_frame = TexId::from_raw(980);
    let white_caret = TexId::from_raw(981);
    app.set_gbc_art_faces(TexId::from_raw(982), Vec::new(), white_frame, white_caret);
    // Distinct legacy textures must never be drawn by the SFC photographic picker.
    let legacy_ring = TexId::from_raw(983);
    let legacy_glow = TexId::from_raw(984);
    let legacy_caret = TexId::from_raw(985);
    app.set_core_highlight_face(legacy_ring);
    app.set_core_selection_glow(legacy_glow);
    app.set_core_selection_caret(legacy_caret);

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Snes9x));
    assert_eq!(app.core_picker_standby(), vec![Core::Snes]);
    let out = frame(&app);
    let (dx, dy) = sp::offset();
    let expected_main = [
        sp::CORE_CENTER_X + dx - sp::WHITE_FRAME_MAIN_W / 2.0,
        sp::CORE_CENTER_Y + dy - sp::WHITE_FRAME_MAIN_H / 2.0,
        sp::WHITE_FRAME_MAIN_W,
        sp::WHITE_FRAME_MAIN_H,
    ];
    let (_, main_frame) = tex_at(&out, white_frame).expect("GBC white frame on focused SFC main QFP");
    assert!(near(main_frame, expected_main), "main frame {main_frame:?} vs {expected_main:?}");
    assert!(tex_at(&out, white_caret).is_some(), "white downward caret above SFC main QFP");
    assert!(turned_at(&out, white_caret).is_none());
    assert!(tex_at(&out, legacy_ring).is_none(), "old mint rounded outline must not be drawn");
    assert!(tex_at(&out, legacy_glow).is_none(), "old teal underglow must not be drawn");
    assert!(tex_at(&out, legacy_caret).is_none() && turned_at(&out, legacy_caret).is_none());

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Snes));
    assert_eq!(app.core_picker_active(), Some(Core::Snes9x));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    let out = frame(&app);
    let ex_cx = sp::EXPANSION_CENTER_X + dx;
    let cy = sp::BAY_CENTERS_Y[0] + dy - sp::STANDBY_LIFT;
    let expected_standby = [
        (ex_cx - sp::WHITE_FRAME_STANDBY_W / 2.0).round(),
        (cy - sp::WHITE_FRAME_STANDBY_H / 2.0).round(),
        sp::WHITE_FRAME_STANDBY_W,
        sp::WHITE_FRAME_STANDBY_H,
    ];
    let (_, standby_frame) =
        tex_at(&out, white_frame).expect("GBC white frame on focused SFC standby QFP");
    assert!(
        near(standby_frame, expected_standby),
        "standby frame {standby_frame:?} vs {expected_standby:?}"
    );
    let (_, _, turn) = turned_at(&out, white_caret).expect("standby uses the rotated white caret");
    assert!((turn + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert!(tex_at(&out, white_caret).is_none(), "main downward caret must not remain on standby focus");
    assert!(tex_at(&out, legacy_ring).is_none() && tex_at(&out, legacy_glow).is_none());
    assert!(tex_at(&out, legacy_caret).is_none() && turned_at(&out, legacy_caret).is_none());
    app.apply(Action::GbaDown(Btn::B));
}

#[test]
fn fc_picker_uses_white_gbc_brackets_and_caret_on_dip_and_standby_qfp() {
    use slot::core_picker::GbaFocus;
    use slot_ui::fc_picker as fp;
    let d = common::tmp_root_with_carts(&[]);
    let fc_dir = d.path().join("Games/FC");
    std::fs::create_dir_all(&fc_dir).unwrap();
    std::fs::write(fc_dir.join("MATCHA.nes"), vec![0u8; 0x200]).unwrap();
    std::fs::write(fc_dir.join("SECOND.nes"), vec![0u8; 0x200]).unwrap();
    install_core(d.path(), "nestopia");
    let (_d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    let white_frame = TexId::from_raw(980);
    let white_caret = TexId::from_raw(981);
    let fc_frame = TexId::from_raw(986);
    app.set_gbc_art_faces(TexId::from_raw(982), Vec::new(), white_frame, white_caret);
    app.set_fc_highlight_face(fc_frame);
    let legacy_ring = TexId::from_raw(983);
    let legacy_glow = TexId::from_raw(984);
    let legacy_caret = TexId::from_raw(985);
    app.set_core_highlight_face(legacy_ring);
    app.set_core_selection_glow(legacy_glow);
    app.set_core_selection_caret(legacy_caret);

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Nes));
    assert_eq!(app.core_picker_standby(), vec![Core::Nestopia]);
    let out = frame(&app);
    let (dx, dy) = fp::offset();
    let expected_main = [
        fp::CORE_CX + dx - fp::FOCUS_W / 2.0,
        fp::CORE_CY + dy - fp::FOCUS_H / 2.0,
        fp::FOCUS_W,
        fp::FOCUS_H,
    ];
    let (_, main_frame) = tex_at(&out, fc_frame).expect("white FC bracket texture on focused DIP");
    assert!(
        near(main_frame, expected_main),
        "main frame {main_frame:?} vs {expected_main:?}"
    );
    assert!(tex_at(&out, white_frame).is_none(), "standby GBC frame must not appear on main focus");
    assert!(tex_at(&out, white_caret).is_some(), "white downward caret above FC DIP");
    assert!(turned_at(&out, white_caret).is_none());
    assert!(tex_at(&out, legacy_ring).is_none(), "old double mint rim must not be drawn");
    assert!(tex_at(&out, legacy_glow).is_none(), "old teal underglow must not be drawn");
    assert!(tex_at(&out, legacy_caret).is_none() && turned_at(&out, legacy_caret).is_none());

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Nestopia));
    assert_eq!(app.core_picker_active(), Some(Core::Nes));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    let out = frame(&app);
    let cy = fp::STANDBY_CY + dy - fp::STANDBY_LIFT;
    let expected_standby = [
        (fp::STANDBY_CX + dx - fp::STANDBY_FRAME_W / 2.0).round(),
        (cy - fp::STANDBY_FRAME_H / 2.0).round(),
        fp::STANDBY_FRAME_W,
        fp::STANDBY_FRAME_H,
    ];
    let (_, standby_frame) =
        tex_at(&out, white_frame).expect("native GBC white frame around focused FC standby QFP");
    assert!(
        near(standby_frame, expected_standby),
        "standby frame {standby_frame:?} vs {expected_standby:?}"
    );
    assert!(tex_at(&out, fc_frame).is_none(), "wide DIP frame must not remain on standby focus");
    let (_, _, turn) = turned_at(&out, white_caret).expect("standby uses rotated white caret");
    assert!((turn + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    assert!(tex_at(&out, white_caret).is_none());
    assert!(tex_at(&out, legacy_ring).is_none() && tex_at(&out, legacy_glow).is_none());
    assert!(tex_at(&out, legacy_caret).is_none() && turned_at(&out, legacy_caret).is_none());

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main), "single standby wraps to U1");
    assert!(tex_at(&frame(&app), fc_frame).is_some());
    app.apply(Action::GbaDown(Btn::B));
}

#[test]
fn md_picker_uses_gbc_style_white_brackets_and_caret_on_active_qfp() {
    use slot::core_picker::GbaFocus;
    use slot_ui::md_picker as mp;
    let d = common::tmp_root_with_md_carts(&["matcha", "oolong"]);
    let (_d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    let white_frame = TexId::from_raw(980);
    let white_caret = TexId::from_raw(981);
    let md_frame = TexId::from_raw(986);
    app.set_gbc_art_faces(TexId::from_raw(982), Vec::new(), white_frame, white_caret);
    app.set_md_highlight_face(md_frame);
    // Distinct legacy textures must never be drawn by MD any more.
    let legacy_ring = TexId::from_raw(983);
    let legacy_glow = TexId::from_raw(984);
    let legacy_caret = TexId::from_raw(985);
    app.set_core_highlight_face(legacy_ring);
    app.set_core_selection_glow(legacy_glow);
    app.set_core_selection_caret(legacy_caret);

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Gpgx));
    assert!(app.core_picker_standby().is_empty(), "MD still exposes only GPGX");
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Main));
    let out = frame(&app);
    let (dx, dy) = mp::offset();
    let expected_main = [
        mp::U1_CENTER_X + dx - mp::FOCUS_W / 2.0,
        mp::U1_CENTER_Y + dy - mp::FOCUS_H / 2.0,
        mp::FOCUS_W,
        mp::FOCUS_H,
    ];
    let (_, main_frame) =
        tex_at(&out, md_frame).expect("MD GBC-style white bracket texture on focused QFP");
    assert!(
        near(main_frame, expected_main),
        "MD frame {main_frame:?} vs {expected_main:?}"
    );
    assert!(tex_at(&out, white_frame).is_none(), "native GBC portrait frame is not stretched onto MD");
    assert!(tex_at(&out, white_caret).is_some(), "white downward caret above focused MD QFP");
    assert!(turned_at(&out, white_caret).is_none());
    assert!(tex_at(&out, legacy_ring).is_none(), "old mint rounded outline must not be drawn");
    assert!(tex_at(&out, legacy_glow).is_none(), "old teal underglow must not be drawn");
    assert!(tex_at(&out, legacy_caret).is_none(), "old teal-filled caret must not be drawn");
    assert!(turned_at(&out, legacy_caret).is_none());
    app.apply(Action::GbaDown(Btn::B));
}

#[test]
fn the_selected_module_is_lifted_and_marked_while_u1_keeps_running() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    install_arqgba(d.path());
    let mut app = App::boot(d.path());
    let f = fake_picker_faces(&mut app);
    let highlight = TexId::from_raw(940);
    let glow = TexId::from_raw(941);
    let caret = TexId::from_raw(942);
    let running = TexId::from_raw(943);
    app.set_core_highlight_face(highlight);
    app.set_core_selection_glow(glow);
    app.set_core_selection_caret(caret);
    app.set_core_running_face((running, 34, 12));
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);

    let out = frame(&app);
    let chip = |tex: TexId| {
        out.iter().find_map(|draw| match *draw {
            Draw::Tex {
                x,
                y,
                w,
                h,
                alpha,
                tex: t,
            } if t == tex => Some((x, y, w, h, alpha)),
            _ => None,
        })
    };
    let selected = chip(f.chips[0]).expect("the selected mGBA chip is not drawn");
    let unselected = chip(f.chips[1]).expect("the unselected gpSP chip is not drawn");
    assert_eq!((selected.2, selected.3), (59.0, 41.0));
    assert_eq!((unselected.2, unselected.3), (59.0, 41.0));
    assert!(
        selected.0 < 360.0 && unselected.0 > 560.0,
        "U1 stays on the main board; gpSP waits on the independent sidecar"
    );
    assert!(
        (selected.4 - 1.0).abs() < 1e-4,
        "mGBA is the running core in U1"
    );
    assert!(
        (unselected.4 - 0.86).abs() < 1e-4,
        "a resting standby is shown at 86%"
    );

    for (name, tex) in [("highlight", highlight), ("glow", glow), ("caret", caret)] {
        assert!(
            out.iter().any(|draw| matches!(
                *draw,
                Draw::Tex { tex: t, .. } if t == tex
            )),
            "the {name} texture is missing"
        );
    }
    assert!(
        !out.iter()
            .any(|draw| matches!(*draw, Draw::Tex { tex: t, .. } if t == running)),
        "legacy running badge drew over the baked neutral RUN lamp"
    );

    app.apply(Action::GbaDown(Btn::Right));
    let moved = frame(&app);
    let tex_y = |out: &[Draw], tex: TexId| {
        out.iter().find_map(|draw| match *draw {
            Draw::Tex {
                y, alpha, tex: t, ..
            } if t == tex => Some((y, alpha)),
            _ => None,
        })
    };
    let (gy, ga) = tex_y(&moved, f.chips[1]).expect("focused gpSP missing");
    let (my, ma) = tex_y(&moved, f.chips[0]).expect("running mGBA missing while focus is on gpSP");
    assert!(
        gy < unselected.1,
        "the focused standby did not lift: {gy} vs {}",
        unselected.1
    );
    assert!(
        (ga - 1.0).abs() < 1e-4,
        "focused standby should be fully lit"
    );
    assert!(
        (my - selected.1).abs() < 1e-4 && (ma - 1.0).abs() < 1e-4,
        "U1 must keep running, lit, in place"
    );
}

#[test]
fn removing_the_extension_pack_closes_the_core_picker() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    install_arqgba(d.path());
    let mut app = App::boot(d.path());
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    assert!(app.core_picker().is_some());

    std::fs::remove_dir_all(d.path().join(slot::root::SYSTEM_CORES).join("arqgba")).unwrap();
    app.update(0.1);

    assert_eq!(app.core_picker(), None, "the stale picker stayed open");
    assert_eq!(app.toast(), Some(slot_ui::Toast::PacksChanged));
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert!(
        app.core_picker_layout().is_none(),
        "the 2-core board grew a tray"
    );
}

#[test]
fn confirming_a_removed_core_does_not_write_it() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    install_arqgba(d.path());
    let mut app = App::boot(d.path());
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::Right));

    std::fs::remove_dir_all(d.path().join(slot::root::SYSTEM_CORES).join("arqgba")).unwrap();
    app.apply(Action::GbaDown(Btn::A));

    assert_eq!(
        app.core_picker(),
        None,
        "the picker stayed on a removed core"
    );
    assert_eq!(app.toast(), Some(slot_ui::Toast::CoreMissing));
    assert_eq!(
        slot_store::core_for(d.path(), "Emerald"),
        Core::Mgba,
        "a removed core was written into selected_core"
    );
}

#[test]
fn b_closes_the_picker_without_writing() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::B));
    let_it_close(&mut app);

    assert_eq!(app.core_picker(), None);
    assert_eq!(
        slot_store::core_for(d.path(), "Emerald"),
        Core::Mgba,
        "backing out of the picker still changed the cart"
    );
}

#[test]
fn arrows_cycle_focus_without_hopping_or_live_switching() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);

    app.apply(Action::GbaDown(Btn::Left));
    assert_eq!(
        app.core_picker(),
        Some(Core::Gpsp),
        "left from U1 should wrap to the last standby module on the expansion board"
    );
    assert_eq!(
        app.core_picker_active(),
        Some(Core::Mgba),
        "merely moving the caret must not change the running core"
    );
    assert_eq!(
        (app.core_picker_chip().unwrap().shake, app.shelf_shake()),
        (0.0, 0.0)
    );
    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Mgba);

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        app.core_picker(),
        Some(Core::Mgba),
        "right from gpSP should wrap back to U1"
    );
    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Mgba);
}

#[test]
fn a_shelf_refusal_does_not_shake_once_the_picker_takes_over() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    app.refuse();
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(
        app.shelf_shake(),
        0.0,
        "the shelf shook under an open picker"
    );
}

#[test]
fn repeated_arrows_and_small_time_steps_never_leave_the_running_core_behind() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    app.apply(Action::GbaDown(Btn::Right));
    app.update(0.05);

    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        app.core_picker(),
        Some(Core::Mgba),
        "right wrapped from the only standby back to U1"
    );
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(
        app.core_picker_chip().unwrap().shake,
        0.0,
        "cyclic focus must not refuse at an edge"
    );

    app.apply(Action::GbaDown(Btn::Left));
    assert_eq!(
        app.core_picker(),
        Some(Core::Gpsp),
        "left should select the standby again immediately"
    );
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
}

#[test]
fn a_mid_hop_writes_where_the_chip_is_heading() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.update(0.05);
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Gpsp);
}

#[test]
fn the_a_that_saved_does_not_start_the_cart() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::A));
    let_it_close(&mut app);
    assert_eq!(app.core_picker(), None);

    app.apply(Action::GbaUp(Btn::A));
    assert!(
        matches!(app.phase(), Phase::Shelf),
        "releasing the A that saved inserted the cart: {:?}",
        app.phase()
    );
}

#[test]
fn presses_during_the_close_and_keys_the_picker_does_not_use_do_nothing() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    for key in [Btn::Up, Btn::Down, Btn::Start, Btn::Select] {
        app.apply(Action::GbaDown(key));
        assert_eq!(
            app.core_picker(),
            Some(Core::Mgba),
            "{key:?} moved the chip"
        );
    }

    app.apply(Action::GbaDown(Btn::B));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::A));
    let_it_close(&mut app);
    assert_eq!(app.core_picker(), None);
    assert_eq!(
        slot_store::core_for(d.path(), "Emerald"),
        Core::Mgba,
        "a press during the close wrote a core"
    );
}

#[test]
fn shutting_the_lid_closes_the_picker_without_writing() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::LidClose);
    assert_eq!(app.core_picker(), None, "the picker survived the lid");
    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Mgba);
}

#[test]
fn the_picker_swallows_the_shelf_arrows() {
    let (_d, mut app) = on_shelf(&["Emerald", "Metroid Fusion"]);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::B));
    assert_eq!(
        app.selected_stem(),
        Some("Emerald"),
        "the shelf moved underneath an open picker"
    );
}

#[test]
fn opening_the_picker_lets_go_of_a_play_hold_already_armed() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    app.apply(Action::GbaDown(Btn::A));
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaUp(Btn::A));
    app.update(0.6);
    assert!(
        matches!(app.phase(), Phase::Shelf),
        "the held A inserted the cart under the open picker: {:?}",
        app.phase()
    );
}

#[test]
fn opening_the_picker_lets_go_of_a_direction_still_held() {
    let (_d, mut app) = on_shelf(&["Emerald", "Metroid Fusion", "Zzz"]);
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.6);
    assert_eq!(
        app.selected_stem(),
        Some("Metroid Fusion"),
        "the shelf moved underneath the open picker"
    );
}

#[test]
fn the_picker_does_not_open_on_an_empty_shelf() {
    let (_d, mut app) = on_shelf(&[]);
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), None);
}

#[test]
fn select_on_the_shelf_leaves_the_picker_shut_so_it_can_still_chord() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);

    app.apply(Action::GbaDown(Btn::Select));
    assert_eq!(
        app.core_picker(),
        None,
        "SELECT must stay free for brightness and blue light on the shelf"
    );
}

struct PickerFaces {
    board: TexId,
    lid: TexId,
    sockets: [TexId; 3],
    chips: [TexId; 3],
    blank: TexId,
    shadow: TexId,
    legend: [(TexId, u32); 3],
}

#[derive(Clone)]
struct SwapFakeFaces {
    chips: Vec<Vec<Option<(TexId, TexId)>>>,
    bare_gba: TexId,
    bare_sfc: TexId,
    socket: TexId,
    shadow: TexId,
    glow: TexId,
}

impl SwapFakeFaces {
    /// `(off_led, on_led)` fake swap textures for a platform/core.
    fn pair(&self, platform: Platform, core: Core) -> (TexId, TexId) {
        self.chips[platform.index()][core.index()].expect("fake swap pair")
    }
}

fn fake_swap_faces(app: &mut App) -> SwapFakeFaces {
    let id = TexId::from_raw;
    let platforms = Platform::ALL.len();
    let cores = Core::EVERY.len();
    let mut chips = vec![vec![None; cores]; platforms];
    let mut list = Vec::new();
    for platform in [Platform::Gba, Platform::Gb, Platform::Gbc, Platform::Sfc] {
        for core in Core::EVERY {
            let off = id(4000 + platform.index() * 100 + core.index() * 2);
            let on = id(4001 + platform.index() * 100 + core.index() * 2);
            chips[platform.index()][core.index()] = Some((off, on));
            list.push((platform, core, off, on));
        }
    }
    let bare_gba = id(4900);
    let bare_sfc = id(4901);
    let socket = id(4902);
    let shadow = id(4903);
    let glow = id(4904);
    app.set_core_swap_faces(
        list,
        vec![(Platform::Gba, bare_gba), (Platform::Sfc, bare_sfc)],
        socket,
        shadow,
        glow,
    );
    SwapFakeFaces {
        chips,
        bare_gba,
        bare_sfc,
        socket,
        shadow,
        glow,
    }
}

fn fake_boot_faces(app: &mut App) -> PickerFaces {
    let id = TexId::from_raw;
    let f = PickerFaces {
        board: id(900),
        lid: id(901),
        sockets: [id(902), id(903), id(911)],
        chips: [id(904), id(905), id(912)],
        blank: id(906),
        shadow: id(907),
        legend: [(id(908), 60), (id(909), 90), (id(910), 80)],
    };
    app.set_core_part_faces(
        f.sockets.to_vec(),
        vec![f.chips.to_vec(); 4],
        vec![f.blank; 4],
        f.shadow,
    );
    app.set_core_legend_faces(f.legend.to_vec());
    fake_swap_faces(app);
    f
}

fn fake_picker_faces(app: &mut App) -> PickerFaces {
    let f = fake_boot_faces(app);
    app.set_core_board_faces(f.board, f.lid);
    f
}

fn resting_cart(out: &[Draw]) -> f32 {
    out.iter()
        .filter_map(|d| match *d {
            Draw::Rect { x, w, .. } | Draw::Tex { x, w, .. } => Some((x, w)),
            _ => None,
        })
        .find(|(_, w)| (w - display_box(Platform::Gba).0).abs() < 0.01)
        .expect("no cart standing on the row")
        .0
}

fn frame(app: &App) -> Vec<Draw> {
    let mut out = Vec::new();
    app.draw(&mut out);
    out
}

fn tex_at(out: &[Draw], want: TexId) -> Option<(usize, [f32; 4])> {
    out.iter().enumerate().find_map(|(i, d)| match *d {
        Draw::Tex {
            x, y, w, h, tex, ..
        } if tex == want => Some((i, [x, y, w, h])),
        _ => None,
    })
}

fn tex_all(out: &[Draw], want: TexId) -> Vec<(usize, [f32; 4])> {
    out.iter()
        .enumerate()
        .filter_map(|(i, d)| match *d {
            Draw::Tex {
                x, y, w, h, tex, ..
            } if tex == want => Some((i, [x, y, w, h])),
            _ => None,
        })
        .collect()
}

fn turned_at(out: &[Draw], want: TexId) -> Option<(usize, [f32; 4], f32)> {
    out.iter().enumerate().find_map(|(i, d)| match *d {
        Draw::Turned {
            x,
            y,
            w,
            h,
            tex,
            turn,
            ..
        } if tex == want => Some((i, [x, y, w, h], turn)),
        _ => None,
    })
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() < 0.01)
}

fn near_px(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1.0)
}

fn alpha_of(out: &[Draw], want: TexId) -> Option<f32> {
    out.iter().find_map(|d| match *d {
        Draw::Tex { tex, alpha, .. } if tex == want => Some(alpha),
        _ => None,
    })
}

fn turned_alpha_of(out: &[Draw], want: TexId) -> Option<f32> {
    out.iter().find_map(|d| match *d {
        Draw::Turned { tex, alpha, .. } if tex == want => Some(alpha),
        _ => None,
    })
}

fn carts_standing(out: &[Draw], board: TexId) -> usize {
    out.iter()
        .filter(|d| match **d {
            Draw::Rect { w, .. } => (w - display_box(Platform::Gba).0).abs() < 0.01,
            Draw::Tex { w, tex, .. } => {
                tex != board && (w - display_box(Platform::Gba).0).abs() < 0.01
            }
            _ => false,
        })
        .count()
}

fn assert_plain_shelf(out: &[Draw], f: &PickerFaces, when: &str) {
    assert!(
        !out.iter().any(|d| matches!(d, Draw::Turned { .. })),
        "a turned face is drawn {when}"
    );
    let picker = [
        f.board,
        f.lid,
        f.sockets[0],
        f.sockets[1],
        f.chips[0],
        f.chips[1],
        f.blank,
        f.shadow,
        f.legend[0].0,
        f.legend[1].0,
        f.legend[2].0,
    ];
    let drawn: Vec<TexId> = out
        .iter()
        .filter_map(|d| match *d {
            Draw::Tex { tex, .. } if picker.contains(&tex) => Some(tex),
            _ => None,
        })
        .collect();
    assert!(drawn.is_empty(), "the picker drew {drawn:?} {when}");
    assert_eq!(
        carts_standing(out, f.board),
        1,
        "the highlighted cart is not standing in the row {when}"
    );
}

fn let_it_open(app: &mut App) {
    app.update(0.5);
}

#[test]
fn the_open_cart_rests_over_the_shelf_with_its_lid_turned() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    let out = frame(&app);

    // v4 GBA picker: one baked upstream-PCB stage replaces the old vector two-socket board.
    let (board_i, board, board_alpha) = out
        .iter()
        .enumerate()
        .find_map(|(i, d)| match *d {
            Draw::Tex {
                x,
                y,
                w,
                h,
                tex,
                alpha,
            } if tex == f.board => Some((i, [x, y, w, h], alpha)),
            _ => None,
        })
        .expect("no main PCB stage");
    assert_eq!(board, [148.0, 132.0, 424.0, 260.0]);
    assert_eq!(board_alpha, 1.0);
    let mouth = out
        .iter()
        .rposition(is_mouth)
        .expect("no slot on the shelf");
    assert!(board_i > mouth, "the board is drawn under the shelf");

    // U1 is the one active core; gpSP is a real upstream chip on the independent expansion board.
    let u1 = tex_at(&out, f.chips[0]).expect("mGBA is not drawn in U1");
    assert!(near(u1.1, [331.5, 245.16, 59.0, 41.0]), "U1 at {:?}", u1.1);
    assert_eq!(alpha_of(&out, f.chips[0]), Some(1.0));
    let gp = tex_at(&out, f.chips[1]).expect("gpSP is not drawn as a standby module");
    assert_eq!(gp.1, [596.0, 198.0, 59.0, 41.0]);
    assert!((alpha_of(&out, f.chips[1]).unwrap() - 0.86).abs() < 1e-4);
    // A two-core install has one empty bay: the real upstream outline socket sits below gpSP.
    let empty = tex_at(&out, f.blank).expect("the empty expansion bay is missing");
    assert_eq!(empty.1, [593.0, 253.0, 64.0, 46.0]);
    assert!((alpha_of(&out, f.blank).unwrap() - 0.92).abs() < 1e-4);
    // No legacy main-board sockets are reused by the new art.
    for socket in &f.sockets {
        assert!(
            tex_at(&out, *socket).is_none(),
            "legacy vector socket drew over upstream PCB art"
        );
    }
    assert!(
        turned_at(&out, f.chips[0]).is_none(),
        "new chip art is drawn upright as a plain texture"
    );
    let chip_i = u1.0;

    let (lid_rest, turn) = lid_at(1.0);
    let want = grown(lid_rest, TURN_PAD as f32 * lid_rest.w / CART_W as f32);
    let (lid_i, lid, lid_turn) = turned_at(&out, f.lid).expect("no lid");
    assert!(
        near(lid, [want.x, want.y, want.w, want.h]),
        "lid at {lid:?}"
    );
    assert_eq!((lid_turn, turn), (LID_TURN, LID_TURN));
    assert!(lid_i > chip_i, "the chip is drawn over the lid");

    let shadows = tex_all(&out, f.shadow);
    assert_eq!(
        shadows.len(),
        1,
        "expected the lid's shadow alone, got {shadows:?}"
    );
    let (shadow_i, s) = shadows[0];
    assert!(
        (s[0] + s[2] / 2.0 - 360.0).abs() < 0.01 && (s[1] + s[3] / 2.0 - 140.0).abs() < 0.01,
        "the lid's shadow is not under it: {s:?}"
    );
    assert!(shadow_i < lid_i, "the lid's shadow is drawn over the lid");

    let [cancel, swap, choose] = f.legend;
    let at = |tex| tex_at(&out, tex).expect("a legend hint is missing").1;
    let seen = |w: u32| (w - HINT_EDGE) as f32;
    assert_eq!(at(cancel.0), [174.0, 386.0, cancel.1 as f32, HINT_H as f32]);
    assert_eq!(
        at(swap.0)[0] + seen(swap.1) / 2.0,
        360.0,
        "Swap is off the panel's centre"
    );
    assert_eq!(
        at(choose.0)[0] + seen(choose.1),
        546.0,
        "Choose does not end at the cart's edge"
    );
    assert_eq!((at(swap.0)[1], at(choose.0)[1]), (386.0, 386.0));
}

#[test]
fn gba_active_and_sync_chips_stay_bolted_to_the_moving_pcb() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    let sync = TexId::from_raw(944);
    app.set_gba_sync_face(sync);
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.0805);
    app.update(0.21);
    let out = frame(&app);

    let (_, stage) = tex_at(&out, f.board).expect("stage missing mid-lift");
    assert!(
        !near(stage, [148.0, 132.0, 424.0, 260.0]),
        "fixture must be mid-morph"
    );
    let sx = stage[2] / 424.0;
    let sy = stage[3] / 260.0;
    // Rest rects in stage-local logical coordinates: U1 mGBA and the soldered cloud-sync chip.
    for (name, tex, rest) in [
        ("U1 mGBA", f.chips[0], [331.5, 245.16, 59.0, 41.0]),
        ("U2 cloud sync", sync, [439.5, 245.16, 59.0, 41.0]),
    ] {
        let (_, actual) = tex_at(&out, tex).unwrap_or_else(|| panic!("{name} is missing mid-lift"));
        let expected = [
            stage[0] + (rest[0] - 148.0) * sx,
            stage[1] + (rest[1] - 132.0) * sy,
            rest[2] * sx,
            rest[3] * sy,
        ];
        assert!(
            near(actual, expected),
            "{name} detached from PCB: {actual:?} vs {expected:?}"
        );
        assert_eq!(
            alpha_of(&out, tex),
            Some(1.0),
            "{name} must be opaque while its PCB moves"
        );
    }
}

#[test]
fn the_neighbours_dim_to_a_quarter_while_a_cart_is_open() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let faces = vec![TexId::from_raw(920), TexId::from_raw(921)];
    app.set_faces(faces.clone());
    fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    let out = frame(&app);

    let alpha = out
        .iter()
        .find_map(|d| match *d {
            Draw::Tex { tex, alpha, .. } if tex == faces[1] => Some(alpha),
            _ => None,
        })
        .expect("the neighbour is not on screen while the cart is open");
    assert!(
        (alpha - 0.25).abs() <= 0.01,
        "the neighbour's face is at {alpha}, not a quarter"
    );
}

#[test]
fn confirming_a_standby_core_promotes_it_to_u1_and_demotes_mgba_to_the_sidecar() {
    let (d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    let swap = fake_swap_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        app.core_picker(),
        Some(Core::Gpsp),
        "the caret should be on gpSP"
    );
    assert_eq!(
        app.core_picker_active(),
        Some(Core::Mgba),
        "caret move alone still leaves mGBA running"
    );

    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(slot_store::core_for(d.path(), "Emerald"), Core::Gpsp);
    assert_eq!(app.core_picker_active(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba]);
    let out = frame(&app);
    assert!(tex_at(&out, f.chips[1]).is_none(), "old U1 label must be hidden during the swap");
    assert!(tex_at(&out, swap.socket).is_some());
    assert!(tex_at(&out, swap.bare_gba).is_some());
    let (gpsp_off, gpsp_on) = swap.pair(Platform::Gba, Core::Gpsp);
    let (mgba_off, mgba_on) = swap.pair(Platform::Gba, Core::Mgba);
    assert!(turned_at(&out, gpsp_off).is_some() && turned_at(&out, mgba_off).is_some());

    app.update(0.42);
    let out = frame(&app);
    let (_, in_rect, _) = turned_at(&out, gpsp_off).expect("incoming gpSP in flight");
    let (_, out_rect, _) = turned_at(&out, mgba_off).expect("outgoing mGBA in flight");
    let in_cy = in_rect[1] + in_rect[3] / 2.0;
    let out_cy = out_rect[1] + out_rect[3] / 2.0;
    assert!(in_cy < out_cy - 100.0, "two-core GBA exchange must also separate the arcs");

    app.update(0.38);
    let out = frame(&app);
    let (_, landed_in, _) = turned_at(&out, gpsp_on).expect("gpSP landed in U1 with LED on");
    let (_, landed_out, _) = turned_at(&out, mgba_on).expect("mGBA landed on the lower bay");
    let (dx, dy) = slot_ui::gba_picker::offset();
    let main = (
        slot_ui::gba_picker::BRIGHT_U1_CENTER_X + dx,
        slot_ui::gba_picker::BRIGHT_U1_CENTER_Y + dy,
    );
    assert!((landed_in[0] + landed_in[2] / 2.0 - main.0).abs() < 1.0);
    assert!((landed_in[1] + landed_in[3] / 2.0 - main.1).abs() < 1.0);
    let bay_y = slot_ui::gba_picker::BRIGHT_BAY_CENTERS_Y[1] + dy;
    assert!((landed_out[1] + landed_out[3] / 2.0 - bay_y).abs() < 1.0);
    app.update(0.5);
    assert_eq!(app.core_picker(), None, "900 ms swap + 320 ms close finished");
    app.apply(Action::GbaDown(Btn::Start));
    assert_eq!(app.core_picker(), Some(Core::Gpsp));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba]);
}

#[test]
fn the_highlighted_cart_becomes_the_lid_rather_than_a_second_cart() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    let rest = resting_cart(&frame(&app));
    app.apply(Action::GbaDown(Btn::Start));
    let out = frame(&app);
    let shelf = shelf_cart_at(rest, 1.0);
    let start_sx = shelf.w / slot_ui::gba_picker::SHELL_REST_W;
    let start_sy = shelf.h / slot_ui::gba_picker::SHELL_REST_H;
    let start_stage = [
        shelf.x - (slot_ui::gba_picker::SHELL_REST_X - slot_ui::gba_picker::STAGE_X) * start_sx,
        shelf.y - (slot_ui::gba_picker::SHELL_REST_Y - slot_ui::gba_picker::STAGE_Y) * start_sy,
        slot_ui::gba_picker::STAGE_W * start_sx,
        slot_ui::gba_picker::STAGE_H * start_sy,
    ];
    let (_, stage_start) =
        tex_at(&out, f.board).expect("the opened shell stage is missing on frame zero");
    assert!(
        near(stage_start, start_stage),
        "stage should start exactly over the shelf cart: {stage_start:?} vs {start_stage:?}"
    );
    assert_eq!(
        alpha_of(&out, f.board),
        Some(1.0),
        "the back shell is opaque from the first frame"
    );
    assert_eq!(
        turned_alpha_of(&out, f.lid),
        Some(1.0),
        "the lid must not start transparent"
    );

    let standing = out
        .iter()
        .filter(|d| match **d {
            Draw::Rect { w, .. } => (w - CART_W as f32).abs() < 0.01,
            Draw::Tex { w, tex, .. } if tex != f.board => (w - CART_W as f32).abs() < 0.01,
            _ => false,
        })
        .count();
    assert_eq!(
        standing, 0,
        "the row still draws the cart whose lid is coming off"
    );

    let (_, lid, turn) = turned_at(&out, f.lid).expect("no lid");
    let want = grown(lid_from(shelf_cart_at(rest, 1.0), 0.0).0, TURN_PAD as f32);
    assert!(
        near_px(lid, [want.x, want.y, want.w, want.h]),
        "the lid starts at {lid:?}"
    );
    assert_eq!(turn, 0.0);

    app.update(0.0805);
    let slid = frame(&app);
    let (_, lid, turn) = turned_at(&slid, f.lid).expect("the lid vanished mid-slide");
    assert_eq!(turn, 0.0, "the lid turned while it slid");
    let want = grown(
        Placed {
            y: shelf.y - SLIDE_UP * 0.5,
            ..shelf
        },
        TURN_PAD as f32,
    );
    assert!(
        near_px(lid, [want.x, want.y, want.w, want.h]),
        "the lid is not half way up its slide: {lid:?}"
    );
    let (_, stage_slid) = tex_at(&slid, f.board).expect("no shell/PCB stage mid-slide");
    assert!(
        near(stage_slid, start_stage),
        "during the slide the opaque back shell should stay seated under its moving lid: {stage_slid:?} vs {start_stage:?}"
    );
    assert_eq!(
        alpha_of(&slid, f.board),
        Some(1.0),
        "the first slide must never fade to a blank screen"
    );
    assert_eq!(
        turned_alpha_of(&slid, f.lid),
        Some(1.0),
        "the lid faded while sliding"
    );

    app.update(0.21);
    let lifting = frame(&app);
    let (_, lid, turn) = turned_at(&lifting, f.lid).expect("the lid vanished mid-lift");
    assert!(
        turn < 0.0 && turn > LID_TURN,
        "the lid is not turning: {turn}"
    );
    assert!(
        lid[1] < lid_at(0.0).0.y && lid[1] > lid_at(1.0).0.y,
        "the lid is not on its way up: {lid:?}"
    );
    let (_, stage_lift) = tex_at(&lifting, f.board).expect("no shell/PCB stage mid-lift");
    assert_eq!(
        alpha_of(&lifting, f.board),
        Some(1.0),
        "the stage must stay opaque while morphing"
    );
    assert_eq!(
        turned_alpha_of(&lifting, f.lid),
        Some(1.0),
        "the lid faded mid-lift"
    );
    assert!(
        stage_lift[1] > start_stage[1] && stage_lift[1] < 132.0,
        "stage is not travelling smoothly toward its enlarged rest y: {stage_lift:?}"
    );
    assert!(
        stage_lift[3] > start_stage[3] && stage_lift[3] < 260.0,
        "stage is not growing smoothly toward its rest height: {stage_lift:?}"
    );
}

#[test]
fn a_gba_with_only_mgba_hides_the_sidecar_and_empty_bays() {
    // With only mGBA available there is no standby core, so the independent expansion board is not drawn.
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    std::fs::remove_dir_all(d.path().join(slot::root::SYSTEM_CORES).join("gpsp")).unwrap();
    let mut app = App::boot(d.path());
    let f = fake_picker_faces(&mut app);
    let tile = TexId::from_raw(942);
    app.set_core_tray_face(tile);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    let out = frame(&app);
    assert_eq!(app.core_picker(), Some(Core::Mgba));
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert!(app.core_picker_standby().is_empty());
    assert!(
        tex_at(&out, f.chips[0]).is_some(),
        "the single installed core must still sit in U1"
    );
    assert!(
        tex_at(&out, tile).is_none(),
        "no expansion board should appear without a standby core"
    );
    assert!(tex_at(&out, f.chips[1]).is_none());
    assert!(
        tex_at(&out, f.blank).is_none(),
        "no empty bay is shown when the sidecar is absent"
    );
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        app.core_picker(),
        Some(Core::Mgba),
        "a single-core board has nowhere to move focus"
    );
    assert_eq!(app.core_picker_chip().unwrap().shake, 0.0);
}

#[test]
fn arrow_focus_wrap_never_shakes_or_moves_the_running_chip() {
    let d = common::tmp_root_with_carts(&["Emerald", "Metroid Fusion", "Zzz"]);
    install_arqgba(d.path());
    let mut app = App::boot(d.path());
    let f = fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    let before = frame(&app);
    app.apply(Action::GbaDown(Btn::Left));
    let after = frame(&app);
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(
        app.core_picker(),
        Some(Core::Arqgba),
        "left from U1 wraps to the last standby slot"
    );
    assert_eq!(app.core_picker_chip().unwrap().shake, 0.0);
    assert_eq!(
        tex_at(&before, f.chips[0]),
        tex_at(&after, f.chips[0]),
        "the running mGBA chip moved or dimmed"
    );
    assert_eq!(alpha_of(&after, f.chips[0]), Some(1.0));
}

#[test]
fn closing_puts_the_cart_back_on_the_shelf() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    let_it_open(&mut app);
    app.apply(Action::GbaDown(Btn::B));

    app.update(0.1);
    let partway = frame(&app);
    let (_, lid, turn) = turned_at(&partway, f.lid).expect("the lid vanished mid-close");
    assert!(
        turn < 0.0 && turn > LID_TURN,
        "the lid is not turning level: {turn}"
    );
    assert!(lid[1] > lid_at(1.0).0.y, "the lid is not coming back down");
    assert_eq!(
        turned_alpha_of(&partway, f.lid),
        Some(1.0),
        "the lid faded during close"
    );
    let (_, board_mid) = tex_at(&partway, f.board).expect("the board vanished mid-close");
    assert_eq!(
        alpha_of(&partway, f.board),
        Some(1.0),
        "the closing stage must stay opaque"
    );
    assert!(
        board_mid[1] < 132.0 && board_mid[1] > 121.0,
        "the back shell should be travelling smoothly back toward the shelf: {board_mid:?}"
    );
    assert!(
        board_mid[3] < 260.0 && board_mid[3] > 247.0,
        "the back shell should be shrinking smoothly back into the closed cart: {board_mid:?}"
    );

    let_it_close(&mut app);
    let out = frame(&app);

    assert!(
        tex_at(&out, f.board).is_none(),
        "the board outlived the close"
    );
    assert!(
        turned_at(&out, f.lid).is_none(),
        "the lid outlived the close"
    );
    let standing = out
        .iter()
        .filter(|d| {
            matches!(**d, Draw::Rect { w, .. } | Draw::Tex { w, .. }
                if (w - display_box(Platform::Gba).0).abs() < 0.01)
        })
        .count();
    assert_eq!(standing, 1, "the cart did not go back on the shelf");
}

#[test]
fn the_open_waits_on_the_shelf_for_its_faces() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_boot_faces(&mut app);
    let rest = resting_cart(&frame(&app));
    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.3);
    assert_plain_shelf(&frame(&app), &f, "while its faces are built");

    app.set_core_board_faces(f.board, f.lid);
    app.update(0.016);
    let out = frame(&app);
    let shelf = grown(shelf_cart_at(rest, 1.0), TURN_PAD as f32);
    let (_, lid, _) = turned_at(&out, f.lid).expect("no lid once the faces arrived");
    assert!(
        near_px(lid, [shelf.x, shelf.y, shelf.w, shelf.h]),
        "the open used up the wait: the lid is at {lid:?}"
    );
    assert_eq!(
        carts_standing(&out, f.board),
        0,
        "the row still draws the cart whose lid is coming off"
    );

    let_it_open(&mut app);
    let (rest, _) = lid_at(1.0);
    let rest = grown(rest, TURN_PAD as f32 * rest.w / CART_W as f32);
    let (_, lid, _) = turned_at(&frame(&app), f.lid).expect("no lid once open");
    assert!(
        near(lid, [rest.x, rest.y, rest.w, rest.h]),
        "the lid is not at rest: {lid:?}"
    );
}

#[test]
fn the_open_starts_anyway_when_the_faces_never_come() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaUp(Btn::Right));
    assert_eq!(app.selected_stem(), Some("Zzz"));
    let f = fake_picker_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Left));
    app.apply(Action::GbaUp(Btn::Left));
    assert_eq!(app.selected_stem(), Some("Emerald"));

    app.apply(Action::GbaDown(Btn::Start));
    app.update(1.499);
    assert_plain_shelf(&frame(&app), &f, "a hair under the cap");

    app.update(0.002);
    assert_eq!(
        carts_standing(&frame(&app), f.board),
        0,
        "the open never started once the cap ran out"
    );

    let_it_open(&mut app);
    let out = frame(&app);
    assert!(
        tex_at(&out, f.board).is_none(),
        "the fallback open drew the other cart's board"
    );
    assert!(
        turned_at(&out, f.lid).is_none(),
        "the fallback open drew the other cart's lid"
    );
    for tex in [f.sockets[0], f.sockets[1], f.chips[0], f.chips[1], f.blank] {
        assert!(
            tex_at(&out, tex).is_none() && turned_at(&out, tex).is_none(),
            "the fallback open drew a socket or chip quad"
        );
    }
}

#[test]
fn the_fallback_open_lifts_the_shelfs_own_face_for_the_lid() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let shelf_faces = [TexId::from_raw(950), TexId::from_raw(951)];
    app.set_faces(shelf_faces.to_vec());
    app.apply(Action::GbaDown(Btn::Start));
    app.update(1.501);
    let_it_open(&mut app);

    let (rest, _) = lid_at(1.0);
    let (_, lid, turn) =
        turned_at(&frame(&app), shelf_faces[0]).expect("no lid drawn from the shelf's own face");
    assert!(
        near(lid, [rest.x, rest.y, rest.w, rest.h]),
        "the fallback lid is not at rest: {lid:?}"
    );
    assert_eq!(turn, LID_TURN, "the fallback lid is not turned");
}

#[test]
fn the_real_faces_replace_the_fallback_once_they_arrive() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let shelf_faces = [TexId::from_raw(950), TexId::from_raw(951)];
    app.set_faces(shelf_faces.to_vec());
    app.apply(Action::GbaDown(Btn::Start));
    app.update(1.501);
    let_it_open(&mut app);
    assert!(
        turned_at(&frame(&app), shelf_faces[0]).is_some(),
        "the fallback lid should be up before the real faces arrive"
    );

    let f = fake_picker_faces(&mut app);
    app.update(0.016);
    let out = frame(&app);
    assert!(tex_at(&out, f.board).is_some(), "the board never arrived");
    assert!(
        turned_at(&out, f.lid).is_some(),
        "the picker's own lid never arrived"
    );
}

#[test]
fn arrows_pressed_while_the_cart_waits_move_nothing() {
    let (_d, mut app) = on_shelf(&["Emerald", "Zzz"]);
    let f = fake_boot_faces(&mut app);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::Right));
    app.set_core_board_faces(f.board, f.lid);
    app.update(0.016);
    assert_eq!(
        app.core_picker(),
        Some(Core::Mgba),
        "a hop ran while the cart waited"
    );

    let_it_open(&mut app);
    let out = frame(&app);
    assert_eq!(
        tex_at(&out, f.chips[0]).map(|(_, r)| r),
        Some([331.5, 245.16, 59.0, 41.0]),
        "mGBA should still be the active module in U1 once the cart opens"
    );
    assert_eq!(app.core_picker_active(), Some(Core::Mgba));
    assert_eq!(
        app.core_picker_gba_focus(),
        Some(slot::core_picker::GbaFocus::Main)
    );
    let gp = tex_at(&out, f.chips[1])
        .expect("gpSP should be present as a standby module on the sidecar");
    assert!(
        gp.1[0] > 560.0,
        "gpSP belongs on the expansion board, not in U1"
    );
}

fn session_playing(root: &Path) -> Session {
    common::clocked(root);
    let mut s = common::boot_session(root.to_path_buf());
    s.feed([RawEvent::Down(Btn::A)], 16);
    s.feed([RawEvent::Up(Btn::A)], 32);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(s.app().phase(), Phase::Playing { .. }) {
        assert!(Instant::now() < deadline, "the cart never seated");
        s.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    s
}

const GB_WINDOW: [f32; 4] = [40.0 / 240.0, 8.0 / 160.0, 160.0 / 240.0, 144.0 / 160.0];

fn pad(s: &Session) -> u16 {
    s.emu().expect("no core in the slot").input().0
}

/// START belongs to the game while one runs: it must reach the pad and it must
/// not put the arcade-only 「设备运行中不能开门」 toast on screen.
#[test]
fn start_in_a_running_game_reaches_the_pad_and_says_nothing() {
    let d = common::tmp_root_with_md_carts(&["Sonic"]);
    let mut s = session_playing(d.path());

    s.feed([RawEvent::Down(Btn::Start)], 100);
    assert_ne!(
        pad(&s) & ButtonMask::START,
        0,
        "START did not reach the core"
    );
    assert_eq!(s.app().toast(), None, "START raised a toast in game");
    s.feed([RawEvent::Up(Btn::Start)], 120);
    assert_eq!(pad(&s) & ButtonMask::START, 0, "START stayed held");
}

#[test]
fn the_shader_panel_takes_the_pad_but_lets_the_game_keep_running() {
    let d = common::tmp_root_with_md_carts(&["Sonic", "Zzz"]);
    let mut s = session_playing(d.path());

    // 浮层打开前 START 正常进核心。
    s.feed([RawEvent::Down(Btn::Start)], 100);
    assert_ne!(pad(&s) & ButtonMask::START, 0);
    s.feed([RawEvent::Up(Btn::Start)], 120);

    // 默认快捷键 SELECT+A 现在只打开浮层，且不能把 A 漏进游戏。
    s.feed([RawEvent::Down(Btn::Select)], 140);
    s.feed([RawEvent::Down(Btn::A)], 160);
    assert!(s.app().shader_panel_open(), "SELECT+A did not open the panel");
    assert_eq!(pad(&s), 0, "opening the panel leaked a button into the core");
    s.feed([RawEvent::Up(Btn::A), RawEvent::Up(Btn::Select)], 180);

    // 游戏核心继续跑：浮层打开期间帧计数仍在前进。
    let before = s.emu().expect("no core").published_count();
    for _ in 0..40 {
        s.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        s.emu().expect("no core").published_count() > before,
        "the core stopped while the shader panel was open"
    );
    assert!(
        matches!(s.app().phase(), Phase::Playing { .. }),
        "the panel must not turn into a blocking menu"
    );

    // 面板里的方向键/A 也只归面板：Down 选到第二行，Right 把帧混合切到 Mix。
    s.feed([RawEvent::Down(Btn::Down)], 200);
    s.feed([RawEvent::Up(Btn::Down)], 220);
    assert_eq!(s.app().shader_panel_selected(), Some(1));
    s.feed([RawEvent::Down(Btn::Right)], 240);
    s.feed([RawEvent::Up(Btn::Right)], 260);
    assert_eq!(pad(&s), 0, "panel navigation leaked into the core");
    assert_eq!(
        slot_store::read_slot_state(d.path()).blending_gb,
        slot_store::Blending::Mix
    );

    // A 关掉浮层后，后续按键照常回到游戏。
    s.feed([RawEvent::Down(Btn::A)], 280);
    s.feed([RawEvent::Up(Btn::A)], 300);
    assert!(!s.app().shader_panel_open());
    assert_eq!(pad(&s), 0, "the closing A press must not stay stuck");
    s.feed([RawEvent::Down(Btn::Start)], 320);
    assert_ne!(
        pad(&s) & ButtonMask::START,
        0,
        "the game did not get its pad back after closing the panel"
    );
    s.feed([RawEvent::Up(Btn::Start)], 340);
}

#[test]
fn md_shoulders_reach_the_game_and_select_keeps_the_state_keys() {
    let d = common::tmp_root_with_md_carts(&["Sonic", "Zzz"]);
    let mut s = session_playing(d.path());
    assert!(!s.app().picture_fit(), "MD opened in fill mode");

    // The MD table goes by the panel labels: L1 is MD C, R1 is MD Z, and the
    // face buttons are MD A/B/X/Y (retro Y/B/L/X).
    s.feed([RawEvent::Down(Btn::L1)], 100);
    assert!(
        !s.app().picture_fit(),
        "plain L1 changed the MD picture instead of reaching MD C"
    );
    assert_ne!(
        pad(&s) & ButtonMask::A,
        0,
        "plain L1 did not reach the MD six-button C"
    );
    s.feed([RawEvent::Up(Btn::L1)], 120);
    s.feed([RawEvent::Down(Btn::R1)], 140);
    assert!(
        !s.app().picture_fit(),
        "plain R1 changed the MD picture instead of reaching MD Z"
    );
    assert_ne!(
        pad(&s) & ButtonMask::R,
        0,
        "plain R1 did not reach the MD six-button Z"
    );
    s.feed([RawEvent::Up(Btn::R1)], 160);

    // SELECT+R1 is still Save-State.
    s.feed([RawEvent::Down(Btn::Select)], 200);
    s.feed([RawEvent::Down(Btn::R1)], 220);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateSaved),
        "SELECT+R1 no longer saves a state"
    );
    assert!(
        !s.app().picture_fit(),
        "SELECT+R1 changed the picture instead of saving"
    );
    assert_eq!(
        pad(&s) & ButtonMask::R,
        0,
        "SELECT+R1 changed the picture and reached MD Z"
    );
    s.feed([RawEvent::Up(Btn::R1)], 240);

    // SELECT+L2/R2 is the picture chord, six pixels not shared with the state
    // shortcuts.
    s.feed([RawEvent::Down(Btn::L2)], 260);
    assert!(
        s.app().picture_fit(),
        "SELECT+L2 did not switch MD to fill mode"
    );
    assert_eq!(
        pad(&s) & (ButtonMask::L | ButtonMask::R),
        0,
        "SELECT+L2 reached the game as a shoulder"
    );
    s.feed([RawEvent::Up(Btn::L2)], 280);

    s.feed([RawEvent::Down(Btn::R2)], 300);
    assert!(
        !s.app().picture_fit(),
        "SELECT+R2 did not return MD to actual size"
    );
    s.feed([RawEvent::Up(Btn::R2)], 320);

    // SELECT+L1 is still Load-State.
    s.feed([RawEvent::Down(Btn::L1)], 400);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateLoaded),
        "SELECT+L1 no longer loads a state"
    );
    assert!(
        !s.app().picture_fit(),
        "SELECT+L1 changed the picture instead of loading"
    );
    assert_eq!(
        pad(&s) & ButtonMask::L,
        0,
        "SELECT+L1 changed the picture and reached MD X"
    );
    s.feed([RawEvent::Up(Btn::L1)], 420);
    s.feed([RawEvent::Up(Btn::Select)], 440);
}

#[test]
fn sfc_shoulders_reach_the_game_and_select_keeps_the_state_keys() {
    let d = common::tmp_root_with_sfc_carts(&["Mario", "Zzz"]);
    let mut s = session_playing(d.path());
    assert!(!s.app().picture_fit(), "SFC opened in fill mode");

    s.feed([RawEvent::Down(Btn::L1)], 100);
    assert!(
        !s.app().picture_fit(),
        "plain L1 changed the SFC picture instead of reaching the game"
    );
    assert_ne!(
        pad(&s) & ButtonMask::L,
        0,
        "plain L1 did not reach the SFC L"
    );
    s.feed([RawEvent::Up(Btn::L1)], 120);
    s.feed([RawEvent::Down(Btn::R1)], 140);
    assert!(
        !s.app().picture_fit(),
        "plain R1 changed the SFC picture instead of reaching the game"
    );
    assert_ne!(
        pad(&s) & ButtonMask::R,
        0,
        "plain R1 did not reach the SFC R"
    );
    s.feed([RawEvent::Up(Btn::R1)], 160);

    // SELECT+R1 is still Save-State.
    s.feed([RawEvent::Down(Btn::Select)], 200);
    s.feed([RawEvent::Down(Btn::R1)], 220);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateSaved),
        "SELECT+R1 no longer saves a state"
    );
    assert!(
        !s.app().picture_fit(),
        "SELECT+R1 changed the picture instead of saving"
    );
    assert_eq!(
        pad(&s) & ButtonMask::R,
        0,
        "SELECT+R1 changed the picture and reached the SFC R"
    );
    s.feed([RawEvent::Up(Btn::R1)], 240);

    // SELECT+L2/R2 is the picture chord.
    s.feed([RawEvent::Down(Btn::L2)], 260);
    assert!(
        s.app().picture_fit(),
        "SELECT+L2 did not switch SFC to fill mode"
    );
    assert_eq!(
        pad(&s) & (ButtonMask::L | ButtonMask::R),
        0,
        "SELECT+L2 reached the game as a shoulder"
    );
    s.feed([RawEvent::Up(Btn::L2)], 280);

    s.feed([RawEvent::Down(Btn::R2)], 300);
    assert!(
        !s.app().picture_fit(),
        "SELECT+R2 did not return SFC to actual size"
    );
    s.feed([RawEvent::Up(Btn::R2)], 320);

    // SELECT+L1 is still Load-State.
    s.feed([RawEvent::Down(Btn::L1)], 400);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateLoaded),
        "SELECT+L1 no longer loads a state"
    );
    assert!(
        !s.app().picture_fit(),
        "SELECT+L1 changed the picture instead of loading"
    );
    assert_eq!(
        pad(&s) & ButtonMask::L,
        0,
        "SELECT+L1 changed the picture and reached the SFC L"
    );
    s.feed([RawEvent::Up(Btn::L1)], 420);
    s.feed([RawEvent::Up(Btn::Select)], 440);
}

/// Remapping Save/Load from SELECT+R1/L1 to SELECT+R2/L2 must replace the
/// factory chords, not add a second working set beside them.
#[test]
fn remapped_state_shortcuts_replace_the_old_select_chords() {
    use slot_store::{Binding, Device, Modifier, Shortcut, ShortcutKeys};

    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut keys = ShortcutKeys::default();
    keys.set(
        Shortcut::SaveState,
        Binding::with(Modifier::Select, Device::R2),
    );
    keys.set(
        Shortcut::LoadState,
        Binding::with(Modifier::Select, Device::L2),
    );
    slot_store::write_shortcuts(d.path(), &keys).expect("write shortcuts.txt");
    let mut s = session_playing(d.path());

    // Old SELECT+R1 must no longer save; R1 now belongs to the game.
    s.feed([RawEvent::Down(Btn::Select)], 100);
    s.feed([RawEvent::Down(Btn::R1)], 120);
    assert_ne!(
        s.app().toast(),
        Some(slot_ui::Toast::StateSaved),
        "old SELECT+R1 still saves after SaveState was moved to SELECT+R2"
    );
    assert_ne!(
        pad(&s) & ButtonMask::R,
        0,
        "R1 did not reach the game after its SaveState chord was replaced"
    );
    s.feed([RawEvent::Up(Btn::R1)], 140);
    s.feed([RawEvent::Up(Btn::Select)], 160);

    // Old SELECT+L1 must no longer load; L1 now belongs to the game.
    s.feed([RawEvent::Down(Btn::Select)], 200);
    s.feed([RawEvent::Down(Btn::L1)], 220);
    assert_ne!(
        s.app().toast(),
        Some(slot_ui::Toast::StateLoaded),
        "old SELECT+L1 still loads after LoadState was moved to SELECT+L2"
    );
    assert_ne!(
        pad(&s) & ButtonMask::L,
        0,
        "L1 did not reach the game after its LoadState chord was replaced"
    );
    s.feed([RawEvent::Up(Btn::L1)], 240);
    s.feed([RawEvent::Up(Btn::Select)], 260);

    // The new chords save and load, without leaking shoulders or SELECT.
    s.feed([RawEvent::Down(Btn::Select)], 300);
    s.feed([RawEvent::Down(Btn::R2)], 320);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateSaved),
        "new SELECT+R2 did not save"
    );
    assert_eq!(
        pad(&s) & (ButtonMask::L | ButtonMask::R),
        0,
        "the new SELECT+R2 shortcut leaked a shoulder into the core"
    );
    s.feed([RawEvent::Up(Btn::R2)], 340);
    s.feed([RawEvent::Up(Btn::Select)], 360);
    for _ in 0..4 {
        s.update(1.0 / 60.0);
    }
    assert_eq!(
        pad(&s) & ButtonMask::SELECT,
        0,
        "the custom SELECT chord leaked SELECT into the core after release"
    );

    s.feed([RawEvent::Down(Btn::Select)], 400);
    s.feed([RawEvent::Down(Btn::L2)], 420);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateLoaded),
        "new SELECT+L2 did not load"
    );
    assert_eq!(
        pad(&s) & (ButtonMask::L | ButtonMask::R),
        0,
        "the new SELECT+L2 shortcut leaked a shoulder into the core"
    );
    s.feed([RawEvent::Up(Btn::L2)], 440);
    s.feed([RawEvent::Up(Btn::Select)], 460);

    // An untouched factory chord still works through the gesture layer.
    s.feed([RawEvent::Down(Btn::Select)], 500);
    s.feed([RawEvent::Down(Btn::A)], 520);
    assert!(
        s.app().shader_panel_open(),
        "untouched SELECT+A stopped working after remapping the state shortcuts"
    );
    s.feed([RawEvent::Up(Btn::A)], 540);
    s.feed([RawEvent::Up(Btn::Select)], 560);
}

/// MD/SFC reserve SELECT+L2/R2 for the picture chord by default, but an
/// explicit shortcut remap onto those chords must win instead of silently
/// turning the shortcut into a picture toggle.
#[test]
fn custom_state_chords_win_over_the_md_display_chord() {
    use slot_store::{Binding, Device, Modifier, Shortcut, ShortcutKeys};

    let d = common::tmp_root_with_md_carts(&["Sonic", "Zzz"]);
    let mut keys = ShortcutKeys::default();
    keys.set(
        Shortcut::SaveState,
        Binding::with(Modifier::Select, Device::R2),
    );
    keys.set(
        Shortcut::LoadState,
        Binding::with(Modifier::Select, Device::L2),
    );
    slot_store::write_shortcuts(d.path(), &keys).expect("write shortcuts.txt");
    let mut s = session_playing(d.path());
    assert!(!s.app().picture_fit(), "MD opened in fill mode");

    s.feed([RawEvent::Down(Btn::Select)], 100);
    s.feed([RawEvent::Down(Btn::R2)], 120);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateSaved),
        "custom SELECT+R2 did not save on MD"
    );
    assert!(
        !s.app().picture_fit(),
        "custom SELECT+R2 was treated as the MD picture chord"
    );
    s.feed([RawEvent::Up(Btn::R2)], 140);
    s.feed([RawEvent::Up(Btn::Select)], 160);

    s.feed([RawEvent::Down(Btn::Select)], 200);
    s.feed([RawEvent::Down(Btn::L2)], 220);
    assert_eq!(
        s.app().toast(),
        Some(slot_ui::Toast::StateLoaded),
        "custom SELECT+L2 did not load on MD"
    );
    assert!(
        !s.app().picture_fit(),
        "custom SELECT+L2 was treated as the MD picture chord"
    );
    s.feed([RawEvent::Up(Btn::L2)], 240);
    s.feed([RawEvent::Up(Btn::Select)], 260);
}

/// The mapping popup must see raw physical keys through the real input
/// pipeline: plain L2/R2 are normally turned into rewind/fast-forward and
/// SELECT+button into a factory/custom shortcut before the App sees them.
#[test]
fn shortcut_capture_records_plain_l2_and_select_r2_through_the_session() {
    use slot_ui::{QuickRow, QuickValue};
    use slot_store::Device;

    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    common::clocked(d.path());
    // Free plain L2/R2 and SELECT+L2/R2 from their factory shortcuts so only
    // the capture result can claim them (the clash guard would otherwise
    // reject the staged binding).
    let mut initial = slot_store::ShortcutKeys::default();
    for disabled in [
        slot_store::Shortcut::Rewind,
        slot_store::Shortcut::FastForward,
        slot_store::Shortcut::PaletteBack,
        slot_store::Shortcut::PaletteNext,
    ] {
        initial.set(disabled, None);
    }
    slot_store::write_shortcuts(d.path(), &initial).expect("write initial shortcuts");
    let mut s = common::boot_session(d.path().to_path_buf());
    let mut t = 100u64;
    let press = |s: &mut Session, btn: Btn, t: &mut u64| {
        s.feed([RawEvent::Down(btn)], *t);
        *t += 20;
        s.feed([RawEvent::Up(btn)], *t);
        *t += 20;
    };

    // Open 快捷键映射 -> 保存状态 through the real raw-input pipeline.
    press(&mut s, Btn::Menu, &mut t);
    let row = QuickRow::ShortcutSaveState;
    let mut path = Vec::new();
    let mut current = row;
    while let Some(parent) = current.parent() {
        path.push(parent);
        current = parent;
    }
    path.reverse();
    for step in path {
        for _ in 0..step.position() {
            press(&mut s, Btn::Down, &mut t);
        }
        press(&mut s, Btn::A, &mut t);
    }
    for _ in 0..row.position() {
        press(&mut s, Btn::Down, &mut t);
    }
    assert_eq!(s.app().quick_menu(), Some(row), "did not reach 保存状态 row");

    // Plain L2 must be captured as L2, not swallowed as RewindStart.
    press(&mut s, Btn::A, &mut t);
    assert!(
        s.app().utility_text().is_some(),
        "A did not open the shortcut capture popup"
    );
    press(&mut s, Btn::L2, &mut t);
    press(&mut s, Btn::Menu, &mut t);
    press(&mut s, Btn::A, &mut t);
    assert_eq!(
        s.app().quick_value(QuickRow::ShortcutSaveState),
        Some(QuickValue::PlainShortcut(Device::L2)),
        "plain L2 was not captured for SaveState"
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("save_state=l2\n"), "{text}");

    // Move to 读取状态: SELECT+R2 must be captured immediately (without
    // holding SELECT for the 600 ms hand-over window), and the existing
    // SaveState=L2 binding must not fire while capture is active.
    press(&mut s, Btn::Down, &mut t);
    assert_eq!(s.app().quick_menu(), Some(QuickRow::ShortcutLoadState));
    press(&mut s, Btn::A, &mut t);
    s.feed([RawEvent::Down(Btn::Select)], t);
    t += 20;
    s.feed([RawEvent::Down(Btn::R2)], t);
    t += 20;
    s.feed([RawEvent::Up(Btn::R2)], t);
    t += 20;
    s.feed([RawEvent::Up(Btn::Select)], t);
    t += 20;
    press(&mut s, Btn::Menu, &mut t);
    press(&mut s, Btn::A, &mut t);
    assert_eq!(
        s.app().quick_value(QuickRow::ShortcutLoadState),
        Some(QuickValue::Shortcut(Device::R2)),
        "SELECT+R2 was not captured for LoadState"
    );
    let text = std::fs::read_to_string(d.path().join("linkSlot/Config/shortcuts.txt")).unwrap();
    assert!(text.contains("load_state=select+r2\n"), "{text}");
    assert!(text.contains("save_state=l2\n"), "{text}");
}

/// The Super Famicom's X/Y are real buttons: the session opens the core with
/// `direct_xy`, so the turbo remap leaves them alone.  A GBA cart keeps the
/// turbo path, where X/Y are the auto-fire keys rather than pad buttons.
#[test]
fn sfc_x_and_y_go_to_the_core_instead_of_the_turbo_remap() {
    let d = common::tmp_root_with_sfc_carts(&["Mario", "Zzz"]);
    let mut s = session_playing(d.path());
    assert!(
        s.emu().expect("no core in the slot").direct_xy(),
        "the SFC still routes X/Y through the turbo remap"
    );

    s.feed([RawEvent::Down(Btn::X)], 100);
    s.feed([RawEvent::Down(Btn::Y)], 116);
    assert_ne!(pad(&s) & ButtonMask::X, 0, "SFC X never reached the pad");
    assert_ne!(pad(&s) & ButtonMask::Y, 0, "SFC Y never reached the pad");
    s.feed([RawEvent::Up(Btn::X)], 132);
    s.feed([RawEvent::Up(Btn::Y)], 148);

    let g = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let gba = session_playing(g.path());
    assert!(
        !gba.emu().expect("no core in the slot").direct_xy(),
        "the GBA lost its X/Y turbo keys"
    );
}

/// Pressing SELECT while a shoulder is already held arms the picture chord.
/// The shoulder's release must still reach the gesture layer, or the game
/// keeps fast-forwarding after the key came up.
#[test]
fn sfc_fast_forward_released_under_the_picture_chord_stops() {
    let d = common::tmp_root_with_sfc_carts(&["Mario", "Zzz"]);
    let mut s = session_playing(d.path());
    let mut now = run(&mut s, 0, 2);

    s.feed([RawEvent::Down(Btn::R2)], now + 16);
    now = run(&mut s, now + 16, 2);
    assert_eq!(
        s.app().ff_badge(),
        Some(Icon::FastForward),
        "hold-to-fast-forward never started"
    );

    s.feed([RawEvent::Down(Btn::Select)], now + 16);
    s.feed([RawEvent::Up(Btn::R2)], now + 32);
    now = run(&mut s, now + 32, 3);
    assert_eq!(
        s.app().ff_badge(),
        None,
        "the released R2 is still fast-forwarding"
    );
    s.feed([RawEvent::Up(Btn::Select)], now + 16);
}

/// The same release rule for hold-to-rewind.
#[test]
fn sfc_rewind_released_under_the_picture_chord_stops() {
    let d = common::tmp_root_with_sfc_carts(&["Mario", "Zzz"]);
    let mut s = session_playing(d.path());
    let now = run(&mut s, 0, 2);

    s.feed([RawEvent::Down(Btn::L2)], now + 16);
    assert!(s.rewinding(), "hold-to-rewind never started");
    s.feed([RawEvent::Down(Btn::Select)], now + 32);
    s.feed([RawEvent::Up(Btn::L2)], now + 48);
    assert!(!s.rewinding(), "the released L2 is still rewinding");
    s.feed([RawEvent::Up(Btn::Select)], now + 64);
}

#[test]
fn l_and_r_change_the_mode_on_a_game_boy_cart_and_not_on_a_gba_one() {
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    let mut s = session_playing(d.path());
    assert_eq!(
        s.app().source_rect(),
        WHOLE_TEXTURE,
        "it did not open actual size"
    );

    s.feed([RawEvent::Down(Btn::L1)], 100);
    assert_eq!(
        s.app().source_rect(),
        GB_WINDOW,
        "L did not stretch the picture"
    );
    assert_eq!(pad(&s) & ButtonMask::L, 0, "L reached the game as well");
    s.feed([RawEvent::Up(Btn::L1)], 120);

    s.feed([RawEvent::Down(Btn::R1)], 200);
    assert_eq!(
        s.app().source_rect(),
        WHOLE_TEXTURE,
        "R did not give it back"
    );
    assert_eq!(pad(&s) & ButtonMask::R, 0, "R reached the game as well");
    s.feed([RawEvent::Up(Btn::R1)], 220);

    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut s = session_playing(d.path());
    s.feed([RawEvent::Down(Btn::L1)], 100);
    assert_ne!(pad(&s) & ButtonMask::L, 0, "the GBA lost its own L");
    s.feed([RawEvent::Down(Btn::R1)], 120);
    assert_ne!(pad(&s) & ButtonMask::R, 0, "the GBA lost its own R");
    assert_eq!(
        s.app().source_rect(),
        WHOLE_TEXTURE,
        "a GBA picture moved when its shoulders were pressed"
    );
}

#[test]
fn a_shoulder_held_across_the_insert_does_not_stick_on_the_pad() {
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    common::clocked(d.path());
    let mut s = common::boot_session(d.path().to_path_buf());
    s.feed([RawEvent::Down(Btn::L1)], 16);
    s.feed([RawEvent::Down(Btn::A)], 32);
    s.feed([RawEvent::Up(Btn::A)], 48);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(s.app().phase(), Phase::Playing { .. }) {
        assert!(Instant::now() < deadline, "the cart never seated");
        s.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    s.feed([RawEvent::Up(Btn::L1)], 1000);
    assert_eq!(
        pad(&s) & ButtonMask::L,
        0,
        "the pad is still holding L after the finger came off it"
    );
}

#[test]
fn a_shoulder_still_held_when_the_cart_seats_never_reaches_a_game_boy_core() {
    for (label, root, want_held) in [
        (
            "GB",
            common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]),
            false,
        ),
        (
            "GBA",
            common::tmp_root_with_carts(&["Emerald", "Zzz"]),
            true,
        ),
    ] {
        common::clocked(root.path());
        let mut s = common::boot_session(root.path().to_path_buf());
        s.feed([RawEvent::Down(Btn::L1)], 16);
        s.feed([RawEvent::Down(Btn::A)], 32);
        s.feed([RawEvent::Up(Btn::A)], 48);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut now = 48;
        while !matches!(s.app().phase(), Phase::Playing { .. }) {
            assert!(Instant::now() < deadline, "{label}: the cart never seated");
            now += 16;
            s.feed([], now);
            s.update(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            pad(&s) & ButtonMask::L != 0,
            want_held,
            "{label}: the core is holding L {} the cart seated under a thumb that never moved",
            if want_held {
                "nowhere after"
            } else {
                "ever since"
            }
        );
    }
}

#[test]
fn the_picture_mode_is_remembered_per_cart() {
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    let mut s = session_playing(d.path());
    s.feed([RawEvent::Down(Btn::L1)], 100);
    s.feed([RawEvent::Up(Btn::L1)], 120);
    assert_eq!(video_mode_for(d.path(), "Tetris"), VideoMode::Stretch);
    assert_eq!(
        video_mode_for(d.path(), "Zzz"),
        VideoMode::Actual,
        "the press was recorded against another cart as well"
    );
    drop(s);

    let mut s = session_playing(d.path());
    assert_eq!(
        s.app().source_rect(),
        GB_WINDOW,
        "the cart did not come back stretched"
    );
    s.feed([RawEvent::Down(Btn::R1)], 100);
    assert_eq!(video_mode_for(d.path(), "Tetris"), VideoMode::Actual);
    assert_eq!(s.app().source_rect(), WHOLE_TEXTURE);
}

#[test]
fn a_cart_with_no_line_reads_as_actual_size() {
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    assert!(
        !d.path().join(VIDEO_MODE_FILE).exists(),
        "the fixture already wrote the file"
    );
    assert_eq!(video_mode_for(d.path(), "Tetris"), VideoMode::Actual);

    let s = session_playing(d.path());
    assert_eq!(
        s.app().source_rect(),
        WHOLE_TEXTURE,
        "a cart with no line did not open at actual size"
    );
}

#[test]
fn the_power_menus_own_buttons_never_reach_the_game() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut state = slot_store::read_slot_state(d.path());
    state.power_hold_off = false;
    slot_store::write_slot_state(d.path(), &state).unwrap();
    let mut s = session_playing(d.path());
    s.feed([RawEvent::Down(Btn::Power)], 1000);
    s.feed([], 2100);
    assert!(
        s.app().power_menu().is_some(),
        "the power menu never opened"
    );
    s.feed([RawEvent::Up(Btn::Power)], 2110);
    s.feed([RawEvent::Down(Btn::Down)], 2200);
    assert_eq!(
        pad(&s) & ButtonMask::DOWN,
        0,
        "the press that moved the power menu's bar reached the game"
    );
    s.feed([RawEvent::Down(Btn::B)], 2300);
    assert!(s.app().power_menu().is_none(), "B did not dismiss the menu");
    assert_eq!(
        pad(&s) & ButtonMask::B,
        0,
        "the B that cancelled the power menu was handed to the game underneath it"
    );
}

#[test]
fn a_chorded_select_never_reaches_the_pad() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut s = session_playing(d.path());
    let (power, backlight) = common::panel(d.path(), Duration::from_secs(180));
    s.app_mut().set_power(power);
    let lit = backlight.load(Ordering::Relaxed);
    assert!(
        lit > 0 && lit < slot_store::BRIGHTNESS_MAX,
        "the level has to have room to move"
    );

    s.feed([RawEvent::Down(Btn::Select)], 1000);
    assert_eq!(
        pad(&s) & ButtonMask::SELECT,
        0,
        "the game got a SELECT that may yet be a chord"
    );

    s.feed([RawEvent::Down(Btn::Up)], 1120);
    assert_eq!(
        backlight.load(Ordering::Relaxed),
        lit + 1,
        "SELECT+Up stopped being the brightness chord"
    );
    assert_eq!(
        pad(&s) & ButtonMask::UP,
        0,
        "the chord's second key reached the game as well as firing the chord"
    );
    s.feed([RawEvent::Up(Btn::Up)], 1200);
    assert_eq!(
        pad(&s) & ButtonMask::UP,
        0,
        "the release of a swallowed press reached the game on its own"
    );

    s.feed([RawEvent::Up(Btn::Select)], 1400);
    assert_eq!(
        pad(&s) & ButtonMask::SELECT,
        0,
        "the chord's SELECT reached the game on its release"
    );
}

#[test]
fn a_latched_fast_forward_does_not_outlive_the_cart() {
    let d = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let mut s = session_playing(d.path());
    s.feed([RawEvent::Down(Btn::R2)], 1000);
    s.feed([RawEvent::Up(Btn::R2)], 1050);
    s.feed([RawEvent::Down(Btn::R2)], 1150);
    s.feed([RawEvent::Up(Btn::R2)], 1200);
    let mut now = run(&mut s, 1200, 2);
    assert_eq!(
        s.app().ff_badge(),
        Some(Icon::FastForwardLatched),
        "the latch never took"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.emu().map(EmuHandle::observed_speed) != Some(Speed::Fast) {
        assert!(Instant::now() < deadline, "the worker never ran fast");
        now = run(&mut s, now, 1);
    }
    s.feed([RawEvent::Down(Btn::Menu)], now + 16);
    now = run(&mut s, now + 1100, 250);
    s.feed([RawEvent::Up(Btn::Menu)], now + 16);
    now += 32;
    assert!(
        matches!(s.app().phase(), Phase::Shelf),
        "the cart never came out"
    );
    s.feed([RawEvent::Down(Btn::A)], now);
    s.feed([RawEvent::Up(Btn::A)], now + 16);
    now += 32;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !matches!(s.app().phase(), Phase::Playing { .. }) {
        assert!(Instant::now() < deadline, "the cart never seated");
        now += 16;
        s.feed([], now);
        s.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    run(&mut s, now, 60);
    assert_eq!(
        s.app().ff_badge(),
        None,
        "the next cart came up with the last cart's latch still showing"
    );
    assert_ne!(
        s.emu().map(EmuHandle::observed_speed),
        Some(Speed::Fast),
        "the next cart came up fast forwarding off a latch the last one was left holding"
    );
}

fn run(s: &mut Session, from: u64, frames: u64) -> u64 {
    let mut now = from;
    for _ in 0..frames {
        now += 16;
        s.feed([], now);
        s.update(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(1));
    }
    now
}

#[test]
fn the_colour_shortcut_reaches_the_core_already_running() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut s, _motor) = common::session_with_platform(d.path());
    s.app_mut().apply(slot_input::Action::Insert);

    let before = s.app().colour_correction();
    s.app_mut()
        .apply(slot_input::Action::ColourCorrectionToggle);

    assert_eq!(
        s.app().colour_correction(),
        !before,
        "the shortcut did not flip the setting"
    );
    assert_eq!(
        s.app_mut().take_colour_correction(),
        Some(!before),
        "the change was written down but never queued for the core already running, which is \
         the whole of what this shortcut is for"
    );
}

#[test]
fn the_colour_shortcut_names_the_state_it_arrived_at() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut s, _motor) = common::session_with_platform(d.path());
    s.app_mut().apply(slot_input::Action::Insert);

    for _ in 0..2 {
        let want = match s.app().colour_correction() {
            true => slot_ui::Toast::ColourOff,
            false => slot_ui::Toast::ColourOn,
        };
        s.app_mut()
            .apply(slot_input::Action::ColourCorrectionToggle);
        assert_eq!(
            s.app().toast(),
            Some(want),
            "the banner named the state the toggle left, not the one it reached"
        );
    }
}

#[test]
fn a_letter_jump_names_the_shelf_plate() {
    let mut a = app_with_carts(&["Alpha", "Bravo"]);
    assert_eq!(
        a.shelf_plate_text().map(|p| p.0).as_deref(),
        Some("GBA"),
        "the plate did not name the shelf the card is on"
    );

    a.apply(Action::GbaDown(Btn::Down));
    assert_eq!(a.shelf_plate_text().map(|p| p.0).as_deref(), Some("B"));

    a.apply(Action::GbaDown(Btn::Left));
    a.apply(Action::GbaDown(Btn::Down));
    assert_eq!(a.shelf_plate_text().map(|p| p.0).as_deref(), Some("B"));
}

#[test]
fn the_shader_shortcut_opens_the_two_row_panel_and_edits_shader_and_blending() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut s, _motor) = common::session_with_platform(d.path());
    s.app_mut().apply(slot_input::Action::Insert);
    use slot_store::{Blending, Shader};

    // 旧快捷键不再直接轮换着色器，而是打开黑框浮层，停在第一行。
    s.app_mut().apply(slot_input::Action::ShaderNext);
    assert_eq!(s.app().screen_shader(), Shader::Grid, "opening must not cycle");
    assert_eq!(s.app().shader_panel_selected(), Some(0));
    assert_eq!(s.app().toast(), None, "the panel is its own feedback");
    assert_eq!(
        s.app().shader_panel_view(slot_ui::Language::ZhCn),
        Some((0, "网格", "关闭"))
    );

    // 第一行：左右改着色器，立刻落盘；GB 桶不受 GBA 影响。
    s.app_mut().apply(Action::GbaDown(Btn::Right));
    assert_eq!(slot_store::read_slot_state(d.path()).shader_gba, Shader::Dot);
    assert_eq!(
        s.app().shader_panel_view(slot_ui::Language::ZhCn),
        Some((0, "点阵", "关闭"))
    );
    s.app_mut().apply(Action::GbaDown(Btn::Left));
    assert_eq!(slot_store::read_slot_state(d.path()).shader_gba, Shader::Grid);
    assert_eq!(
        slot_store::read_slot_state(d.path()).shader_gb,
        Shader::Simpletex,
        "a GBA cart moved the GB shader"
    );

    // 第二行：左右改帧混合，着色器不能被顺带改掉。
    s.app_mut().apply(Action::GbaDown(Btn::Down));
    assert_eq!(s.app().shader_panel_selected(), Some(1));
    s.app_mut().apply(Action::GbaDown(Btn::Right));
    assert_eq!(
        slot_store::read_slot_state(d.path()).blending_gba,
        Blending::Mix
    );
    s.app_mut().apply(Action::GbaDown(Btn::Right));
    let state = slot_store::read_slot_state(d.path());
    assert_eq!(state.blending_gba, Blending::Ghosting);
    assert_eq!(state.blending_gb, Blending::Off);
    assert_eq!(state.shader_gba, Shader::Grid);
    assert_eq!(
        s.app().shader_panel_view(slot_ui::Language::ZhCn),
        Some((1, "网格", "液晶拖影"))
    );
    assert_eq!(
        s.app().blending_lcd(),
        slot_gfx::Lcd::Gba,
        "GBA uses the GBA response curve"
    );

    // A 只负责关面板；选项保留。
    s.app_mut().apply(Action::GbaDown(Btn::A));
    assert!(!s.app().shader_panel_open());
    assert_eq!(
        s.app().shader_panel_view(slot_ui::Language::ZhCn),
        None,
        "closed panel has no view"
    );

    // 备用快捷键同样打开面板；面板开着时再按快捷键直接切着色器。
    s.app_mut().apply(slot_input::Action::ShaderPrev);
    assert_eq!(s.app().shader_panel_selected(), Some(0));
    s.app_mut().apply(slot_input::Action::ShaderPrev);
    assert_eq!(
        slot_store::read_slot_state(d.path()).shader_gba,
        Shader::Lcd3x
    );
    s.app_mut().apply(Action::GbaDown(Btn::B));
    assert!(!s.app().shader_panel_open());
}

#[test]
fn the_shader_shortcut_does_nothing_on_the_shelf() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    let (mut s, _motor) = common::session_with_platform(d.path());
    let before = slot_store::read_slot_state(d.path());
    s.app_mut().apply(slot_input::Action::ShaderNext);
    let after = slot_store::read_slot_state(d.path());
    assert_eq!(
        (after.shader_gba, after.shader_gb),
        (before.shader_gba, before.shader_gb)
    );
    assert_eq!(s.app().toast(), None);
}

#[test]
fn the_shader_shortcut_does_nothing_in_the_save_state_switcher() {
    let d = common::tmp_root_with_carts(&["Emerald", "Fusion"]);
    slot_store::StateRing::new(d.path(), Platform::Gba, Core::Mgba, "Emerald")
        .push(&[1u8; 64], b"png", "2026-08-09_00-00-00")
        .unwrap();
    let mut a = common::app_in_switcher(d.path(), "Emerald");
    assert!(matches!(a.phase(), Phase::Polaroids { .. }));
    let before = slot_store::read_slot_state(d.path()).shader_gba;
    a.apply(Action::ShaderNext);
    a.apply(Action::ShaderPrev);
    a.apply(Action::ShaderPrev);
    assert_eq!(slot_store::read_slot_state(d.path()).shader_gba, before);
    assert_eq!(a.toast(), None);
}

#[test]
fn the_front_deck_shows_the_default_shell_even_without_custom_fronts() {
    let dir = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    write_slot_state(
        dir.path(),
        &SlotState {
            clock_set: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut app = App::boot(dir.path());
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::X));
    assert_eq!(app.front_deck_status(), Some((1, 0)));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.front_deck_status(), None);
}

#[test]
fn switching_the_front_keeps_the_current_pcb_visible() {
    let dir = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let root = dir.path();
    let mut manifest = slot_store::fronts::FrontManifest::default();
    let faces = slot_store::fronts::face_dir(root, Platform::Gba, "Emerald");
    std::fs::create_dir_all(&faces).unwrap();
    std::fs::write(faces.join("custom.png"), b"not decoded here").unwrap();
    manifest.faces.push(slot_store::fronts::FrontFace {
        id: "custom".into(),
        name: "Custom".into(),
        file: "custom.png".into(),
        model: "any".into(),
        order: 0,
        created: 0,
        source: slot_store::fronts::FrontSource::Upload,
        project: None,
    });
    slot_store::fronts::save(
        root,
        Platform::Gba,
        "Emerald",
        &root.join("Games/GBA/Emerald.gba"),
        &manifest,
    )
    .unwrap();
    write_slot_state(
        root,
        &SlotState {
            clock_set: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut app = App::boot(root);
    app.apply(Action::GbaDown(Btn::Start));
    app.set_core_board_faces(TexId::from_raw(1), TexId::from_raw(2));
    assert!(app.core_faces_ready());

    app.apply(Action::GbaDown(Btn::X));
    app.apply(Action::GbaDown(Btn::Right));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.front_deck_status(), None);
    assert!(
        app.core_faces_ready(),
        "the PCB vanished while the new front was being rebuilt"
    );
}

#[test]
fn the_front_deck_shows_default_plus_five_faces_and_wraps() {
    let dir = common::tmp_root_with_carts(&["Emerald", "Zzz"]);
    let root = dir.path();
    let mut manifest = slot_store::fronts::FrontManifest::default();
    let faces = slot_store::fronts::face_dir(root, Platform::Gba, "Emerald");
    std::fs::create_dir_all(&faces).unwrap();
    for index in 0..5 {
        let id = format!("f{index}");
        std::fs::write(faces.join(format!("{id}.png")), b"not decoded here").unwrap();
        manifest.faces.push(slot_store::fronts::FrontFace {
            id,
            name: format!("Face {index}"),
            file: format!("f{index}.png"),
            model: "any".into(),
            order: index,
            created: 0,
            source: slot_store::fronts::FrontSource::Upload,
            project: None,
        });
    }
    slot_store::fronts::save(
        root,
        Platform::Gba,
        "Emerald",
        &root.join("Games/GBA/Emerald.gba"),
        &manifest,
    )
    .unwrap();

    write_slot_state(
        root,
        &SlotState {
            clock_set: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut app = App::boot(root);
    app.apply(Action::GbaDown(Btn::Start));
    app.apply(Action::GbaDown(Btn::X));
    assert_eq!(app.front_deck_status(), Some((6, 0)));
    app.apply(Action::GbaDown(Btn::Left));
    app.apply(Action::GbaUp(Btn::Left));
    assert_eq!(app.front_deck_status(), Some((6, 5)));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.front_deck_status(), None);
    let meta = slot_store::cart_meta::read(
        root,
        Platform::Gba,
        &root.join("Games/GBA/Emerald.gba"),
        "Emerald",
    )
    .unwrap();
    assert_eq!(slot_store::fronts::selected_id(&meta), Some("f4"));
    app.apply(Action::GbaDown(Btn::X));
    assert_eq!(app.front_deck_status(), Some((6, 5)));
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.front_deck_status(), Some((6, 0)));
    app.apply(Action::GbaDown(Btn::A));
    let meta = slot_store::cart_meta::read(
        root,
        Platform::Gba,
        &root.join("Games/GBA/Emerald.gba"),
        "Emerald",
    )
    .unwrap();
    assert_eq!(slot_store::fronts::selected_id(&meta), None);
    app.apply(Action::GbaDown(Btn::X));
    assert_eq!(
        app.front_deck_status(),
        Some((6, 0)),
        "reopening the PCB after choosing the default shell selected the custom front again"
    );
    let selected = app
        .carts()
        .find(|cart| cart.stem == "Emerald")
        .expect("selected cart");
    assert_eq!(
        selected.front, None,
        "the shelf cart still points at the custom front after choosing the default shell"
    );
}

/// The backing plates behind the side cartridges are uploaded once at boot;
/// a rack rebuilt after that must get them back.  The Favorites rack is
/// rebuilt on every favorite toggle, so it used to come back with no shadow.
#[test]
fn a_restocked_shelf_keeps_the_cart_shadow() {
    let mut a = app_with_carts(&["Aaa", "Bbb", "Ccc", "Ddd"]);
    let shadow = TexId::from_raw(0x5157);
    a.set_cart_shadow(shadow);
    a.set_gb_cart_shadows(shadow, shadow);
    let drawn = |a: &mut App| {
        let mut out = Vec::new();
        a.draw(&mut out);
        out.iter()
            .any(|d| matches!(*d, Draw::Tex { tex, .. } if tex == shadow))
    };
    assert!(drawn(&mut a), "the shelf had no shadow before the restock");

    for _ in 0..3 {
        a.apply(Action::FfStart);
        a.apply(Action::ShelfRight);
    }
    a.apply(Action::RewindStart);
    assert_eq!(a.shelf_platform_name(), Some("收藏"));
    assert!(
        drawn(&mut a),
        "the restocked favourites rack lost the shelf shadow"
    );
}



#[test]
fn sfc_and_md_long_press_use_photo_hold_led_sweep_without_legacy_floating_chip() {
    use slot::app::ShelfSync;
    let leds: Vec<TexId> = (0..24).map(|i| TexId::from_raw(1100 + i)).collect();
    let solid = TexId::from_raw(1199);
    let preview_index = |elapsed_ms: u64| -> usize {
        let q = ((elapsed_ms.saturating_sub(518)) as f32 / 1100.0).clamp(0.0, 1.0);
        let cycles = q * 1.1 / 1.1;
        let pos = 0.5 - 0.5 * (cycles * std::f32::consts::TAU).cos();
        (pos * 23.0_f32).round() as usize
    };

    // SFC: opened tinted board stays in place, ice-blue packet maps onto its photographed QFP.
    {
        let d = common::tmp_root_with_sfc_carts(&["STARFALL", "ZELDA"]);
        install_core(d.path(), "supafaust");
        let (_d, mut app) = booted_on_shelf(d);
        let f = fake_picker_faces(&mut app);
        app.set_sfc_tray_face(TexId::from_raw(970));
        let tag = TexId::from_raw(973);
        let tag_lit = TexId::from_raw(974);
        app.set_sync_picker_faces(tag, None, Some(tag_lit));
        app.set_gba_cloud_led_faces(leds.clone(), solid);
        app.apply(Action::GbaDown(Btn::Y));
        assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
        app.update(0.2);
        let early = frame(&app);
        assert!(tex_at(&early, f.board).is_some(), "photographic SFC board opens during hold");
        assert!(tex_at(&early, tag).is_none() && tex_at(&early, tag_lit).is_none());
        assert!(leds.iter().all(|id| tex_at(&early, *id).is_none()));
        app.update(0.8);
        let sweep = frame(&app);
        let idx = preview_index(1000);
        let (_, lens) = tex_at(&sweep, leds[idx]).expect("SFC ice-blue LED sweep frame during hold");
        assert!(near(lens, [381.81, 256.33, 41.32, 18.15]));
        assert!(tex_at(&sweep, tag).is_none() && tex_at(&sweep, tag_lit).is_none(),
            "no legacy floating navy chip/tag over SFC photo hold");
        assert!(tex_at(&sweep, solid).is_none(), "early preview should still be sweeping, not solid lit");
    }

    // MD: opened tinted board stays in place, ice-blue packet maps onto the photographed cloud QFP.
    {
        use slot_ui::gba_picker as gp;
        use slot_ui::md_picker as mp;
        let d = common::tmp_root_with_md_carts(&["matcha", "oolong"]);
        let (_d, mut app) = booted_on_shelf(d);
        let f = fake_picker_faces(&mut app);
        app.set_md_tray_face(TexId::from_raw(970));
        app.set_md_sync_face(TexId::from_raw(971));
        let tag = TexId::from_raw(973);
        let tag_lit = TexId::from_raw(974);
        app.set_sync_picker_faces(tag, None, Some(tag_lit));
        app.set_gba_cloud_led_faces(leds.clone(), solid);
        app.apply(Action::GbaDown(Btn::Y));
        assert!(matches!(app.shelf_sync(), ShelfSync::Holding { .. }));
        app.update(0.2);
        let early = frame(&app);
        assert!(tex_at(&early, f.board).is_some(), "photographic MD board opens during hold");
        assert!(tex_at(&early, tag).is_none() && tex_at(&early, tag_lit).is_none());
        assert!(leds.iter().all(|id| tex_at(&early, *id).is_none()));
        app.update(0.8);
        let sweep = frame(&app);
        let idx = preview_index(1000);
        let (_, lens) = tex_at(&sweep, leds[idx]).expect("MD ice-blue LED sweep frame during hold");
        let ux = mp::SYNC_W / 168.0;
        let uy = mp::SYNC_H / 158.0;
        let cx = mp::U2_CENTER_X - mp::SYNC_W / 2.0;
        let cy = mp::U2_CENTER_Y - mp::SYNC_H / 2.0;
        assert!(near(
            lens,
            [
                cx + (gp::CLOUD_LED_TEX_X as f32 - 412.0) * ux,
                cy + (gp::CLOUD_LED_TEX_Y as f32 - 93.0) * uy,
                gp::CLOUD_LED_TEX_W as f32 * ux,
                gp::CLOUD_LED_TEX_H as f32 * uy
            ]
        ));
        assert!(tex_at(&sweep, tag).is_none() && tex_at(&sweep, tag_lit).is_none(),
            "no legacy floating navy chip/tag over MD photo hold");
        assert!(tex_at(&sweep, solid).is_none(), "early preview should still be sweeping, not solid lit");
    }
}

#[test]
fn sfc_single_main_exchange_flies_both_qfps_and_locks_before_closing() {
    use slot::core_picker::GbaFocus;
    use slot_ui::sfc_picker as sp;
    let d = common::tmp_root_with_sfc_carts(&["STARFALL", "ZELDA"]);
    install_core(d.path(), "supafaust");
    let (d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    let swap = fake_swap_faces(&mut app);
    let white_frame = TexId::from_raw(980);
    let white_caret = TexId::from_raw(981);
    app.set_gbc_art_faces(TexId::from_raw(982), Vec::new(), white_frame, white_caret);

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    assert_eq!(app.core_picker_active(), Some(Core::Snes9x));
    assert_eq!(app.core_picker_standby(), vec![Core::Snes]);
    app.apply(Action::GbaDown(Btn::Right));
    assert_eq!(app.core_picker_gba_focus(), Some(GbaFocus::Standby(0)));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.core_picker_active(), Some(Core::Snes));
    assert_eq!(app.core_picker_standby(), vec![Core::Snes9x]);
    assert_eq!(slot_store::core_for(d.path(), "STARFALL"), Core::Snes);

    let (out_off, out_on) = swap.pair(Platform::Sfc, Core::Snes9x);
    let (in_off, in_on) = swap.pair(Platform::Sfc, Core::Snes);
    let out = frame(&app);
    assert!(tex_at(&out, swap.socket).is_some(), "SFC main socket covers the baked QFP");
    assert!(tex_at(&out, swap.bare_sfc).is_some(), "SFC swap uses the bare companion plate");
    assert!(turned_at(&out, out_off).is_some() && turned_at(&out, in_on).is_some());

    // Crossing at ~420 ms: supafaust on the upper arc, snes9x on the lower arc.
    app.update(0.42);
    let out = frame(&app);
    let (_, in_rect, in_turn) = turned_at(&out, in_off).expect("incoming supafaust off LED");
    let (_, out_rect, out_turn) = turned_at(&out, out_off).expect("outgoing snes9x off LED");
    let in_cy = in_rect[1] + in_rect[3] / 2.0;
    let out_cy = out_rect[1] + out_rect[3] / 2.0;
    assert!(in_cy < out_cy - 90.0, "SFC arcs need clear separation: {in_cy} vs {out_cy}");
    assert!(in_turn < 0.0 && out_turn > 0.0, "opposite banking on SFC");

    // Locked (~820 ms): lit sprites at their destination sockets + main white bracket.
    app.update(0.40);
    let out = frame(&app);
    let (_, landed_in, _) = turned_at(&out, in_on).expect("supafaust lit in the SFC main socket");
    let (_, landed_out, _) = turned_at(&out, out_on).expect("snes9x lit in the expansion bay");
    let (dx, dy) = sp::offset();
    assert!((landed_in[0] + landed_in[2] / 2.0 - (266.0 + dx)).abs() < 1.5);
    assert!((landed_in[1] + landed_in[3] / 2.0 - (242.0 + dy)).abs() < 1.5);
    assert!((landed_out[0] + landed_out[2] / 2.0 - (624.5 + dx)).abs() < 1.5);
    assert!((landed_out[1] + landed_out[3] / 2.0 - (207.0 + dy)).abs() < 1.5);
    let expected_main = [
        sp::CORE_CENTER_X + dx - sp::WHITE_FRAME_MAIN_W / 2.0,
        sp::CORE_CENTER_Y + dy - sp::WHITE_FRAME_MAIN_H / 2.0,
        sp::WHITE_FRAME_MAIN_W,
        sp::WHITE_FRAME_MAIN_H,
    ];
    let (_, main_frame) = tex_at(&out, white_frame).expect("SFC bracket locked on new main core");
    assert!(near(main_frame, expected_main));
    assert!(tex_at(&out, swap.bare_sfc).is_some(), "bare plate stays through the settle");

    app.update(0.5);
    assert_eq!(app.core_picker(), None, "SFC swap 900 ms + close 320 ms finished");
}

#[test]
fn gbc_promoting_arqgba_returns_outgoing_mgba_to_the_upper_bay_and_keeps_gpsp_lower() {
    let d = common::tmp_root_with_gb_carts(&["Tetris", "Zzz"]);
    let gb = d.path().join("Games/GB");
    let gbc = d.path().join("Games/GBC");
    let _ = std::fs::remove_dir(&gbc);
    std::fs::rename(&gb, &gbc).expect("move fixture cartridges into Games/GBC");
    install_arqgba(d.path());
    let (_d, mut app) = booted_on_shelf(d);
    fake_picker_faces(&mut app);
    let swap = fake_swap_faces(&mut app);
    let ext = TexId::from_raw(950);
    let bracket = TexId::from_raw(951);
    let caret = TexId::from_raw(952);
    let standby_arm = TexId::from_raw(953);
    let standby_gpsp = TexId::from_raw(954);
    let standby_mgba = TexId::from_raw(955);
    let mut standby = vec![TexId::from_raw(0); Core::EVERY.len()];
    standby[Core::Arqgba.index()] = standby_arm;
    standby[Core::Gpsp.index()] = standby_gpsp;
    standby[Core::Mgba.index()] = standby_mgba;
    app.set_gbc_art_faces(ext, standby, bracket, caret);

    app.apply(Action::GbaDown(Btn::Start));
    app.update(0.5);
    app.apply(Action::GbaDown(Btn::Right)); // gpSP, standby index 0 (lower bay)
    app.apply(Action::GbaDown(Btn::Right)); // arqGBA, standby index 1 (upper bay)
    assert_eq!(app.core_picker(), Some(Core::Arqgba));
    app.apply(Action::GbaDown(Btn::A));
    assert_eq!(app.core_picker_active(), Some(Core::Arqgba));
    assert_eq!(app.core_picker_standby(), vec![Core::Mgba, Core::Gpsp]);

    // Lands ~820 ms after the press: outgoing mGBA fills the upper bay arqGBA vacated;
    // untouched gpSP stays on its lower-bay idle texture instead of being shuffled up.
    app.update(0.82);
    let out = frame(&app);
    let (_, out_on) = swap.pair(Platform::Gbc, Core::Mgba);
    let (_, landed_out, _) = turned_at(&out, out_on).expect("outgoing mGBA lit on companion board");
    assert!((landed_out[0] + landed_out[2] / 2.0 - 500.8).abs() < 1.5, "mGBA center x {:?}", landed_out);
    assert!((landed_out[1] + landed_out[3] / 2.0 - 212.4).abs() < 1.5, "mGBA must land in the upper bay");
    let (bx, by, bw, bh) = slot_ui::gbc_picker::extension_bay_rect(1);
    let (_, gpsp_rect) = tex_at(&out, standby_gpsp).expect("untouched gpSP stays drawn");
    assert!(near(gpsp_rect, [bx.round(), by.round(), bw, bh]), "gpSP must keep the lower bay: {gpsp_rect:?}");
    assert!(turned_at(&out, swap.pair(Platform::Gbc, Core::Arqgba).1).is_some());
    assert!(tex_at(&out, swap.socket).is_some());
}
