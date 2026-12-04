use slot_ui::room_panel::{
    room_panel, seat_colour, RoomPanelView, RoomSeatState, RoomSeatView,
};

#[test]
fn render_sample() {
    let card = |seat, name: &str, status: &str, tag: &str, accent, state| RoomSeatView {
        seat,
        name: name.to_string(),
        status: status.to_string(),
        tag: tag.to_string(),
        accent,
        state,
    };
    let view = RoomPanelView {
        title: "FC 四人房间".into(),
        subtitle: "主机 P1 · 同一张卡 · 已连接 2/4".into(),
        badge: "2 / 4".into(),
        badge_warm: true,
        cards: vec![
            card(1, "本机", "主机 · 已连接", "本机", true, RoomSeatState::Ready),
            card(2, "副机 P2", "正在读取游戏…", "", false, RoomSeatState::Loading),
            card(3, "等待加入", "空座位", "", false, RoomSeatState::Empty),
            card(4, "等待加入", "空座位", "", false, RoomSeatState::Empty),
        ],
        action: "A 开始（2 人）".into(),
        status: "当前可开始：2 人".into(),
        hint: "B 返回游戏".into(),
        selected: 1,
        capacity: 4,
    };
    let face = room_panel(&view);
    assert_eq!((face.w, face.h), (720, 480));
    assert_eq!(face.rgba.len(), (720 * 480 * 4) as usize);
    // The start button is the one large accent block on the page.
    let at = |x: u32, y: u32| {
        let i = ((y * face.w + x) * 4) as usize;
        [
            face.rgba[i],
            face.rgba[i + 1],
            face.rgba[i + 2],
            face.rgba[i + 3],
        ]
    };
    let button = at(500, 400);
    assert!(
        button[0] > 140 && button[1] < 120,
        "the primary action is not the flat accent block: {button:?}"
    );
    assert_eq!(at(0, 0)[..3], [0x1b, 0x1b, 0x1e]);
}

#[test]
fn the_four_seats_have_distinct_colours() {
    let colours: Vec<_> = (1..=4).map(seat_colour).collect();
    for (index, colour) in colours.iter().enumerate() {
        assert!(
            !colours[..index].contains(colour),
            "seat {} repeats another seat colour: {colour:?}",
            index + 1
        );
    }
}
