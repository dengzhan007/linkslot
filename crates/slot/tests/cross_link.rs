//! The cross-version link questions: they open on the device, every answer is
//! bounded, and the verdicts land in `linkSlot/Config/link_trust.toml`.
//!
//! The session side (attach/cancel/probe) is exercised by the emulator tests;
//! these tests pin the UI contract the session relies on: which answer each
//! key produces, what the default is, and that a question can never outlive
//! its deadline.

mod common;

use slot::app::{LinkAnswer, Phase};
use slot::cable::GameStart;
use slot::link_trust::{self, LinkTrust, Outcome, PairId, Policy, Verdict};
use slot_input::{Action, Btn};
use slot_store::{Core, Platform};

fn app_with_gpsp(root: &std::path::Path, stem: &str) -> slot::app::App {
    let mut app = common::app_playing_in(root, stem);
    app.set_core(Core::Gpsp);
    app
}

fn pair() -> PairId {
    PairId::new(&[1u8; 32], &[2u8; 32])
}

#[test]
fn the_question_defaults_to_cancel_and_continue_reaches_the_session() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let mut a = app_with_gpsp(d.path(), "Ruby");

    a.ask_cross("Ruby", "Sapphire", true);
    let (title, rows, selected) = a.utility_text().expect("the question opened");
    assert!(!title.is_empty(), "the question has a title");
    assert_eq!(selected, 1, "cancel is the default answer");
    assert!(rows.iter().any(|row| row.contains("继续")), "{rows:?}");

    // A on the default answer is "no": the safe direction.
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(a.take_link_answer(), Some(LinkAnswer::Cancel));

    // Up then A is "yes".
    a.ask_cross("Ruby", "Sapphire", true);
    a.apply(Action::GbaDown(Btn::Up));
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(a.take_link_answer(), Some(LinkAnswer::Continue));
}

#[test]
fn an_unanswered_question_expires_as_cancel() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let mut a = app_with_gpsp(d.path(), "Ruby");
    a.ask_cross("Ruby", "Sapphire", false);
    assert!(a.utility_text().is_some());

    a.update(11.0);
    assert_eq!(
        a.take_link_answer(),
        Some(LinkAnswer::Cancel),
        "the peer must not wait on a player who walked away"
    );
    assert!(a.utility_text().is_none(), "the dialog closed itself");
}

#[test]
fn a_working_session_is_recorded_as_allowed() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let mut a = app_with_gpsp(d.path(), "Ruby");
    let pair = pair();

    a.finish_cross(&pair, "Ruby", "Sapphire", Outcome::Data, 4096, 75, 1200);
    let (_, _, selected) = a.utility_text().expect("the verdict opened");
    assert_eq!(selected, 0, "data suggests success");

    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        LinkTrust::load(d.path()).verdict(&pair),
        Some(Verdict::Allowed),
        "the pair must be remembered on the card"
    );
}

#[test]
fn a_failed_session_can_be_marked_incompatible() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let mut a = app_with_gpsp(d.path(), "Ruby");
    let pair = pair();

    a.finish_cross(&pair, "Ruby", "Sapphire", Outcome::NoData, 0, 45, 0);
    let (_, _, selected) = a.utility_text().expect("the verdict opened");
    assert_eq!(selected, 1, "no data suggests failure");

    // A is "failed"; the mark question follows.
    a.apply(Action::GbaDown(Btn::A));
    let (_, rows, _) = a.utility_text().expect("the mark question opened");
    assert!(rows.iter().any(|row| row.contains("标记")), "{rows:?}");

    a.apply(Action::GbaDown(Btn::Up));
    a.apply(Action::GbaDown(Btn::A));
    assert_eq!(
        LinkTrust::load(d.path()).verdict(&pair),
        Some(Verdict::Blocked)
    );
}

#[test]
fn y_forgets_a_blocked_pair_instead_of_retrying() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let pair = pair();
    link_trust::mutate(d.path(), |trust| {
        trust.note_attempt(&pair, "cable", "gpsp", "");
        trust.set_verdict(&pair, Verdict::Blocked);
    });
    let mut a = app_with_gpsp(d.path(), "Ruby");

    a.ask_cross_blocked(&pair, "Ruby", "Sapphire");
    let (_, _, selected) = a.utility_text().expect("the blocked question opened");
    assert_eq!(selected, 1, "cancel is the default");

    a.apply(Action::GbaDown(Btn::Y));
    assert_eq!(a.take_link_answer(), Some(LinkAnswer::Cancel));
    assert_eq!(
        LinkTrust::load(d.path()).verdict(&pair),
        None,
        "Y must remove the record so the next attempt asks again"
    );
}

#[test]
fn a_skipped_verdict_leaves_the_previous_state_alone() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let pair = pair();
    link_trust::mutate(d.path(), |trust| {
        trust.note_attempt(&pair, "cable", "gpsp", "");
        trust.set_verdict(&pair, Verdict::Allowed);
    });
    let mut a = app_with_gpsp(d.path(), "Ruby");

    a.finish_cross(&pair, "Ruby", "Sapphire", Outcome::NoData, 0, 45, 0);
    assert!(a.utility_text().is_some());

    // B / the timeout: skip means "no answer", not "downgrade to pending".
    a.apply(Action::GbaDown(Btn::B));
    assert!(a.utility_text().is_none(), "skipping closed the question");
    assert_eq!(
        LinkTrust::load(d.path()).verdict(&pair),
        Some(Verdict::Allowed),
        "a skip must not throw away a verdict the player already gave"
    );
}

#[test]
fn the_status_page_names_both_games_and_the_real_link_kind() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    let mut a = app_with_gpsp(d.path(), "Ruby");
    a.begin_link(0);
    let hash = [9u8; 32];
    a.set_peer_game(Some(GameStart {
        platform: Platform::Gba.index() as u8,
        core: Core::Gpsp.index() as u8,
        rom: hash,
        name: "Sapphire".into(),
    }));
    a.set_link_game(Some("Ruby".into()));
    a.utility = Some((3, 0));

    let view = a.link_status_view().expect("the status page is up");
    assert!(
        view.seats.iter().any(|seat| seat.game == "Ruby"),
        "the local cart is named: {:?}",
        view.seats.iter().map(|seat| &seat.game).collect::<Vec<_>>()
    );
    assert!(
        view.seats.iter().any(|seat| seat.game == "Sapphire"),
        "the peer's cart is named"
    );
    assert_eq!(
        view.seats[0].sync, "联机 · 已连接",
        "gpSP is a netpacket link, not a lockstep cable"
    );
    assert!(matches!(a.phase(), Phase::Playing { .. }));
}

#[test]
fn the_web_visible_policy_reaches_the_app() {
    let d = common::tmp_root_with_carts(&["Ruby", "Sapphire"]);
    link_trust::mutate(d.path(), |trust| trust.set_policy(Policy::Auto));
    let a = common::app_playing_in(d.path(), "Ruby");
    assert_eq!(a.link_trust().policy(), Policy::Auto);
}
