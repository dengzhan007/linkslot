use slot_ui::bluetooth::{bt_panel, BtEntry, BtPanelView, BtPromptView};
use slot_ui::Language;

const W: u32 = 720;
const H: u32 = 480;

fn has_ink(f: &slot_ui::UndoFace) -> bool {
    f.rgba.chunks(4).any(|p| p[3] > 0)
}

fn entries() -> Vec<BtEntry> {
    vec![
        BtEntry {
            name: "Test Headset".to_string(),
            detail: "已连接".to_string(),
            connected: true,
            unsupported: false,
        },
        BtEntry {
            name: "Test Pad".to_string(),
            detail: "手柄后续支持".to_string(),
            connected: false,
            unsupported: true,
        },
    ]
}

fn view<'a>(rows: &'a [BtEntry], selected: usize) -> BtPanelView<'a> {
    BtPanelView {
        supported: true,
        known: true,
        on: true,
        status: "",
        rows,
        selected,
        ..BtPanelView::default()
    }
}

#[test]
fn the_bluetooth_panel_is_a_full_screen_opaque_face() {
    let rows = entries();
    let f = bt_panel(&view(&rows, 0), Language::ZhCn);
    assert_eq!((f.w, f.h), (W, H));
    assert!(has_ink(&f), "the panel is empty");
}

#[test]
fn the_bluetooth_panel_prints_the_switch_and_device_rows() {
    let rows = entries();
    let off = bt_panel(
        &BtPanelView {
            supported: true,
            known: true,
            on: false,
            ..BtPanelView::default()
        },
        Language::ZhCn,
    );
    let on = bt_panel(&view(&rows, 1), Language::ZhCn);
    assert!(has_ink(&off));
    assert!(has_ink(&on));
    assert_ne!(
        off.rgba, on.rgba,
        "the switch and the device list did not change the face"
    );
}

#[test]
fn disconnect_confirmation_overlays_the_device_panel_and_moves_selection() {
    let rows = entries();
    let base = bt_panel(&view(&rows, 1), Language::ZhCn);
    let choices = vec!["断开连接".to_string(), "取消".to_string()];
    let with_prompt = |selected: usize| {
        bt_panel(
            &BtPanelView {
                prompt: Some(BtPromptView {
                    question: "断开「Test Headset」？",
                    choices: &choices,
                    selected,
                }),
                ..view(&rows, 1)
            },
            Language::ZhCn,
        )
    };
    let cancel_selected = with_prompt(1);
    let confirm_selected = with_prompt(0);
    assert_ne!(
        base.rgba, cancel_selected.rgba,
        "the confirmation dialog did not cover the panel"
    );
    assert_ne!(
        cancel_selected.rgba, confirm_selected.rgba,
        "the highlighted choice did not move"
    );
}

#[test]
fn an_unsupported_adapter_gets_its_own_message_instead_of_the_list() {
    let rows = entries();
    let unsupported = bt_panel(
        &BtPanelView {
            supported: false,
            known: true,
            ..BtPanelView::default()
        },
        Language::ZhCn,
    );
    let supported = bt_panel(&view(&rows, 0), Language::ZhCn);
    assert!(has_ink(&unsupported));
    assert_ne!(unsupported.rgba, supported.rgba);
}
