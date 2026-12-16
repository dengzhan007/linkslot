use slot::core_picker::{
    CorePicker, Exchange, GbaFocus, Outcome, Press, ThreeLayout, CLOSE_MS, EXCHANGE_MS, HOP_MS,
    LIFT_MS, OPEN_MS, SLIDE_MS,
};
use slot_store::Core;
use slot_ui::Millis;

/// GBA 的双插槽：mGBA + gpSP。
fn gba_options() -> Vec<Core> {
    vec![Core::Mgba, Core::Gpsp]
}

fn opened(seat: Core, at: Millis) -> CorePicker {
    let mut p = CorePicker::open(seat, gba_options(), at);
    p.start(at);
    p
}

#[test]
fn it_opens_over_the_open_time_and_then_rests() {
    let p = opened(Core::Mgba, 1000);
    assert_eq!(p.openness(1000), 0.0);
    assert_eq!(p.openness(1000 + OPEN_MS / 4), 0.25);
    assert_eq!(p.openness(1000 + OPEN_MS), 1.0);
    assert_eq!(p.openness(1000 + 10 * OPEN_MS), 1.0);
}

#[test]
fn the_chip_starts_seated_in_the_carts_own_core() {
    let chip = opened(Core::Gpsp, 0).chip(0);
    assert_eq!(chip.seated, Some(Core::Gpsp));
    assert_eq!((chip.across, chip.lift, chip.tip), (1.0, 0.0, 0.0));
}

#[test]
fn right_from_mgba_hops_blank_and_lands_named_in_gpsp() {
    let mut p = opened(Core::Mgba, 0);
    assert_eq!(p.press(Press::Right, 500), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Gpsp);

    let mid = p.chip(500 + HOP_MS / 2);
    assert_eq!(mid.seated, None, "the chip wears a name in flight");
    assert!((mid.across - 0.5).abs() < 0.01, "across {}", mid.across);
    assert!((mid.lift - 1.0).abs() < 0.01, "lift {}", mid.lift);
    assert!(mid.tip > 0.0, "a chip moving right should lean right");

    let landed = p.chip(500 + HOP_MS);
    assert_eq!(landed.seated, Some(Core::Gpsp));
    assert_eq!((landed.across, landed.lift), (1.0, 0.0));
}

#[test]
fn toward_the_socket_it_is_in_is_refused_and_only_shakes() {
    let mut p = opened(Core::Gpsp, 0);
    assert_eq!(p.press(Press::Right, 400), Outcome::Refused);
    assert_eq!(p.seat(), Core::Gpsp);
    assert_ne!(p.chip(400).shake, 0.0, "a refusal with no shake");
    assert_eq!(p.chip(400).seated, Some(Core::Gpsp));
    assert_eq!(p.chip(700).shake, 0.0, "the shake outlived its 300 ms");
}

#[test]
fn back_mid_hop_turns_the_chip_round_from_where_it_is() {
    let mut p = opened(Core::Mgba, 0);
    p.press(Press::Right, 400);
    let at = 400 + HOP_MS / 4;
    let before = p.chip(at).across;
    assert_eq!(p.press(Press::Left, at), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Mgba);
    assert!(
        (p.chip(at).across - before).abs() < 0.02,
        "the chip jumped from {before} to {} as it turned",
        p.chip(at).across
    );
    assert_eq!(p.chip(at + HOP_MS).seated, Some(Core::Mgba));
}

#[test]
fn onward_mid_hop_does_nothing_and_is_not_a_refusal() {
    let mut p = opened(Core::Mgba, 0);
    p.press(Press::Right, 400);
    assert_eq!(p.press(Press::Right, 450), Outcome::Nothing);
    assert_eq!(p.chip(450).shake, 0.0);
    assert_eq!(p.seat(), Core::Gpsp);
}

#[test]
fn keep_writes_where_the_chip_is_heading_and_closes() {
    let mut p = opened(Core::Mgba, 0);
    p.press(Press::Right, 400);
    assert_eq!(p.press(Press::Keep, 450), Outcome::Write(Core::Gpsp));
    assert!(p.closing());
    assert!(!p.finished(450));
    assert!(p.finished(450 + CLOSE_MS));
}

#[test]
fn back_closes_without_a_write() {
    let mut p = opened(Core::Mgba, 0);
    assert_eq!(p.press(Press::Back, 400), Outcome::Nothing);
    assert!(p.closing());
    assert!(p.finished(400 + CLOSE_MS));
}

#[test]
fn a_close_during_the_lift_reverses_from_where_the_lid_had_got_to() {
    let mut p = opened(Core::Mgba, 0);
    let at = OPEN_MS / 2;
    let open = p.openness(at);
    p.press(Press::Back, at);
    assert!(
        (p.openness(at) - open).abs() < 1e-6,
        "the lid snapped as the close began"
    );
    assert!(
        p.finished(at + CLOSE_MS),
        "a partial close outlasted a whole one"
    );
}

#[test]
fn a_hop_started_soon_after_a_refusal_does_not_carry_its_shake() {
    let mut p = opened(Core::Gpsp, 0);
    assert_eq!(p.press(Press::Right, 0), Outcome::Refused);
    assert_eq!(p.press(Press::Left, 100), Outcome::Nothing);
    assert_eq!(p.chip(100).shake, 0.0, "the refusal rode along on the hop");
    assert_eq!(p.chip(150).shake, 0.0, "the refusal rode along on the hop");
}

// ── v4 GBA model: one running core in U1 + independent expansion-board standbys ──

fn gba_three() -> Vec<Core> {
    vec![Core::Mgba, Core::Gpsp, Core::Armgba]
}

fn opened_gba(active: Core, options: Vec<Core>, at: Millis) -> CorePicker {
    let mut picker = CorePicker::open_gba(active, options, at);
    picker.start(at);
    picker
}

#[test]
fn gba_opens_on_the_persisted_active_core_and_parks_the_rest_in_installed_order() {
    let p = opened_gba(Core::Gpsp, gba_three(), 0);
    assert!(p.is_gba());
    assert_eq!(p.active(), Core::Gpsp, "U1 must not be hard-wired to mGBA");
    assert_eq!(p.seat(), Core::Gpsp);
    assert_eq!(p.standby(), &[Core::Mgba, Core::Armgba]);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
    assert!(!p.is_three(), "the old three-slot hot-swap layout is gone");

    let two = opened_gba(Core::Gpsp, gba_options(), 0);
    assert_eq!(two.active(), Core::Gpsp);
    assert_eq!(two.standby(), &[Core::Mgba], "outgoing mGBA is now a numbered standby chip, not a fixed tray");
}

#[test]
fn gba_arrows_only_move_focus_and_wrap_around_u1_and_both_standbys() {
    let mut p = opened_gba(Core::Mgba, gba_three(), 0);
    let at = 500;
    assert_eq!(p.press(Press::Right, at), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Standby(0)));
    assert_eq!(p.seat(), Core::Gpsp, "the focused chip is the tentative choice");
    assert_eq!(p.active(), Core::Mgba, "merely looking at gpSP does not stop mGBA");

    assert_eq!(p.press(Press::Right, at + 1), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Standby(1)));
    assert_eq!(p.seat(), Core::Armgba);
    assert_eq!(p.active(), Core::Mgba);

    assert_eq!(p.press(Press::Right, at + 2), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main), "right from the last bay returns to U1");
    assert_eq!(p.seat(), Core::Mgba);

    assert_eq!(p.press(Press::Left, at + 3), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Standby(1)), "left from U1 wraps to the bottom standby");
    assert_eq!(p.seat(), Core::Armgba);
    assert_eq!(p.active(), Core::Mgba);
    assert_eq!(p.chip(at + 3).shake, 0.0, "cyclic focus never refuses at an edge");
    assert!(!p.closing());
}

#[test]
fn gba_with_only_mgba_never_offers_a_standby_or_a_hop() {
    let mut p = opened_gba(Core::Mgba, vec![Core::Mgba], 0);
    assert_eq!(p.active(), Core::Mgba);
    assert!(p.standby().is_empty());
    for press in [Press::Left, Press::Right] {
        assert_eq!(p.press(press, 500), Outcome::Nothing);
        assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
        assert_eq!(p.chip(500).shake, 0.0);
    }
    assert_eq!(p.press(Press::Back, 500), Outcome::Nothing);
    assert!(p.closing());
}

#[test]
fn gba_keep_on_u1_confirms_the_current_core_without_changing_the_standby_order() {
    let mut p = opened_gba(Core::Mgba, gba_three(), 0);
    assert_eq!(p.press(Press::Keep, 500), Outcome::Write(Core::Mgba));
    assert!(p.closing());
    assert!(p.finished(500 + CLOSE_MS));
    assert_eq!(p.active(), Core::Mgba);
    assert_eq!(p.standby(), &[Core::Gpsp, Core::Armgba]);
}

#[test]
fn gba_keep_on_each_standby_promotes_it_and_returns_the_outgoing_core_to_a_stable_board_order() {
    // Confirming the first standby reproduces the approved "gpSP active; mGBA, armGBA standby" state.
    let mut p = opened_gba(Core::Mgba, gba_three(), 0);
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.press(Press::Keep, 200), Outcome::Write(Core::Gpsp));
    assert_eq!(p.active(), Core::Gpsp);
    assert_eq!(p.seat(), Core::Gpsp);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
    assert_eq!(p.standby(), &[Core::Mgba, Core::Armgba]);
    assert!(p.closing());
    assert_eq!(
        p.exchange(),
        Some(Exchange {
            started: 200,
            from: Core::Mgba,
            to: Core::Gpsp,
            bay: 0,
        })
    );
    // The 900 ms dual-chip exchange still owns the page; the existing 320 ms close follows it.
    assert!(!p.finished(200 + EXCHANGE_MS));
    assert_eq!(p.openness(200 + EXCHANGE_MS - 1), 1.0);
    assert!(p.finished(200 + EXCHANGE_MS + CLOSE_MS));

    // Confirming the second standby is the same single-seat model, not the old tray hot-swap.
    let mut p = opened_gba(Core::Mgba, gba_three(), 1000);
    p.press(Press::Right, 1001);
    p.press(Press::Right, 1002);
    assert_eq!(p.seat(), Core::Armgba);
    assert_eq!(p.press(Press::Keep, 1003), Outcome::Write(Core::Armgba));
    assert_eq!(p.active(), Core::Armgba);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
    assert_eq!(p.standby(), &[Core::Mgba, Core::Gpsp]);
    assert!(p.closing());
    assert_eq!(
        p.exchange(),
        Some(Exchange {
            started: 1003,
            from: Core::Mgba,
            to: Core::Armgba,
            bay: 1,
        })
    );
}

#[test]
fn gba_exchange_locks_input_until_the_animation_and_close_both_finish() {
    let mut p = opened_gba(Core::Mgba, gba_three(), 0);
    p.press(Press::Right, 100);
    assert_eq!(p.press(Press::Keep, 200), Outcome::Write(Core::Gpsp));
    for at in [201, 500, 200 + EXCHANGE_MS - 1] {
        assert_eq!(p.press(Press::Left, at), Outcome::Nothing);
        assert_eq!(p.press(Press::Right, at), Outcome::Nothing);
        assert_eq!(p.press(Press::Keep, at), Outcome::Nothing);
        assert_eq!(p.press(Press::Back, at), Outcome::Nothing);
        assert_eq!(p.active(), Core::Gpsp, "the confirmed core never flips back mid-swap");
        assert_eq!(p.exchange().map(|e| e.started), Some(200));
    }
    assert!(!p.finished(200 + EXCHANGE_MS + CLOSE_MS - 1));
    assert!(p.finished(200 + EXCHANGE_MS + CLOSE_MS));
}

#[test]
fn confirming_the_core_already_in_u1_skips_the_exchange() {
    let mut p = opened_gba(Core::Mgba, gba_three(), 0);
    assert_eq!(p.press(Press::Keep, 100), Outcome::Write(Core::Mgba));
    assert_eq!(p.exchange(), None);
    assert!(p.finished(100 + CLOSE_MS));
}

#[test]
fn sfc_single_main_can_opt_into_the_same_900ms_exchange() {
    let mut p = CorePicker::open_single_main_animated(Core::Snes9x, vec![Core::Snes9x, Core::Snes], 0);
    p.start(0);
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.press(Press::Keep, 200), Outcome::Write(Core::Snes));
    assert_eq!(
        p.exchange(),
        Some(Exchange {
            started: 200,
            from: Core::Snes9x,
            to: Core::Snes,
            bay: 0,
        })
    );
    assert!(!p.finished(200 + EXCHANGE_MS));
    assert!(p.finished(200 + EXCHANGE_MS + CLOSE_MS));
}

#[test]
fn fc_keeps_the_immediate_swap_without_exchange_state() {
    let mut p = CorePicker::open_single_main(Core::Nes, vec![Core::Nes, Core::Nestopia], 0);
    p.start(0);
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.press(Press::Keep, 140), Outcome::Write(Core::Nestopia));
    assert_eq!(p.exchange(), None);
    assert!(p.finished(140 + CLOSE_MS), "FC keeps the original immediate close");
}

#[test]
fn gba_back_cancels_even_with_focus_on_a_standby_or_before_the_board_is_ready() {
    let mut p = opened_gba(Core::Mgba, gba_three(), 0);
    p.press(Press::Right, 100);
    assert_eq!(p.press(Press::Back, 200), Outcome::Nothing);
    assert!(p.closing());
    assert_eq!(p.active(), Core::Mgba, "back must not promote the highlighted standby");
    assert!(p.finished(200 + CLOSE_MS));

    let mut waiting = CorePicker::open_gba(Core::Mgba, gba_three(), 0);
    assert!(waiting.waiting());
    assert_eq!(waiting.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(waiting.seat(), Core::Mgba);
    assert_eq!(waiting.press(Press::Back, 200), Outcome::Nothing);
    assert!(waiting.closing());
    assert!(waiting.finished(200 + CLOSE_MS), "B during the face wait closes at once");
}

#[test]
fn gba_keep_before_the_board_is_ready_confirms_the_already_running_core() {
    let mut waiting = CorePicker::open_gba(Core::Gpsp, gba_options(), 0);
    assert!(waiting.waiting());
    assert_eq!(waiting.press(Press::Left, 100), Outcome::Nothing);
    assert_eq!(waiting.seat(), Core::Gpsp, "arrows stay ignored until faces are ready");
    assert_eq!(waiting.press(Press::Keep, 200), Outcome::Write(Core::Gpsp));
    assert!(waiting.closing());
    assert!(waiting.finished(200 + CLOSE_MS));
}

// ── SFC: same single-main + independent expansion-board model, two real cores ──

fn opened_sfc(active: Core, options: Vec<Core>, at: Millis) -> CorePicker {
    let mut picker = CorePicker::open_single_main(active, options, at);
    picker.start(at);
    picker
}

#[test]
fn sfc_opens_on_persisted_core_and_other_installed_core_waits_on_expansion_board() {
    let options = vec![Core::Snes9x, Core::Snes]; // snes9x bundled default, supafaust optional
    let default = opened_sfc(Core::Snes9x, options.clone(), 0);
    assert!(default.is_single_main());
    assert_eq!(default.active(), Core::Snes9x);
    assert_eq!(default.seat(), Core::Snes9x);
    assert_eq!(default.standby(), &[Core::Snes], "supafaust waits on the independent board");
    assert_eq!(default.gba_focus(), Some(GbaFocus::Main));
    assert!(!default.is_three());

    let remembered = opened_sfc(Core::Snes, options, 0);
    assert_eq!(remembered.active(), Core::Snes, "supafaust remains resident when confirmed last time");
    assert_eq!(remembered.seat(), Core::Snes);
    assert_eq!(remembered.standby(), &[Core::Snes9x], "outgoing snes9x returns to the expansion board");
}

#[test]
fn sfc_arrows_only_move_focus_and_a_promotes_the_standby_core() {
    let mut p = opened_sfc(Core::Snes9x, vec![Core::Snes9x, Core::Snes], 0);
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Standby(0)));
    assert_eq!(p.seat(), Core::Snes, "supafaust is only highlighted");
    assert_eq!(p.active(), Core::Snes9x, "snes9x keeps running while browsing");
    assert_eq!(p.press(Press::Right, 101), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main), "only two choices: focus wraps to U1");
    assert_eq!(p.seat(), Core::Snes9x);
    assert_eq!(p.press(Press::Left, 102), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Standby(0)), "left from U1 wraps to the one standby");

    assert_eq!(p.press(Press::Back, 110), Outcome::Nothing);
    assert_eq!(p.active(), Core::Snes9x, "B never promotes the highlighted standby");
    assert!(p.closing());

    let mut q = opened_sfc(Core::Snes9x, vec![Core::Snes9x, Core::Snes], 1000);
    assert_eq!(q.press(Press::Right, 1100), Outcome::Nothing);
    assert_eq!(q.press(Press::Keep, 1200), Outcome::Write(Core::Snes));
    assert_eq!(q.active(), Core::Snes, "confirmed supafaust is now resident in U1");
    assert_eq!(q.seat(), Core::Snes);
    assert_eq!(q.gba_focus(), Some(GbaFocus::Main));
    assert_eq!(q.standby(), &[Core::Snes9x], "snes9x becomes the standby module");
    assert!(q.closing());
    assert!(q.finished(1200 + CLOSE_MS));
}

#[test]
fn sfc_with_only_bundled_snes9x_is_single_core_with_no_expansion_board() {
    let mut p = opened_sfc(Core::Snes9x, vec![Core::Snes9x], 0);
    assert!(p.is_single_main());
    assert_eq!(p.active(), Core::Snes9x);
    assert!(p.standby().is_empty(), "only bundled snes9x: hide the expansion board");
    for press in [Press::Left, Press::Right] {
        assert_eq!(p.press(press, 500), Outcome::Nothing);
        assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
        assert_eq!(p.chip(500).shake, 0.0);
    }
    // A single-core board is information only: A closes it without rewriting anything.
    assert_eq!(p.press(Press::Keep, 510), Outcome::Nothing);
    assert_eq!(p.active(), Core::Snes9x);
    assert!(p.closing());
}

#[test]
fn fc_uses_one_active_dip_with_only_the_optional_nestopia_on_its_expansion_board() {
    let mut default = CorePicker::open_single_main(Core::Nes, vec![Core::Nes, Core::Nestopia], 0);
    default.start(0);
    assert!(default.is_single_main());
    assert_eq!(default.active(), Core::Nes, "fceumm is resident in the right large DIP");
    assert_eq!(default.standby(), &[Core::Nestopia], "Nestopia waits on the independent FC companion");
    assert_eq!(default.gba_focus(), Some(GbaFocus::Main));

    // Browsing only highlights the standby; it never changes which core runs.
    assert_eq!(default.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(default.gba_focus(), Some(GbaFocus::Standby(0)));
    assert_eq!(default.active(), Core::Nes);
    assert_eq!(default.press(Press::Back, 120), Outcome::Nothing);
    assert_eq!(default.active(), Core::Nes);

    // A promotes the highlighted core into the one main DIP and returns fceumm to standby.
    let mut remembered = CorePicker::open_single_main(Core::Nes, vec![Core::Nes, Core::Nestopia], 0);
    remembered.start(0);
    assert_eq!(remembered.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(remembered.press(Press::Keep, 140), Outcome::Write(Core::Nestopia));
    assert_eq!(remembered.active(), Core::Nestopia);
    assert_eq!(remembered.standby(), &[Core::Nes]);
    assert_eq!(remembered.gba_focus(), Some(GbaFocus::Main));

    // Only fceumm installed: no standby and therefore no expansion board on screen.
    let single = CorePicker::open_single_main(Core::Nes, vec![Core::Nes], 0);
    assert!(single.standby().is_empty());
    assert_eq!(single.active(), Core::Nes);
}

#[test]
fn presses_during_the_close_do_nothing() {
    let mut p = opened(Core::Mgba, 0);
    p.press(Press::Back, 400);
    assert_eq!(p.press(Press::Right, 420), Outcome::Nothing);
    assert_eq!(p.press(Press::Keep, 430), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Mgba);
}

#[test]
fn the_open_is_a_slide_then_a_lift_and_the_board_agrees() {
    assert_eq!(OPEN_MS, SLIDE_MS + LIFT_MS);
    assert!((slot_ui::SLIDE_SHARE - SLIDE_MS as f32 / OPEN_MS as f32).abs() < 1e-6);
}

#[test]
fn a_picker_waits_until_it_is_started() {
    let mut p = CorePicker::open(Core::Mgba, gba_options(), 100);
    assert!(p.waiting());
    assert_eq!(p.openness(5_000), 0.0);
    assert_eq!(p.waited(350), 250);
    p.start(400);
    assert!(!p.waiting());
    assert_eq!(p.openness(400), 0.0);
    assert_eq!(p.openness(400 + OPEN_MS), 1.0);
}

#[test]
fn a_second_start_keeps_the_first() {
    let mut p = CorePicker::open(Core::Mgba, gba_options(), 0);
    p.start(300);
    p.start(500);
    assert_eq!(p.openness(300 + OPEN_MS), 1.0);
}

#[test]
fn backing_out_while_waiting_finishes_at_once() {
    let mut p = CorePicker::open(Core::Mgba, gba_options(), 0);
    p.press(Press::Back, 50);
    assert!(p.finished(50));
}

#[test]
fn a_close_from_rest_takes_the_close_time() {
    let mut p = opened(Core::Mgba, 0);
    p.press(Press::Back, OPEN_MS);
    assert_eq!(p.openness(OPEN_MS + CLOSE_MS / 4), 0.75);
    assert!(p.finished(OPEN_MS + CLOSE_MS));
}

#[test]
fn the_arrows_do_nothing_while_the_picker_waits() {
    let mut p = CorePicker::open(Core::Mgba, gba_options(), 0);
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Mgba, "a hop started while the cart waited");
    let chip = p.chip(100);
    assert_eq!((chip.seated, chip.shake), (Some(Core::Mgba), 0.0));
    assert_eq!(
        p.press(Press::Left, 120),
        Outcome::Nothing,
        "toward its own socket while the cart waited was refused"
    );
    assert_eq!(p.chip(120).shake, 0.0);

    p.start(200);
    assert_eq!(p.press(Press::Right, 300), Outcome::Nothing);
    assert_eq!(
        p.seat(),
        Core::Gpsp,
        "the arrow did nothing once the cart had opened"
    );
    assert_eq!(
        p.chip(300 + HOP_MS / 2).seated,
        None,
        "no hop once the cart had opened"
    );
}

#[test]
fn a_single_core_picker_stays_on_its_one_socket() {
    let mut p = CorePicker::open(Core::Mgba, vec![Core::Mgba], 0);
    p.start(0);
    assert_eq!(p.press(Press::Left, 100), Outcome::Nothing);
    assert_eq!(p.press(Press::Right, 120), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Mgba);
    let chip = p.chip(140);
    assert_eq!(chip.seated, Some(Core::Mgba));
    assert_eq!((chip.across, chip.shake), (0.5, 0.0));

    assert_eq!(p.press(Press::Keep, 200), Outcome::Nothing);
    assert!(p.closing());
}

#[test]
fn a_single_core_picker_can_close_without_writing() {
    let mut p = CorePicker::open(Core::Nes, vec![Core::Nes], 0);
    p.start(0);
    assert_eq!(p.press(Press::Back, 100), Outcome::Nothing);
    assert!(p.closing());
}

#[test]
fn a_sfc_board_can_hold_snes9x_and_the_optional_supafaust() {
    let mut p = CorePicker::open(Core::Snes9x, vec![Core::Snes9x, Core::Snes], 0);
    p.start(0);
    assert_eq!(p.chip(0).across, 0.0, "snes9x starts in the first socket");
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Snes);
    let landed = p.chip(100 + HOP_MS);
    assert_eq!(landed.seated, Some(Core::Snes));
    assert_eq!(landed.across, 1.0, "supafaust sits in the second socket");
    assert_eq!(p.press(Press::Keep, 400), Outcome::Write(Core::Snes));
}

#[test]
fn a_sfc_board_with_only_snes9x_is_an_single_information_board() {
    let p = CorePicker::open(Core::Snes9x, vec![Core::Snes9x], 0);
    assert!(p.is_single());
    let chip = p.chip(0);
    assert_eq!((chip.seated, chip.across), (Some(Core::Snes9x), 0.5));
}

#[test]
fn an_fc_board_can_hold_fceumm_and_the_optional_nestopia() {
    let mut p = CorePicker::open(Core::Nes, vec![Core::Nes, Core::Nestopia], 0);
    p.start(0);
    assert_eq!(p.chip(0).across, 0.0, "fceumm starts in the first socket");
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.seat(), Core::Nestopia);
    let landed = p.chip(100 + HOP_MS);
    assert_eq!(landed.seated, Some(Core::Nestopia));
    assert_eq!(landed.across, 1.0, "nestopia sits in the second socket");
    assert_eq!(p.press(Press::Keep, 400), Outcome::Write(Core::Nestopia));
}

#[test]
fn an_fc_board_with_only_fceumm_is_a_single_information_board() {
    let p = CorePicker::open(Core::Nes, vec![Core::Nes], 0);
    assert!(p.is_single());
    let chip = p.chip(0);
    assert_eq!((chip.seated, chip.across), (Some(Core::Nes), 0.5));
}

fn three(seat: Core, alt: Option<Core>) -> CorePicker {
    let mut p = CorePicker::open_three(
        seat,
        vec![Core::Mgba, Core::Gpsp, Core::Armgba],
        alt,
        0,
    );
    p.start(0);
    p
}

#[test]
fn a_third_gba_core_is_highlighted_in_the_tray_and_swaps_with_slot_two() {
    let mut p = three(Core::Mgba, Some(Core::Gpsp));
    assert!(!p.is_single());
    assert_eq!(
        p.layout(),
        Some(ThreeLayout {
            slot1: Core::Mgba,
            slot2: Core::Gpsp,
            tray: Core::Armgba,
        })
    );
    assert_eq!((p.selected_pos(), p.seat(), p.active()), (0, Core::Mgba, Core::Mgba));

    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!((p.selected_pos(), p.seat()), (1, Core::Gpsp));
    assert_eq!(p.active(), Core::Mgba, "the highlight does not run the core");
    assert_eq!(p.press(Press::Right, 200), Outcome::Nothing);
    assert_eq!((p.selected_pos(), p.seat()), (2, Core::Armgba));
    assert_eq!(p.active(), Core::Mgba);

    let at = 300;
    assert_eq!(p.press(Press::Keep, at), Outcome::Write(Core::Armgba));
    assert_eq!(
        p.layout(),
        Some(ThreeLayout {
            slot1: Core::Mgba,
            slot2: Core::Armgba,
            tray: Core::Gpsp,
        })
    );
    assert_eq!((p.selected_pos(), p.active()), (1, Core::Armgba));
    assert_eq!(p.swap_progress(at), Some(0.0));
    assert_eq!(p.swap_progress(at + HOP_MS / 2).map(|q| q > 0.0), Some(true));
    assert_eq!(p.swap_progress(at + HOP_MS), None);
    assert!(!p.finished(at + HOP_MS), "the page is still showing the swap");
    assert!(p.finished(at + HOP_MS + CLOSE_MS));
}

#[test]
fn opening_on_the_hot_core_keeps_mgba_in_slot_one() {
    let p = three(Core::Armgba, None);
    assert_eq!(
        p.layout(),
        Some(ThreeLayout {
            slot1: Core::Mgba,
            slot2: Core::Armgba,
            tray: Core::Gpsp,
        })
    );
    assert_eq!((p.selected_pos(), p.seat(), p.active()), (1, Core::Armgba, Core::Armgba));
}

#[test]
fn the_remembered_alternative_is_used_when_the_default_core_is_selected() {
    let p = three(Core::Mgba, Some(Core::Armgba));
    assert_eq!(
        p.layout(),
        Some(ThreeLayout {
            slot1: Core::Mgba,
            slot2: Core::Armgba,
            tray: Core::Gpsp,
        })
    );
    assert_eq!((p.selected_pos(), p.seat()), (0, Core::Mgba));

    let fallback = three(Core::Mgba, None);
    assert_eq!(
        fallback.layout().map(|layout| layout.slot2),
        Some(Core::Gpsp),
        "no remembered alternative should fall back to gpSP"
    );
}

#[test]
fn a_three_core_picker_refuses_the_edges_and_back_does_not_write() {
    let mut p = three(Core::Mgba, Some(Core::Gpsp));
    assert_eq!(p.press(Press::Left, 100), Outcome::Refused);
    assert_ne!(p.chip(100).shake, 0.0);
    assert_eq!(p.press(Press::Right, 200), Outcome::Nothing);
    assert_eq!(p.press(Press::Right, 300), Outcome::Nothing);
    assert_eq!(p.press(Press::Right, 400), Outcome::Refused);
    assert_eq!(p.press(Press::Back, 500), Outcome::Nothing);
    assert!(p.finished(500 + CLOSE_MS));
}

#[test]
fn selecting_a_chip_in_a_socket_writes_it_without_a_swap() {
    let mut p = three(Core::Mgba, Some(Core::Gpsp));
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.press(Press::Keep, 200), Outcome::Write(Core::Gpsp));
    assert_eq!(p.active(), Core::Gpsp);
    assert_eq!(p.swap_progress(200), None, "a socket chip does not swap");
    assert!(p.finished(200 + CLOSE_MS));
}

#[test]
fn the_spare_strip_arrives_after_the_board_and_leaves_first() {
    let mut p = three(Core::Mgba, Some(Core::Gpsp));
    assert_eq!(p.tray_reveal(0), 0.0, "the strip is visible at t=0");
    let mid = p.tray_reveal(OPEN_MS / 2);
    assert!(mid < 0.35, "the strip arrives too early: {mid}");
    assert_eq!(p.tray_reveal(OPEN_MS), 1.0);

    // Closing: the strip is gone before the board has dropped.
    let at = OPEN_MS + 100;
    assert_eq!(p.press(Press::Back, at), Outcome::Nothing);
    let closing = p.tray_reveal(at + CLOSE_MS / 2);
    assert!(closing < 0.5, "the strip waits for the board: {closing}");
    assert_eq!(p.tray_reveal(at + CLOSE_MS), 0.0);
}

#[test]
fn a_two_core_picker_has_no_spare_strip() {
    let p = opened(Core::Mgba, 0);
    assert_eq!(p.tray_reveal(0), 1.0);
}

// MD reuses the same single-main-core model; only GPGX is registered today.

#[test]
fn md_current_single_core_is_information_only_and_keeps_gpgx_in_u1() {
    let mut p = CorePicker::open_single_main(Core::Gpgx, vec![Core::Gpgx], 0);
    p.start(0);
    assert!(p.is_single_main());
    assert!(p.is_gba(), "shared single-main state, not the legacy two-slot vector model");
    assert!(p.is_single());
    assert_eq!(p.active(), Core::Gpgx);
    assert_eq!(p.seat(), Core::Gpgx);
    assert_eq!(p.standby(), &[] as &[Core], "no expansion board until a second MD core exists");
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
    assert_eq!(p.tray_reveal(0), 1.0);
    assert_eq!(p.press(Press::Right, 100), Outcome::Nothing);
    assert_eq!(p.press(Press::Keep, 120), Outcome::Nothing, "single core only closes, never rewrites");
    assert!(p.finished(120 + CLOSE_MS));
    let mut back = CorePicker::open_single_main(Core::Gpgx, vec![Core::Gpgx], 0);
    back.start(0);
    assert_eq!(back.press(Press::Back, 120), Outcome::Nothing);
    assert!(back.finished(120 + CLOSE_MS));
}

#[test]
fn md_future_two_core_options_use_standby_focus_and_persist_confirmed_core() {
    // The second entry is only a synthetic option to exercise the shared state machine;
    // Core::options_for(Md) stays [Gpgx] until a real second MD core is registered.
    let mut p = CorePicker::open_single_main(Core::Gpgx, vec![Core::Gpgx, Core::Gpsp], 0);
    p.start(0);
    assert!(!p.is_single());
    assert_eq!(p.standby(), &[Core::Gpsp]);
    assert!(p.tray_reveal(OPEN_MS) > 0.0);
    assert_eq!(p.press(Press::Right, 200), Outcome::Nothing);
    assert_eq!(p.gba_focus(), Some(GbaFocus::Standby(0)));
    assert_eq!(p.seat(), Core::Gpsp, "highlight follows focus");
    assert_eq!(p.active(), Core::Gpgx, "running core stays in U1 until A confirms");
    assert_eq!(p.press(Press::Keep, 240), Outcome::Write(Core::Gpsp));
    assert_eq!(p.active(), Core::Gpsp);
    assert_eq!(p.standby(), &[Core::Gpgx], "outgoing core returns to the independent board");
    assert_eq!(p.gba_focus(), Some(GbaFocus::Main));
}
