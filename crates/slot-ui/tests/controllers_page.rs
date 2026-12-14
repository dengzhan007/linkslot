//! The 手柄 page: the saved-controller list and one controller's P1–P4
//! assignment choices.

use std::path::Path;

use slot_store::{ControllerId, ControllerRegistry, PlayerSlot};
use slot_ui::controllers_page::{
    controller_list_rows_for, controller_panel, controller_slot_choices_for, mapping_row_label,
    ControllerPanelModel, SlotChoice,
};
use slot_ui::{Language, UndoFace};

const W: u32 = 720;
const H: u32 = 480;

fn has_ink(f: &UndoFace) -> bool {
    f.rgba.chunks(4).any(|p| p[3] > 0)
}

fn profile_a() -> ControllerId {
    ControllerId::external("bt:AA:AA:AA:AA:AA:AA")
}

fn profile_b() -> ControllerId {
    ControllerId::external("bt:BB:BB:BB:BB:BB:BB")
}

/// Two saved pads: A takes P1 by the default strategy, B takes P2.
fn two_pads(dir: &Path) -> ControllerRegistry {
    let mut registry = ControllerRegistry::load(dir);
    registry.ensure_external(profile_a(), "Pad A", 0x045e, 0x0b13);
    registry.ensure_external(profile_b(), "Pad B", 0x045e, 0x0b13);
    registry
}

fn list_model(
    registry: &ControllerRegistry,
    selected: usize,
    lang: Language,
) -> ControllerPanelModel {
    ControllerPanelModel::List {
        rows: controller_list_rows_for(registry, lang),
        selected,
        offset: 0,
        note: None,
    }
}

fn assign_model(
    registry: &ControllerRegistry,
    id: &ControllerId,
    selected: usize,
    lang: Language,
) -> ControllerPanelModel {
    let profile = registry.get(id).expect("profile");
    ControllerPanelModel::Assign {
        title: profile.name.clone(),
        identity: id.as_str().to_string(),
        options: controller_slot_choices_for(registry, id, lang),
        selected,
        note: None,
    }
}

fn labels(options: &[SlotChoice]) -> Vec<&str> {
    options.iter().map(|option| option.label.as_str()).collect()
}

#[test]
fn the_list_starts_with_the_builtin_pad_locked_to_p1() {
    let dir = tempfile::tempdir().unwrap();
    let registry = two_pads(dir.path());
    let rows = controller_list_rows_for(&registry, Language::ZhCn);

    assert_eq!(rows.len(), 3);
    assert!(rows[0].builtin, "the built-in pad is not first");
    assert_eq!(rows[0].name, "内置手柄");
    assert_eq!(rows[0].slot, "P1（固定）");
    assert_eq!(rows[0].status, "已连接");
    assert_eq!(
        rows[0].identity, "builtin",
        "the built-in row lost its stable id"
    );

    assert_eq!(rows[1].name, "Pad A");
    assert_eq!(rows[1].identity, profile_a().as_str());
    assert_eq!(rows[1].slot, "P2");
    assert_eq!(rows[1].status, "已保存");
    assert_eq!(rows[2].slot, "P3");
    assert!(!rows[1].builtin && !rows[2].builtin);
}

#[test]
fn the_assignment_page_lists_unassigned_then_p1_to_p4() {
    let dir = tempfile::tempdir().unwrap();
    let registry = two_pads(dir.path());
    let options = controller_slot_choices_for(&registry, &profile_a(), Language::ZhCn);

    assert_eq!(labels(&options), ["未分配", "P1", "P2", "P3", "P4"]);
    assert!(
        options[2].current,
        "Pad A is on P2 but the row does not say so"
    );
    assert_eq!(options[2].detail, "当前");
    assert!(
        options[3].disabled,
        "P3 is reserved by Pad B but the row is selectable"
    );
    assert_eq!(options[3].detail, "Pad B 已占用");
    assert!(!options[0].disabled, "未分配 must always be choosable");
    assert!(
        !options[1].disabled && !options[4].disabled,
        "P1/P4 are free"
    );
}

#[test]
fn a_controller_keeps_its_own_slot_choosable() {
    let dir = tempfile::tempdir().unwrap();
    let registry = two_pads(dir.path());
    // B is on P3: P3 is current for B, so it must not be greyed as "occupied".
    let options = controller_slot_choices_for(&registry, &profile_b(), Language::ZhCn);
    assert!(options[3].current);
    assert!(
        !options[3].disabled,
        "B cannot re-pick the slot it already owns"
    );
    assert_eq!(options[3].detail, "当前");
    // B can move to P1, but P2 is held by A.
    assert!(!options[1].disabled);
    assert!(options[2].disabled);
    assert_eq!(options[2].detail, "Pad A 已占用");
}

#[test]
fn unassigning_a_pad_frees_its_slot_for_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = two_pads(dir.path());
    registry.assign(&profile_a(), PlayerSlot::None).unwrap();

    let rows = controller_list_rows_for(&registry, Language::ZhCn);
    assert_eq!(rows[1].slot, "未分配");

    let options = controller_slot_choices_for(&registry, &profile_b(), Language::ZhCn);
    assert!(
        !options[1].disabled,
        "P1 stayed reserved after Pad A was unassigned"
    );
    assert!(options[1].detail.is_empty());
}

#[test]
fn the_panel_is_a_full_screen_face_on_both_pages() {
    let dir = tempfile::tempdir().unwrap();
    let registry = two_pads(dir.path());
    let list = controller_panel(&list_model(&registry, 0, Language::ZhCn), Language::ZhCn);
    assert_eq!((list.w, list.h), (W, H));
    assert!(has_ink(&list));

    let assign = controller_panel(
        &assign_model(&registry, &profile_a(), 1, Language::ZhCn),
        Language::ZhCn,
    );
    assert_eq!((assign.w, assign.h), (W, H));
    assert!(has_ink(&assign));
    assert_ne!(
        assign.rgba, list.rgba,
        "the assignment page looks identical to the list"
    );
}

#[test]
fn the_assignment_face_changes_with_the_selection_and_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let registry = two_pads(dir.path());
    let first = assign_model(&registry, &profile_a(), 0, Language::ZhCn);
    let last = assign_model(&registry, &profile_a(), 5, Language::ZhCn);
    let first_face = controller_panel(&first, Language::ZhCn);
    let last_face = controller_panel(&last, Language::ZhCn);
    assert_ne!(
        first_face.rgba, last_face.rgba,
        "moving onto 按键映射 did not repaint the page"
    );

    let mut noted = first;
    if let ControllerPanelModel::Assign { note, .. } = &mut noted {
        *note = Some("已保存".to_string());
    }
    let noted_face = controller_panel(&noted, Language::ZhCn);
    assert_ne!(
        noted_face.rgba, first_face.rgba,
        "the result note is not drawn"
    );
}

#[test]
fn english_controller_strings_are_not_chinese() {
    fn is_cjk(c: char) -> bool {
        ('\u{3000}'..='\u{303f}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)
    }
    let dir = tempfile::tempdir().unwrap();
    let registry = two_pads(dir.path());
    let rows = controller_list_rows_for(&registry, Language::EnUs);
    for row in &rows {
        assert!(
            !row.name.chars().any(is_cjk)
                && !row.slot.chars().any(is_cjk)
                && !row.status.chars().any(is_cjk),
            "the English list is still Chinese: {row:?}"
        );
    }
    let options = controller_slot_choices_for(&registry, &profile_a(), Language::EnUs);
    for option in &options {
        assert!(
            !option.label.chars().any(is_cjk) && !option.detail.chars().any(is_cjk),
            "the English assignment row is still Chinese: {option:?}"
        );
    }
    assert_eq!(mapping_row_label(Language::EnUs), "Button mapping");
    assert_eq!(mapping_row_label(Language::ZhCn), "按键映射");
    let face = controller_panel(
        &assign_model(&registry, &profile_a(), 0, Language::EnUs),
        Language::EnUs,
    );
    assert!(has_ink(&face));
}

#[test]
fn an_empty_registry_still_shows_the_builtin_pad() {
    let dir = tempfile::tempdir().unwrap();
    let registry = ControllerRegistry::load(dir.path());
    let rows = controller_list_rows_for(&registry, Language::ZhCn);
    assert_eq!(rows.len(), 1, "a fresh card must still show 内置手柄");
    assert!(rows[0].builtin);
    let face = controller_panel(&list_model(&registry, 0, Language::ZhCn), Language::ZhCn);
    assert!(has_ink(&face));
}
