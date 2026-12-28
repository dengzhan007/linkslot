use slot_input::RawEvent::{Down, Up};
use slot_input::{
    Action::*, Btn, Btn::*, Gestures, RawEvent, MENU_HOLD_MS, POWER_HOLD_MS, SELECT_CHORD_MS,
    SELECT_TAP_MS, VOLUME_REPEAT_DELAY_MS, VOLUME_REPEAT_MS,
};

#[test]
fn a_select_that_becomes_a_chord_never_reaches_the_game() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(Btn::Up), 120), vec![BrightnessUp]);
    assert!(g.feed(Up(Btn::Up), 160).is_empty());
    assert!(g.feed(Up(Select), 900).is_empty());
    assert!(g.tick(5_000).is_empty());
}

#[test]
fn a_chord_keeps_both_keys_from_the_game() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(R1), 50), vec![SaveState]);
    assert!(
        g.feed(Up(R1), 60).is_empty(),
        "the chord key reached the game"
    );
    assert!(
        g.feed(Up(Select), 70).is_empty(),
        "the chord's SELECT reached the game"
    );
}

#[test]
fn a_select_held_past_the_window_reaches_the_game_then() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert!(g.tick(SELECT_CHORD_MS - 1).is_empty());
    assert_eq!(g.tick(SELECT_CHORD_MS), vec![GbaDown(Select)]);
    assert!(g.tick(SELECT_CHORD_MS + 100).is_empty());
    assert_eq!(g.feed(Up(Select), 2_000), vec![GbaUp(Select)]);
}

#[test]
fn a_game_button_under_select_hands_select_over_first() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(
        g.feed(Down(Start), 100),
        vec![GbaDown(Select), GbaDown(Start)]
    );
    assert_eq!(g.feed(Up(Start), 200), vec![GbaUp(Start)]);
    assert!(
        g.tick(SELECT_CHORD_MS).is_empty(),
        "SELECT was pressed twice"
    );
    assert_eq!(g.feed(Up(Select), 900), vec![GbaUp(Select)]);
}

#[test]
fn a_held_select_keeps_chording_long_past_the_window() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.feed(Down(Btn::Up), 100), vec![BrightnessUp]);
    g.feed(Up(Btn::Up), 150);
    assert_eq!(
        g.feed(Down(Btn::Up), SELECT_CHORD_MS + 500),
        vec![BrightnessUp],
        "the second nudge of the brightness reached the game as a direction"
    );
}

#[test]
fn select_chords_map_to_all_four_axes() {
    for (btn, want) in [
        (Btn::Up, BrightnessUp),
        (Btn::Down, BrightnessDown),
        (Right, BlueLightUp),
        (Left, BlueLightDown),
    ] {
        let mut g = Gestures::new();
        g.feed(RawEvent::Down(Select), 0);
        assert_eq!(g.feed(RawEvent::Down(btn), 10), vec![want]);
    }
}

#[test]
fn a_select_tap_reaches_the_game_on_its_release() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Up(Select), 80), vec![GbaDown(Select)]);
    assert!(g.tick(80 + SELECT_TAP_MS - 1).is_empty());
    assert_eq!(g.tick(80 + SELECT_TAP_MS), vec![GbaUp(Select)]);
    assert!(g.tick(5_000).is_empty());
}

#[test]
fn a_select_press_inside_the_tap_window_hands_back_the_release_it_interrupted() {
    let mut g = Gestures::new();
    let mut log = Vec::new();
    log.extend(g.feed(Down(Select), 0));
    log.extend(g.feed(Up(Select), 20));
    log.extend(g.feed(Down(Select), 20 + SELECT_TAP_MS - 1));
    log.extend(g.feed(Down(Btn::Up), 100));
    log.extend(g.feed(Up(Btn::Up), 140));
    log.extend(g.feed(Up(Select), 200));
    for t in 200..2_000 {
        log.extend(g.tick(t));
    }
    let downs = log.iter().filter(|a| **a == GbaDown(Select)).count();
    let ups = log.iter().filter(|a| **a == GbaUp(Select)).count();
    assert_eq!(
        (downs, ups),
        (1, 1),
        "the core was handed {downs} SELECT press(es) and {ups} release(s): {log:?}"
    );
    assert_eq!(
        log.iter()
            .rfind(|a| matches!(a, GbaDown(Select) | GbaUp(Select))),
        Some(&GbaUp(Select)),
        "the pad was left holding SELECT: {log:?}"
    );
    assert!(
        log.contains(&BrightnessUp),
        "the chord off the second press stopped working: {log:?}"
    );
}

#[test]
fn menu_single_tap_opens_the_quick_menu_on_the_press() {
    let mut g = Gestures::new();
    assert_eq!(
        g.feed(Down(Menu), 0),
        vec![QuickMenu],
        "the menu waited for the release"
    );
    assert_eq!(g.feed(Up(Menu), 100), vec![MenuUp]);
    assert!(g.tick(451).is_empty(), "fired a second time on the timer");
}

#[test]
fn a_menu_hold_ejects_and_its_release_is_silent() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Menu), 0), vec![QuickMenu]);
    assert_eq!(g.tick(MENU_HOLD_MS), vec![Eject]);
    assert!(
        g.feed(Up(Menu), MENU_HOLD_MS + 50).is_empty(),
        "the release of a completed hold cancelled something"
    );
}

#[test]
fn menu_double_tap_is_two_regular_menu_taps() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Menu), 0), vec![QuickMenu]);
    assert_eq!(g.feed(Up(Menu), 100), vec![MenuUp]);
    assert_eq!(g.feed(Down(Menu), 300), vec![QuickMenu]);
    assert_eq!(g.feed(Up(Menu), 350), vec![MenuUp]);
}

#[test]
fn menu_hold_ejects_at_the_hold_time_and_not_before() {
    let mut g = Gestures::new();
    g.feed(Down(Menu), 0);
    assert!(g.tick(MENU_HOLD_MS - 1).is_empty());
    assert_eq!(g.tick(MENU_HOLD_MS), vec![Eject]);
}

#[test]
fn menu_hold_released_early_cancels_and_ejects_nothing() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Menu), 0), vec![QuickMenu]);
    // Released a fifth of a second before the hold: the press is cancelled and
    // the eject timer must not run on afterwards.
    assert_eq!(g.feed(Up(Menu), MENU_HOLD_MS - 200), vec![MenuUp]);
    assert!(g.tick(3000).is_empty(), "a released press still ejected");
}

/// The band between the old 250 ms tap window and the one-second hold used to
/// be dead: the menu only opened on releases shorter than a quarter of a
/// second, and a press that lasted longer than that (but stopped short of the
/// eject hold) produced no action at all. That is the "M is unresponsive"
/// report, so every press up to the hold must reach the menu.
#[test]
fn every_menu_press_short_of_the_hold_is_the_menu() {
    for press in [20, 150, 249, 250, 251, 400, 700, 999] {
        let mut g = Gestures::new();
        assert_eq!(
            g.feed(Down(Menu), 0),
            vec![QuickMenu],
            "a {press} ms press did not open the menu at once"
        );
        assert_eq!(
            g.feed(Up(Menu), press),
            vec![MenuUp],
            "a {press} ms press was dropped"
        );
        assert!(
            g.tick(press + MENU_HOLD_MS).is_empty(),
            "a {press} ms press went on to eject later"
        );
    }
}

#[test]
fn r2_hold_is_momentary() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(R2), 0), vec![FfStart]);
    assert_eq!(g.feed(Up(R2), 900), vec![FfStop]);
}

#[test]
fn r2_double_tap_latches_and_single_press_clears() {
    let mut g = Gestures::new();
    g.feed(Down(R2), 0);
    g.feed(Up(R2), 50);
    g.feed(Down(R2), 100);
    assert!(g.feed(Up(R2), 150).is_empty());
    g.feed(Down(R2), 5000);
    assert_eq!(g.feed(Up(R2), 5050), vec![FfStop]);
}

#[test]
fn power_flushes_on_the_press_and_locks_on_the_release() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Btn::Power), 0), vec![PowerPress]);
    assert_eq!(g.feed(Up(Btn::Power), 80), vec![PowerTap]);
}

#[test]
fn power_held_past_the_threshold_raises_the_menu_and_the_release_does_nothing() {
    let mut g = Gestures::new();
    g.feed(Down(Btn::Power), 0);
    assert!(g.tick(POWER_HOLD_MS - 1).is_empty());
    assert_eq!(g.tick(POWER_HOLD_MS), vec![PowerHold]);
    assert!(g.tick(4000).is_empty(), "the hold fires once, not per tick");
    assert_eq!(g.feed(Up(Btn::Power), 4500), vec![PowerOff]);
}

#[test]
fn a_press_just_short_of_the_threshold_is_a_lock() {
    let mut g = Gestures::new();
    g.feed(Down(Btn::Power), 0);
    assert!(g.tick(POWER_HOLD_MS - 1).is_empty());
    assert_eq!(g.feed(Up(Btn::Power), POWER_HOLD_MS - 1), vec![PowerTap]);
}

#[test]
fn a_press_the_rewind_turned_away_is_not_half_of_a_latch() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(L2), 0), vec![RewindStart]);
    assert!(
        g.feed(Down(R2), 50).is_empty(),
        "the rewind let a fast forward start under it"
    );
    assert!(g.feed(Up(R2), 100).is_empty());
    assert_eq!(g.feed(Up(L2), 150), vec![RewindStop]);
    assert_eq!(g.feed(Down(R2), 200), vec![FfStart]);
    assert!(!g.ff_latched(), "a single press latched fast forward");
    assert_eq!(
        g.feed(Up(R2), 400),
        vec![FfStop],
        "the finger came off R2 and the speed stayed"
    );
}

#[test]
fn rewind_beats_latched_fast_forward() {
    let mut g = Gestures::new();
    g.feed(Down(R2), 0);
    g.feed(Up(R2), 50);
    g.feed(Down(R2), 100);
    g.feed(Up(R2), 150);
    assert_eq!(g.feed(Down(L2), 200), vec![FfStop, RewindStart]);
}

#[test]
fn past_the_window_select_and_the_next_key_are_the_games() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert!(
        g.tick(400).is_empty(),
        "SELECT was handed over inside its window"
    );
    assert_eq!(g.tick(SELECT_CHORD_MS), vec![GbaDown(Select)]);
    assert_eq!(
        g.feed(Down(Btn::Up), SELECT_CHORD_MS + 1),
        vec![GbaDown(Btn::Up)]
    );
}

#[test]
fn a_chord_landing_late_is_still_a_chord() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    g.tick(400);
    assert_eq!(g.feed(Down(R1), 400), vec![SaveState]);
    assert!(
        g.tick(5_000).is_empty(),
        "the tick handed something over behind a late chord"
    );
}

#[test]
fn a_select_tap_too_short_to_be_polled_is_held_on_to() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Up(Select), 20), vec![GbaDown(Select)]);
    assert!(g.tick(20 + SELECT_TAP_MS - 1).is_empty());
    assert_eq!(g.tick(20 + SELECT_TAP_MS), vec![GbaUp(Select)]);
    assert!(
        g.tick(5_000).is_empty(),
        "the release was handed over twice"
    );
}

#[test]
fn a_select_the_game_has_seen_ends_on_its_own_release() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.tick(SELECT_CHORD_MS), vec![GbaDown(Select)]);
    assert_eq!(
        g.feed(Up(Select), SELECT_CHORD_MS + SELECT_TAP_MS),
        vec![GbaUp(Select)]
    );
    assert!(g.tick(5_000).is_empty());
}

#[test]
fn both_volume_keys_together_mute_once() {
    let mut g = Gestures::new();
    g.feed(Down(VolUp), 0);
    let out = g.feed(Down(VolDown), 80);
    assert!(out.contains(&MuteToggle), "the pair did not mute");
    assert!(
        g.tick(400).is_empty(),
        "it kept firing while both were held"
    );
}

#[test]
fn volume_keys_far_apart_are_not_a_chord() {
    let mut g = Gestures::new();
    g.feed(Down(VolUp), 0);
    let out = g.feed(Down(VolDown), 400);
    assert!(!out.contains(&MuteToggle), "two separate presses muted");
}

#[test]
fn the_chord_arrives_behind_the_press_that_completed_it() {
    let mut g = Gestures::new();
    g.feed(Down(VolUp), 0);
    assert_eq!(g.feed(Down(VolDown), 80), vec![VolumeDown, MuteToggle]);
}

#[test]
fn releasing_both_rearms_the_chord() {
    let mut g = Gestures::new();
    g.feed(Down(VolUp), 0);
    g.feed(Down(VolDown), 80);
    g.feed(Up(VolUp), 200);
    g.feed(Up(VolDown), 220);
    g.feed(Down(VolUp), 1_000);
    assert!(g.feed(Down(VolDown), 1_050).contains(&MuteToggle));
}

#[test]
fn a_held_volume_key_repeats() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(VolUp), 0), vec![VolumeUp]);
    assert!(
        g.tick(VOLUME_REPEAT_DELAY_MS - 1).is_empty(),
        "it repeated before the ramp was due"
    );
    assert_eq!(g.tick(VOLUME_REPEAT_DELAY_MS), vec![VolumeUp]);
    assert!(g.tick(VOLUME_REPEAT_DELAY_MS + 1).is_empty());
    assert_eq!(
        g.tick(VOLUME_REPEAT_DELAY_MS + VOLUME_REPEAT_MS),
        vec![VolumeUp]
    );
}

#[test]
fn a_released_volume_key_stops_repeating() {
    let mut g = Gestures::new();
    g.feed(Down(VolDown), 0);
    assert_eq!(g.tick(VOLUME_REPEAT_DELAY_MS), vec![VolumeDown]);
    assert!(g.feed(Up(VolDown), VOLUME_REPEAT_DELAY_MS + 10).is_empty());
    assert!(
        g.tick(VOLUME_REPEAT_DELAY_MS * 4).is_empty(),
        "a key nobody is holding kept ramping"
    );
}

#[test]
fn the_mute_chord_does_not_ramp() {
    let mut g = Gestures::new();
    g.feed(Down(VolUp), 0);
    assert!(g.feed(Down(VolDown), 50).contains(&MuteToggle));
    assert!(
        g.tick(VOLUME_REPEAT_DELAY_MS * 3).is_empty(),
        "the mute chord ramped the volume while it was held"
    );
}

#[test]
fn each_press_starts_its_own_ramp() {
    let mut g = Gestures::new();
    g.feed(Down(VolUp), 0);
    g.tick(VOLUME_REPEAT_DELAY_MS);
    g.feed(Up(VolUp), VOLUME_REPEAT_DELAY_MS + 5);
    assert_eq!(g.feed(Down(VolUp), 5_000), vec![VolumeUp]);
    assert!(
        g.tick(5_000 + VOLUME_REPEAT_DELAY_MS - 1).is_empty(),
        "the new press repeated early"
    );
    assert_eq!(g.tick(5_000 + VOLUME_REPEAT_DELAY_MS), vec![VolumeUp]);
}

#[test]
fn x_without_select_is_still_the_games_x() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(X), 0), vec![GbaDown(Btn::X)]);
    assert_eq!(g.feed(Up(X), 40), vec![GbaUp(Btn::X)]);
}

#[test]
fn select_and_menu_open_the_in_game_menu() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.feed(Down(Menu), 50), vec![GameMenu]);
    assert!(
        g.feed(Up(Menu), 150).is_empty(),
        "the release landed as a second gesture on top of the menu"
    );
    assert!(g.feed(Up(Select), 200).is_empty());
}

#[test]
fn a_chorded_menu_never_arms_the_eject_hold() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.feed(Down(Menu), 50), vec![GameMenu]);
    assert!(
        g.tick(50 + MENU_HOLD_MS + 1).is_empty(),
        "holding the menu open ejected the cart"
    );
}

#[test]
fn a_chord_after_a_recent_menu_tap_is_still_the_menu() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Menu), 0), vec![QuickMenu]);
    assert_eq!(g.feed(Up(Menu), 100), vec![MenuUp]);
    g.feed(Down(Select), 150);
    assert_eq!(
        g.feed(Down(Menu), 200),
        vec![GameMenu],
        "a recent tap turned the chord into the switcher"
    );
}

#[test]
fn menu_under_a_select_the_game_already_has_is_not_the_menu() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.tick(SELECT_CHORD_MS), vec![GbaDown(Select)]);
    assert_eq!(
        g.feed(Down(Menu), 700),
        vec![QuickMenu],
        "a SELECT the game already owns still chorded"
    );
    assert_eq!(g.feed(Up(Menu), 800), vec![MenuUp]);
}

#[test]
fn the_menu_button_still_works_after_a_chord() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Menu), 0), vec![QuickMenu]);
    assert_eq!(g.feed(Up(Menu), 100), vec![MenuUp]);
    g.feed(Down(Select), 150);
    assert_eq!(g.feed(Down(Menu), 200), vec![GameMenu]);
    assert!(g.feed(Up(Menu), 250).is_empty());
    assert!(g.feed(Up(Select), 260).is_empty());
    assert_eq!(
        g.feed(Down(Menu), 400),
        vec![QuickMenu],
        "the chord left the menu button dead"
    );
    assert_eq!(
        g.feed(Up(Menu), 450),
        vec![MenuUp],
        "the chord left the menu button's release dead"
    );
}

#[test]
fn select_and_y_toggles_colour_correction_and_costs_the_game_nothing() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(Y), 10), vec![ColourCorrectionToggle]);
    assert!(g.feed(Up(Y), 40).is_empty());
    assert!(g.feed(Up(Select), 200).is_empty());
}

#[test]
fn y_on_its_own_is_untouched_by_the_colour_chord() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(Y), 0), vec![GbaDown(Y)]);
    assert_eq!(g.feed(Up(Y), 40), vec![GbaUp(Y)]);
}

#[test]
fn select_and_l2_or_r2_steps_the_palette_without_rewinding_or_fast_forwarding() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(R2), 10), vec![PaletteNext]);
    assert!(g.feed(Up(R2), 40).is_empty());
    assert_eq!(g.feed(Down(L2), 60), vec![PalettePrev]);
    assert!(g.feed(Up(L2), 90).is_empty());
    assert!(g.feed(Up(Select), 200).is_empty());
}

#[test]
fn l2_and_r2_on_their_own_still_rewind_and_fast_forward() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(L2), 0), vec![RewindStart]);
    assert_eq!(g.feed(Up(L2), 40), vec![RewindStop]);
    assert!(!g.feed(Down(R2), 60).contains(&PaletteNext));
    assert!(!g.feed(Up(R2), 90).contains(&PaletteNext));
}

#[test]
fn select_and_a_or_b_steps_the_shader_and_costs_the_game_nothing() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(A), 10), vec![ShaderNext]);
    assert!(g.feed(Up(A), 40).is_empty());
    assert_eq!(g.feed(Down(B), 60), vec![ShaderPrev]);
    assert!(g.feed(Up(B), 90).is_empty());
    assert!(g.feed(Up(Select), 200).is_empty());
}

#[test]
fn a_and_b_on_their_own_are_untouched_by_the_shader_chord() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(A), 0), vec![GbaDown(A)]);
    assert_eq!(g.feed(Up(A), 40), vec![GbaUp(A)]);
    assert_eq!(g.feed(Down(B), 60), vec![GbaDown(B)]);
    assert_eq!(g.feed(Up(B), 90), vec![GbaUp(B)]);
}

/// SELECT+X 是出厂截图和弦（`Shortcut::Screenshot` 的默认绑定），
/// 所以 X 在 SELECT 按住时不再落到游戏里。
#[test]
fn select_x_takes_a_screenshot_and_swallows_the_x() {
    let mut g = Gestures::new();
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(X), 10), vec![Screenshot]);
    assert!(
        g.feed(Up(X), 40).is_empty(),
        "the shot chord's X reached the game"
    );
    assert!(g.feed(Up(Select), 60).is_empty());
}

/// 不按 SELECT 时 X 还是普通游戏键。
#[test]
fn x_alone_still_reaches_the_game() {
    let mut g = Gestures::new();
    assert_eq!(g.feed(Down(X), 0), vec![GbaDown(X)]);
    assert_eq!(g.feed(Up(X), 40), vec![GbaUp(X)]);
}

#[test]
fn select_and_volume_keys_adjust_brightness_without_ramping_volume() {
    for (vol, expected) in [(VolUp, BrightnessUp), (VolDown, BrightnessDown)] {
        let mut g = Gestures::new();
        assert!(g.feed(Down(Select), 0).is_empty());
        assert_eq!(g.feed(Down(vol), 100), vec![expected], "{vol:?}");
        // 按住不放时重复的是亮度，不是音量（音量键在 SELECT 组合下已改调亮度）。
        let due = 100 + VOLUME_REPEAT_DELAY_MS;
        assert_eq!(g.tick(due - 1), vec![], "{vol:?} ramped before the delay");
        assert_eq!(
            g.tick(due),
            vec![expected],
            "{vol:?} ramped the volume under SELECT"
        );
        assert!(
            g.feed(Up(vol), due + VOLUME_REPEAT_MS).is_empty(),
            "{vol:?}"
        );
        assert!(
            g.tick(due + VOLUME_REPEAT_MS * 4).is_empty(),
            "{vol:?} kept ramping after release"
        );
        assert!(
            g.feed(Up(Select), due + VOLUME_REPEAT_MS * 5).is_empty(),
            "the mute chord's SELECT reached the game"
        );
    }
}

#[test]
fn a_held_select_and_up_key_repeats_brightness() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.feed(Down(Btn::Up), 50), vec![BrightnessUp]);
    let due = 50 + VOLUME_REPEAT_DELAY_MS;
    assert!(g.tick(due - 1).is_empty(), "it ramped before the delay");
    assert_eq!(g.tick(due), vec![BrightnessUp]);
    assert_eq!(g.tick(due + VOLUME_REPEAT_MS), vec![BrightnessUp]);
    assert!(g.feed(Up(Btn::Up), due + VOLUME_REPEAT_MS + 10).is_empty());
    assert!(
        g.tick(due + VOLUME_REPEAT_MS * 4).is_empty(),
        "a released direction kept ramping the brightness"
    );
}

#[test]
fn a_held_select_and_volume_key_repeats_brightness_not_volume() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.feed(Down(VolUp), 50), vec![BrightnessUp]);
    assert_eq!(g.tick(50 + VOLUME_REPEAT_DELAY_MS), vec![BrightnessUp]);
    assert!(g
        .feed(Up(VolUp), 50 + VOLUME_REPEAT_DELAY_MS + 5)
        .is_empty());
    assert!(g.tick(50 + VOLUME_REPEAT_DELAY_MS * 4).is_empty());

    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    assert_eq!(g.feed(Down(VolDown), 50), vec![BrightnessDown]);
    assert_eq!(g.tick(50 + VOLUME_REPEAT_DELAY_MS), vec![BrightnessDown]);
}

#[test]
fn releasing_select_stops_the_brightness_ramp() {
    let mut g = Gestures::new();
    g.feed(Down(Select), 0);
    g.feed(Down(Btn::Down), 50);
    assert_eq!(g.tick(50 + VOLUME_REPEAT_DELAY_MS), vec![BrightnessDown]);
    assert!(g
        .feed(Up(Select), 50 + VOLUME_REPEAT_DELAY_MS + 10)
        .is_empty());
    assert!(
        g.tick(50 + VOLUME_REPEAT_DELAY_MS * 4).is_empty(),
        "the ramp survived the SELECT release with the key still held"
    );
}

#[test]
fn ons_select_passthrough_hands_select_and_buttons_straight_to_the_core() {
    let mut g = Gestures::new();
    g.set_select_passthrough(true);
    assert_eq!(g.feed(Down(Select), 0), vec![GbaDown(Select)]);
    assert_eq!(g.feed(Down(A), 50), vec![GbaDown(A)]);
    assert_eq!(g.feed(Up(A), 170), vec![GbaUp(A)]);
    assert_eq!(g.feed(Up(Select), 300), vec![GbaUp(Select)]);
    assert!(g.tick(2_000).is_empty(), "passthrough left a timer running");
}

#[test]
fn ons_passthrough_does_not_claim_select_chords() {
    let mut g = Gestures::new();
    g.set_select_passthrough(true);
    assert_eq!(g.feed(Down(Select), 0), vec![GbaDown(Select)]);
    assert_eq!(g.feed(Down(B), 30), vec![GbaDown(B)]);
    assert_eq!(g.feed(Down(R1), 40), vec![GbaDown(R1)]);
    assert_eq!(g.feed(Up(R1), 50), vec![GbaUp(R1)]);
    assert_eq!(g.feed(Up(B), 60), vec![GbaUp(B)]);
    assert_eq!(g.feed(Up(Select), 70), vec![GbaUp(Select)]);

    // Leaving ONS restores the normal SELECT+button shortcut layer.
    g.set_select_passthrough(false);
    assert!(g.feed(Down(Select), 1_000).is_empty());
    assert_eq!(g.feed(Down(R1), 1_050), vec![SaveState]);
    assert!(g.feed(Up(R1), 1_060).is_empty());
    assert!(g.feed(Up(Select), 1_070).is_empty());
}

#[test]
fn leaving_passthrough_releases_a_select_the_core_still_thinks_is_down() {
    let mut g = Gestures::new();
    g.set_select_passthrough(true);
    assert_eq!(g.feed(Down(Select), 0), vec![GbaDown(Select)]);
    g.set_select_passthrough(false);
    assert_eq!(g.tick(100), vec![GbaUp(Select)]);
    assert!(g.tick(200).is_empty());
}

#[test]
fn suppressing_a_remapped_chord_lets_its_button_reach_the_game() {
    let mut g = Gestures::new();
    g.set_factory_shortcut_overrides(&[R1], true, true);
    // Untouched factory shortcuts keep working through the gesture layer.
    assert!(g.feed(Down(Select), 0).is_empty());
    assert_eq!(g.feed(Down(Btn::Up), 50), vec![BrightnessUp]);
    assert!(g.feed(Up(Btn::Up), 60).is_empty());
    assert!(g.feed(Up(Select), 70).is_empty());
    // The suppressed SaveState chord no longer fires; R1 reaches the game.
    assert!(g.feed(Down(Select), 500).is_empty());
    assert_eq!(g.feed(Down(R1), 550), vec![GbaDown(Select), GbaDown(R1)]);
    assert_eq!(g.feed(Up(R1), 560), vec![GbaUp(R1)]);
    assert_eq!(g.feed(Up(Select), 650), vec![GbaUp(Select)]);
    assert!(g.tick(2_000).is_empty());
}

#[test]
fn a_custom_select_chord_does_not_emit_a_late_select_tap() {
    let mut g = Gestures::new();
    g.set_factory_shortcut_overrides(&[R1], true, true);
    assert!(g.feed(Down(Select), 0).is_empty());
    // The session custom layer matched SELECT+L2 for SaveState and tells the
    // gesture layer; neither L2 nor the later SELECT release may reach the game.
    g.note_select_chord();
    assert!(g.feed(Up(Select), 90).is_empty());
    assert!(g.tick(5_000).is_empty());
    // A later plain tap still works normally.
    assert!(g.feed(Down(Select), 6_000).is_empty());
    assert_eq!(g.feed(Up(Select), 6_020), vec![GbaDown(Select)]);
    assert!(g.tick(6_020 + SELECT_TAP_MS - 1).is_empty());
    assert_eq!(g.tick(6_020 + SELECT_TAP_MS), vec![GbaUp(Select)]);
}

#[test]
fn moved_plain_shortcuts_let_l2_and_r2_reach_the_game() {
    let mut g = Gestures::new();
    g.set_factory_shortcut_overrides(&[], false, false);
    assert_eq!(g.feed(Down(L2), 10), vec![GbaDown(L2)]);
    assert_eq!(g.feed(Up(L2), 20), vec![GbaUp(L2)]);
    assert_eq!(g.feed(Down(R2), 30), vec![GbaDown(R2)]);
    assert_eq!(g.feed(Up(R2), 40), vec![GbaUp(R2)]);
    assert!(g.tick(1_000).is_empty());

    // Leaving Rewind / FastForward at their factory plain bindings keeps the
    // native hold behavior.
    g.set_factory_shortcut_overrides(&[], true, true);
    assert_eq!(g.feed(Down(L2), 2_000), vec![RewindStart]);
    assert_eq!(g.feed(Up(L2), 2_020), vec![RewindStop]);
    assert_eq!(g.feed(Down(R2), 2_100), vec![FfStart]);
    assert_eq!(g.feed(Up(R2), 2_120), vec![FfStop]);
}