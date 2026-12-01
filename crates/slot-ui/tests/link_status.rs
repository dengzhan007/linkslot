use slot_ui::link_status::{
    link_status, LinkStatusMode, LinkStatusSeat, LinkStatusView,
};
use slot_ui::switch_style as sw;

fn pixel(f: &slot_ui::UndoFace, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * f.w + x) * 4) as usize;
    [f.rgba[at], f.rgba[at + 1], f.rgba[at + 2], f.rgba[at + 3]]
}

fn seat(seat: u8, name: &str, own: bool) -> LinkStatusSeat {
    LinkStatusSeat {
        seat,
        name: name.into(),
        role: if seat == 1 {
            "主机 · 已连接".into()
        } else {
            "副机 · 已连接".into()
        },
        own,
        connected: true,
        game: "同一张卡".into(),
        sync: "锁步 · 已锁定".into(),
    }
}

#[test]
fn pair_page_draws_both_cards() {
    let view = LinkStatusView {
        mode: LinkStatusMode::Pair,
        title: "双人联机".into(),
        subtitle: "主机 P1 · 同一张卡 · 已连接 2/2".into(),
        badge: "2 / 2".into(),
        badge_warm: false,
        seats: vec![seat(1, "本机 P1", true), seat(2, "副机 P2", false)],
        info: vec![
            ("对方".into(), "客厅机 · P2".into()),
            ("游戏".into(), "街头 热血进行曲".into()),
            ("连接".into(), "直连".into()),
            ("同步".into(), "锁步".into()),
        ],
        status: "双人锁步运行中，画面由主机同步".into(),
        action: "A  断开联机".into(),
        hint: "B  返回游戏".into(),
        footer: "当前连接：Wi-Fi Direct".into(),
    };
    let face = link_status(&view);
    assert_eq!((face.w, face.h), (720, 480));
    assert_eq!(face.rgba.len(), (720 * 480 * 4) as usize);
}

#[test]
fn four_page_draws_four_seat_colours() {
    let view = LinkStatusView {
        mode: LinkStatusMode::Four,
        title: "四人联机".into(),
        subtitle: "主机 P1 · 同一张卡 · 已连接 4/4".into(),
        badge: "4 / 4".into(),
        badge_warm: false,
        seats: vec![
            seat(1, "本机 P1", true),
            seat(2, "副机 P2", false),
            seat(3, "副机 P3", false),
            seat(4, "副机 P4", false),
        ],
        info: vec![
            ("副机".into(), "3 台".into()),
            ("连接".into(), "直连".into()),
            ("同步".into(), "锁步".into()),
            ("方式".into(), "Wi-Fi Direct".into()),
        ],
        status: "四端锁步运行中，画面由主机同步".into(),
        action: "A  断开联机".into(),
        hint: "B  返回游戏".into(),
        footer: "当前连接：Wi-Fi Direct".into(),
    };
    let face = link_status(&view);
    assert_eq!((face.w, face.h), (720, 480));
    // The four coloured seat badges are in the card corners; check that each
    // badge is painted with its own seat colour.
    let at = |x: u32, y: u32| {
        let i = ((y * face.w + x) * 4) as usize;
        [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]]
    };
    let colours = [
        at(56, 102),
        at(396, 102),
        at(56, 230),
        at(396, 230),
    ];
    for (index, colour) in colours.iter().enumerate() {
        assert!(
            !colours[..index].contains(colour),
            "seat {} repeats another colour: {colour:?}",
            index + 1
        );
    }
}

/// The end-link action is the one primary button on the page: a flat accent
/// pill, not a hardcoded maroon block with a hand-drawn straight frame (that
/// frame cut the pill's corners square).
#[test]
fn the_end_link_button_is_a_flat_accent_pill() {
    let view = LinkStatusView {
        mode: LinkStatusMode::Pair,
        title: "双人联机".into(),
        subtitle: "主机 P1 · 同一张卡 · 已连接 2/2".into(),
        badge: "2 / 2".into(),
        badge_warm: false,
        seats: vec![seat(1, "本机 P1", true), seat(2, "副机 P2", false)],
        info: vec![
            ("对方".into(), "客厅机 · P2".into()),
            ("游戏".into(), "街头 热血进行曲".into()),
            ("连接".into(), "直连".into()),
            ("同步".into(), "锁步".into()),
        ],
        status: "双人锁步运行中，画面由主机同步".into(),
        action: "A  断开联机".into(),
        hint: "B  返回游戏".into(),
        footer: "当前连接：Wi-Fi Direct".into(),
    };
    let face = link_status(&view);
    // The pill sits at x 424..692, y 378..424; sample the left end, away from
    // the centred label.
    let fill = pixel(&face, 434, 400);
    assert_eq!(
        [fill[0], fill[1], fill[2]],
        sw::accent(),
        "the end-link button is not the theme accent: {fill:?}"
    );
    // The corner of the pill's bounding box must be background, not frame: a
    // straight 1 px rectangle would ink exactly there.
    let corner = pixel(&face, 425, 379);
    assert_ne!(
        [corner[0], corner[1], corner[2]],
        [0xC9, 0x4A, 0x43],
        "the pill still has a straight hand-drawn frame"
    );
    assert_ne!(
        [fill[0], fill[1], fill[2]],
        [0x2E, 0x1C, 0x1E],
        "the end-link button is back on the hardcoded maroon fill"
    );
}
