//! `linkSlot/Config/last-run.txt` is the "was it playing when it died?" marker.

mod common;

use common::{app_booting_at, tmp_root_with_carts, CLOCK_IS_SET};
use slot::linkcfg;
use slot::app::Phase;
use slot_store::{read_slot_state, write_slot_state, Platform, SlotState};

const MARKER: &str = linkcfg::LAST_RUN_REL;
const PLAYING_LINKED: &str = "cart=Emerald\nlinked=1\n";

fn seated(cart: &str) -> SlotState {
    SlotState {
        cart: Some(cart.into()),
        cart_platform: Some(Platform::Gba),
        clock_set: true,
        utc_offset_min: 0,
        ..Default::default()
    }
}

#[test]
fn a_marker_left_by_a_crashed_run_is_reported_and_cleared() {
    let d = tmp_root_with_carts(&["Emerald"]);
    linkcfg::write_last_run(d.path(), PLAYING_LINKED);
    let (app, _) = app_booting_at(d.path(), CLOCK_IS_SET);

    let note = app.previous_run_note().expect("the stale marker was ignored");
    assert!(note.contains("cart=Emerald"), "{note}");
    assert!(note.contains("linked=1"), "{note}");

    let log = std::fs::read_to_string(d.path().join("linkSlot/Logs/linkSlot.log"))
        .expect("the boot did not write the link log");
    assert!(
        log.contains("previous run ended unexpectedly (cart=Emerald, linked=1)"),
        "{log}"
    );
    assert!(
        !d.path().join(MARKER).exists(),
        "the stale marker survived the boot"
    );
}

#[test]
fn a_clean_boot_has_nothing_to_report() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let (app, _) = app_booting_at(d.path(), CLOCK_IS_SET);
    assert_eq!(app.previous_run_note(), None);
    assert!(!d.path().join(MARKER).exists());
}

#[test]
fn a_clean_restart_removes_the_marker() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut app = slot::app::App::boot(d.path());
    linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");
    app.restart();
    assert!(!d.path().join(MARKER).exists(), "restart kept the marker");
}

#[test]
fn a_clean_power_off_removes_the_marker() {
    let d = tmp_root_with_carts(&["Emerald"]);
    let mut app = slot::app::App::boot(d.path());
    linkcfg::write_last_run(d.path(), PLAYING_LINKED);
    app.poweroff();
    assert!(!d.path().join(MARKER).exists(), "power-off kept the marker");
}

#[test]
fn the_marker_helpers_round_trip_and_treat_blank_as_absent() {
    let d = tmp_root_with_carts(&["Emerald"]);
    assert_eq!(linkcfg::read_last_run(d.path()), None);
    linkcfg::write_last_run(d.path(), "linked=1\n");
    assert_eq!(linkcfg::read_last_run(d.path()).as_deref(), Some("linked=1"));
    linkcfg::write_last_run(d.path(), "  \n");
    assert_eq!(linkcfg::read_last_run(d.path()), None);
    linkcfg::clear_last_run(d.path());
    assert_eq!(linkcfg::read_last_run(d.path()), None);
}

#[test]
fn boot_fail_counter_round_trips_and_bad_text_reads_as_zero() {
    let d = tmp_root_with_carts(&["Emerald"]);
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
    linkcfg::write_boot_fail_count(d.path(), 2);
    assert_eq!(linkcfg::boot_fail_count(d.path()), 2);
    std::fs::write(d.path().join(linkcfg::BOOT_FAIL_REL), "not a number\n").unwrap();
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
    linkcfg::clear_boot_fail_count(d.path());
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
}

#[test]
fn one_unexpected_exit_still_auto_resumes_and_counts_the_attempt() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(d.path(), &seated("Emerald")).unwrap();
    linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");

    let app = slot::app::App::boot(d.path());

    assert!(
        matches!(app.phase(), Phase::Inserting { cart, .. } if cart == "Emerald"),
        "a single unclean exit must still be auto-resumed: {:?}",
        app.phase()
    );
    assert_eq!(linkcfg::boot_fail_count(d.path()), 1);
    assert_eq!(linkcfg::read_last_run(d.path()), None);
}

#[test]
fn repeated_crashes_return_to_the_shelf_and_persist_the_cleared_seat() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(d.path(), &seated("Emerald")).unwrap();
    for attempt in 1..=linkcfg::MAX_BOOT_RESUME_RETRIES {
        linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");
        let app = slot::app::App::boot(d.path());
        assert!(
            matches!(app.phase(), Phase::Inserting { .. }),
            "attempt {attempt} did not auto-resume: {:?}",
            app.phase()
        );
        assert_eq!(linkcfg::boot_fail_count(d.path()), attempt);
        assert_eq!(
            read_slot_state(d.path()).cart.as_deref(),
            Some("Emerald"),
            "a failed retry must leave the stored seat for the next boot to try"
        );
    }

    linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");
    let app = slot::app::App::boot(d.path());

    assert!(
        matches!(app.phase(), Phase::Shelf),
        "after {} failed auto-resumes the boot must return to the shelf: {:?}",
        linkcfg::MAX_BOOT_RESUME_RETRIES,
        app.phase()
    );
    assert_eq!(read_slot_state(d.path()).cart, None);
    assert_eq!(read_slot_state(d.path()).cart_platform, None);
    assert_eq!(linkcfg::read_last_run(d.path()), None);
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
    let log = std::fs::read_to_string(d.path().join("linkSlot/Logs/linkSlot.log")).unwrap();
    assert!(
        log.contains(&format!(
            "auto-resume stopped after {} consecutive crashes",
            linkcfg::MAX_BOOT_RESUME_RETRIES + 1
        )),
        "{log}"
    );

    let next = slot::app::App::boot(d.path());
    assert!(
        matches!(next.phase(), Phase::Shelf),
        "the boot after the fallback must stay on the shelf: {:?}",
        next.phase()
    );
}

#[test]
fn a_single_cart_card_also_falls_back_to_the_shelf_after_repeated_crashes() {
    let d = tmp_root_with_carts(&["Emerald"]);
    linkcfg::write_boot_fail_count(d.path(), linkcfg::MAX_BOOT_RESUME_RETRIES);
    linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");

    let app = slot::app::App::boot(d.path());

    assert!(
        matches!(app.phase(), Phase::Shelf),
        "a one-cart card must not keep booting into the crashing game: {:?}",
        app.phase()
    );
    assert_eq!(read_slot_state(d.path()).cart, None);
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
}

#[test]
fn a_clean_boot_clears_the_retry_counter_and_still_resumes() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(d.path(), &seated("Emerald")).unwrap();
    linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");
    let first = slot::app::App::boot(d.path());
    assert!(matches!(first.phase(), Phase::Inserting { .. }));
    assert_eq!(linkcfg::boot_fail_count(d.path()), 1);

    // A clean boot has no crash marker even though the seat remains stored
    // (a clean power-off from the game leaves both that way).
    let second = slot::app::App::boot(d.path());
    assert!(
        matches!(second.phase(), Phase::Inserting { .. }),
        "a clean boot must still resume: {:?}",
        second.phase()
    );
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
}

#[test]
fn a_clean_power_off_clears_the_retry_counter() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    let mut app = slot::app::App::boot(d.path());
    linkcfg::write_boot_fail_count(d.path(), 2);
    app.poweroff();
    assert_eq!(linkcfg::boot_fail_count(d.path()), 0);
}

#[test]
fn fast_resume_pretarget_stops_at_the_retry_limit() {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    write_slot_state(d.path(), &seated("Emerald")).unwrap();
    linkcfg::write_last_run(d.path(), "cart=Emerald\nlinked=0\n");
    linkcfg::write_boot_fail_count(d.path(), linkcfg::MAX_BOOT_RESUME_RETRIES - 1);
    assert!(slot::boot_intro::fast_resume_target(d.path()).is_some());

    linkcfg::write_boot_fail_count(d.path(), linkcfg::MAX_BOOT_RESUME_RETRIES);
    assert!(slot::boot_intro::fast_resume_target(d.path()).is_none());

    // Without a crash marker the counter must not block a clean boot.
    linkcfg::clear_last_run(d.path());
    assert!(slot::boot_intro::fast_resume_target(d.path()).is_some());
}
