use slot_ui::link_status::{
    link_status, LinkStatusMode, LinkStatusSeat, LinkStatusView,
};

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
