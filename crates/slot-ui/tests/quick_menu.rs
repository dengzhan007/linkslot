use std::collections::HashSet;

use slot_store::{parse_stamp, Device, GbPalette, Platform, ResumeKind, Shortcut, FF_SPEEDS};
use slot_ui::{
    date_time_text, quick_caret_face, quick_icon_face, quick_label_face, quick_title_face,
    quick_value_face, row_top, ClockPicker, Language, QuickRow, QuickValue, UndoFace, MENU_PAD,
    QUICK_PITCH, QUICK_TOP,
};

fn inked(f: &UndoFace, x: u32, y: u32) -> bool {
    f.rgba[((y * f.w + x) * 4 + 3) as usize] > 128
}

fn ink_columns(f: &UndoFace) -> (u32, u32) {
    let cols: Vec<u32> = (0..f.w)
        .filter(|&x| (0..f.h).any(|y| inked(f, x, y)))
        .collect();
    (
        *cols.first().expect("an empty face"),
        *cols.last().expect("an empty face"),
    )
}

#[test]
fn the_type_sits_exactly_menu_pad_in_from_both_sides_of_its_face() {
    for f in [
        quick_label_face(QuickRow::FastForwardSound, Language::ZhCn),
        quick_label_face(QuickRow::Rumble, Language::ZhCn),
        quick_label_face(QuickRow::Network, Language::ZhCn),
        quick_label_face(QuickRow::Wifi, Language::ZhCn),
        quick_label_face(QuickRow::Web, Language::ZhCn),
        quick_value_face("Off", false),
        quick_value_face(QuickValue::On.text(Language::ZhCn), true),
        quick_value_face("SEP 15 16:35", true),
    ] {
        let (first, last) = ink_columns(&f);
        let right = f.w - 1 - MENU_PAD;
        assert!(
            (MENU_PAD..MENU_PAD + 4).contains(&first),
            "ink starts at {first} of {}",
            f.w
        );
        assert!(
            (right - 4..=right).contains(&last),
            "ink ends at {last} of {}",
            f.w
        );
    }
}

#[test]
fn a_long_label_is_set_as_large_as_a_short_one() {
    let tall = |f: &UndoFace| {
        (0..f.h)
            .filter(|&y| (0..f.w).any(|x| inked(f, x, y)))
            .count()
    };
    let long = tall(&quick_label_face(QuickRow::FastForwardSound, Language::ZhCn));
    let short = tall(&quick_label_face(QuickRow::Rumble, Language::ZhCn));
    assert!(long + 1 >= short, "{long} rows of ink against {short}");
}

#[test]
fn the_fast_forward_row_offers_off_and_four_ceilings() {
    assert_eq!(FF_SPEEDS, [0, 2, 3, 4, 6]);
    assert_eq!(
        FF_SPEEDS.map(QuickValue::speed),
        [
            Some(QuickValue::Off),
            Some(QuickValue::Speed2),
            Some(QuickValue::Speed3),
            Some(QuickValue::Speed4),
            Some(QuickValue::Speed6),
        ]
    );
    for other in [1, 5, 7, 9, 16, 28, 255] {
        assert_eq!(
            QuickValue::speed(other),
            None,
            "{other}x is not a value the row has"
        );
    }
}

#[test]
fn the_rows_run_in_the_order_the_user_chose() {
    assert_eq!(
        QuickRow::MAIN.map(|row| row.label(Language::ZhCn)),
        ["画面", "主界面", "游戏", "按键与手柄", "网络", "系统"]
    );
    assert_eq!(
        QuickRow::DISPLAY.map(|row| row.label(Language::ZhCn)),
        ["屏幕与亮度", "画面效果", "遮罩", "竖屏方向"]
    );
    assert_eq!(
        QuickRow::DISPLAY_PANEL.map(|row| row.label(Language::ZhCn)),
        ["亮度", "蓝光"]
    );
    assert_eq!(
        QuickRow::DISPLAY_EFFECTS.map(|row| row.label(Language::ZhCn)),
        [
            "GBA 着色器",
            "GB / GBC 着色器",
            "GB / GBC 调色板",
            "色彩校正（全机种）",
        ]
    );
    assert_eq!(
        QuickRow::MASKS.map(|row| row.label(Language::ZhCn)),
        [
            "FC 遮罩",
            "GB 遮罩",
            "GBC 遮罩",
            "SFC 遮罩",
            "GBA 遮罩",
            "MD 遮罩",
            "街机遮罩",
            "NeoGeo 遮罩",
        ]
    );
    assert_eq!(
        QuickRow::SHELF.map(|row| row.label(Language::ZhCn)),
        ["游戏标题", "显示最近游玩", "主界面按键", "声音与音效"]
    );
    assert_eq!(
        QuickRow::SHELF_SOUND.map(|row| row.label(Language::ZhCn)),
        [
            "背景音乐",
            "播放模式",
            "背景音量",
            "切换曲目",
            "平台切换音效",
            "切换卡带音效",
        ]
    );
    assert_eq!(
        QuickRow::GAME.map(|row| row.label(Language::ZhCn)),
        ["快进", "快进声音", "倒带", "震动", "GBA BIOS 动画", "存档设置"]
    );
    assert_eq!(
        QuickRow::BUTTON_SETTINGS.map(|row| row.label(Language::ZhCn)),
        [
            "内置手柄按键映射",
            "手柄管理",
            "快捷键一览",
            "快捷键映射",
            "X/Y 连发",
            "十字键防串键",
        ]
    );
    assert_eq!(
        QuickRow::SYSTEM_SETTINGS.map(|row| row.label(Language::ZhCn)),
        [
            "日期与时间",
            "语言",
            "主机模式",
            "电源管理",
            "性能模式",
            "维护与更新",
            "关于",
        ],
        "安装更新 must sit inside 维护与更新 above 关于"
    );
    assert_eq!(
        QuickRow::POWER_MANAGE.map(|row| row.label(Language::ZhCn)),
        ["休眠后关机时间", "游戏内长按电源关机"]
    );
    assert_eq!(
        QuickRow::MAINTENANCE.map(|row| row.label(Language::ZhCn)),
        ["导入整合包", "重新扫描游戏库", "插件管理", "安装更新", "开发者模式"]
    );
    assert_eq!(
        QuickRow::NETWORK.map(|row| row.label(Language::ZhCn)),
        [
            "WiFi 连接",
            "蓝牙",
            "启动网络服务器",
            "连 WiFi 自动开 Web",
            "同步方式",
            "云同步内容",
            "联机与传输",
        ]
    );
    assert_eq!(
        QuickRow::LINK_TRANSFER.map(|row| row.label(Language::ZhCn)),
        ["卡带传输模式", "热点频段"]
    );
    assert_eq!(
        QuickRow::SAVES.map(|row| row.label(Language::ZhCn)),
        ["默认插入时加载", "默认退出时保存", "按机种设置"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORMS.map(|row| row.label(Language::ZhCn)),
        ["GBA", "GB", "GBC", "FC", "SFC", "MD"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORM_GBA.map(|row| row.label(Language::ZhCn)),
        ["GBA 插入时加载", "GBA 自动保存"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORM_GB.map(|row| row.label(Language::ZhCn)),
        ["GB 插入时加载", "GB 自动保存"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORM_GBC.map(|row| row.label(Language::ZhCn)),
        ["GBC 插入时加载", "GBC 自动保存"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORM_FC.map(|row| row.label(Language::ZhCn)),
        ["FC 插入时加载", "FC 自动保存"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORM_SFC.map(|row| row.label(Language::ZhCn)),
        ["SFC 插入时加载", "SFC 自动保存"]
    );
    assert_eq!(
        QuickRow::SAVE_PLATFORM_MD.map(|row| row.label(Language::ZhCn)),
        ["MD 插入时加载", "MD 自动保存"]
    );
    let opens: Vec<QuickRow> = QuickRow::ALL.into_iter().filter(|r| r.opens()).collect();
    assert_eq!(
        opens,
        [
            QuickRow::Screen,
            QuickRow::DateTime,
            QuickRow::Mods,
            QuickRow::About,
            QuickRow::SystemUpgrade,
            QuickRow::Game,
            QuickRow::SaveSettings,
            QuickRow::Turbo,
            QuickRow::ButtonSettings,
            QuickRow::SystemSettings,
            QuickRow::Shortcuts,
            QuickRow::Network,
            QuickRow::Wifi,
            QuickRow::Web,
            QuickRow::SyncStorage,
            QuickRow::ShelfKeys,
            QuickRow::ShortcutMap,
            QuickRow::CartTransfer,
            QuickRow::DisplayPanel,
            QuickRow::DisplayEffects,
            QuickRow::Shelf,
            QuickRow::Masks,
            QuickRow::Bluetooth,
            QuickRow::Controllers,
            QuickRow::ControlMap,
            QuickRow::ShelfSound,
            QuickRow::SavePlatforms,
            QuickRow::SavePlatformGba,
            QuickRow::SavePlatformGb,
            QuickRow::SavePlatformGbc,
            QuickRow::SavePlatformFc,
            QuickRow::SavePlatformSfc,
            QuickRow::SavePlatformMd,
            QuickRow::LinkTransfer,
            QuickRow::PowerManage,
            QuickRow::Maintenance,
        ]
    );
    let pages = [
        &QuickRow::MAIN[..],
        &QuickRow::DISPLAY[..],
        &QuickRow::DISPLAY_PANEL[..],
        &QuickRow::DISPLAY_EFFECTS[..],
        &QuickRow::MASKS[..],
        &QuickRow::SHELF[..],
        &QuickRow::SHELF_SOUND[..],
        &QuickRow::THEMES[..],
        &QuickRow::GAME[..],
        &QuickRow::SAVES[..],
        &QuickRow::SAVE_PLATFORMS[..],
        &QuickRow::SAVE_PLATFORM_GBA[..],
        &QuickRow::SAVE_PLATFORM_GB[..],
        &QuickRow::SAVE_PLATFORM_GBC[..],
        &QuickRow::SAVE_PLATFORM_FC[..],
        &QuickRow::SAVE_PLATFORM_SFC[..],
        &QuickRow::SAVE_PLATFORM_MD[..],
        &QuickRow::NETWORK[..],
        &QuickRow::LINK_TRANSFER[..],
        &QuickRow::SHELF_KEYS[..],
        &QuickRow::SHORTCUTS[..],
        &QuickRow::CONTROLS[..],
        &QuickRow::CONTROL_PLATFORMS[..],
        &QuickRow::BUTTON_SETTINGS[..],
        &QuickRow::SYSTEM_SETTINGS[..],
        &QuickRow::POWER_MANAGE[..],
        &QuickRow::MAINTENANCE[..],
        &QuickRow::CPU_PERF[..],
        &QuickRow::TURBO_PLATFORMS[..],
    ];
    for page in pages {
        for &row in page {
            assert_eq!(row.page(), page, "{row:?}");
            assert_eq!(row.up().down(), row, "{row:?}");
            assert_eq!(row.down().up(), row, "{row:?}");
        }
    }
}

#[test]
fn the_pages_partition_the_rows_without_overlap() {
    let mut seen: Vec<QuickRow> = Vec::new();
    let pages = [
        &QuickRow::MAIN[..],
        &QuickRow::DISPLAY[..],
        &QuickRow::DISPLAY_PANEL[..],
        &QuickRow::DISPLAY_EFFECTS[..],
        &QuickRow::MASKS[..],
        &QuickRow::SHELF[..],
        &QuickRow::SHELF_SOUND[..],
        &QuickRow::THEMES[..],
        &QuickRow::GAME[..],
        &QuickRow::SAVES[..],
        &QuickRow::SAVE_PLATFORMS[..],
        &QuickRow::SAVE_PLATFORM_GBA[..],
        &QuickRow::SAVE_PLATFORM_GB[..],
        &QuickRow::SAVE_PLATFORM_GBC[..],
        &QuickRow::SAVE_PLATFORM_FC[..],
        &QuickRow::SAVE_PLATFORM_SFC[..],
        &QuickRow::SAVE_PLATFORM_MD[..],
        &QuickRow::NETWORK[..],
        &QuickRow::LINK_TRANSFER[..],
        &QuickRow::SHELF_KEYS[..],
        &QuickRow::SHORTCUTS[..],
        &QuickRow::CONTROLS[..],
        &QuickRow::CONTROL_PLATFORMS[..],
        &QuickRow::BUTTON_SETTINGS[..],
        &QuickRow::SYSTEM_SETTINGS[..],
        &QuickRow::POWER_MANAGE[..],
        &QuickRow::MAINTENANCE[..],
        &QuickRow::CPU_PERF[..],
        &QuickRow::TURBO_PLATFORMS[..],
    ];
    for page in pages {
        for &row in page {
            assert!(!seen.contains(&row), "{row:?} appears on two pages");
            seen.push(row);
        }
    }
    // Compatibility slots stay in ALL to keep persisted indices stable but
    // are no longer reachable from the UI: the removed save-screenshot toggle,
    // the old Web Teal theme, and the two pages that were merged or flattened
    // into 主界面 (外观与显示, 背景音乐).
    let hidden = [
        QuickRow::FallbackCover,
        QuickRow::Theme,
        QuickRow::ThemeDefault,
        QuickRow::ThemeWeb,
        QuickRow::ShelfLook,
        QuickRow::ShelfBgm,
    ];
    assert_eq!(seen.len(), QuickRow::ALL.len() - hidden.len());
    for row in QuickRow::ALL {
        if hidden.contains(&row) {
            continue;
        }
        assert!(seen.contains(&row), "{row:?} is on no page");
    }

    for page in &pages {
        let mut labels: HashSet<&str> = HashSet::new();
        for &row in page.iter() {
            let label = row.label(Language::ZhCn);
            if !labels.insert(label) {
                // 着色器 / 帧混合面板的两个快捷键（下一个 / 上一个）打开同一个面板，
                // 共用同一个行名是有意的；其余同页行仍不能重名。
                assert!(
                    matches!(
                        row,
                        QuickRow::ShortcutShaderNext | QuickRow::ShortcutShaderBack
                    ),
                    "two rows on the same page share a label: {row:?} ({label})"
                );
            }
        }
    }
    assert!(QuickRow::ALL.iter().all(|r| !r.label(Language::ZhCn).is_empty()));
}

#[test]
fn the_shortcut_map_page_hangs_every_shortcut_off_the_main_menu() {
    assert_eq!(
        QuickRow::SHORTCUTS.len(),
        Shortcut::ALL.len() + 1,
        "the shortcuts plus 重置快捷键"
    );
    assert_eq!(
        QuickRow::SHORTCUTS.map(|row| row.label(Language::ZhCn)),
        [
            "保存状态",
            "读取状态",
            "提高亮度",
            "降低亮度",
            "降低蓝光",
            "提高蓝光",
            "切换色彩校正",
            "上一个调色板",
            "下一个调色板",
            "着色器 / 帧混合",
            "着色器 / 帧混合",
            "按住快进",
            "按住倒带",
            "截图",
            "重置快捷键",
        ]
    );
    assert_eq!(
        QuickRow::ShortcutMap.page(),
        &QuickRow::BUTTON_SETTINGS[..]
    );
    assert_eq!(QuickRow::ShortcutMap.parent(), Some(QuickRow::ButtonSettings));
    assert_eq!(
        QuickRow::ShortcutMap.child(),
        Some(QuickRow::ShortcutSaveState)
    );
    assert!(QuickRow::ShortcutMap.opens());
    for &row in &QuickRow::SHORTCUTS {
        assert_eq!(row.page(), &QuickRow::SHORTCUTS[..], "{row:?}");
        assert_eq!(row.parent(), Some(QuickRow::ShortcutMap), "{row:?}");
        assert_eq!(row.child(), None, "{row:?}");
        assert!(!row.opens(), "{row:?} should change the chord, not open a page");
    }
}

#[test]
fn a_shortcut_value_sits_after_the_controls_and_prints_its_chord() {
    let values: Vec<QuickValue> = QuickValue::shortcut_values().collect();
    assert_eq!(values.len(), Device::ALL.len());
    assert!(values.iter().all(|v| matches!(v, QuickValue::Shortcut(_))));
    assert_eq!(QuickValue::Shortcut(Device::Up).text(Language::ZhCn), "SEL+UP");
    assert_eq!(QuickValue::Shortcut(Device::Down).text(Language::ZhCn), "SEL+DOWN");
    assert_eq!(QuickValue::Shortcut(Device::R2).text(Language::ZhCn), "SEL+R2");
    assert_eq!(QuickValue::Shortcut(Device::Select).text(Language::ZhCn), "SEL+SELECT");
    assert_eq!(QuickValue::Shortcut(Device::Start).text(Language::ZhCn), "SEL+START");

    let palette_last = QuickValue::palette_values()
        .last()
        .expect("no palettes")
        .index();
    let control_first = QuickValue::control_values().next().expect("no controls").index();
    let shortcut_first = values[0].index();
    assert_eq!(control_first, palette_last + 1);
    assert_eq!(shortcut_first, control_first + Device::ALL.len());
    assert_eq!(
        shortcut_first,
        QuickValue::ALL.len() + GbPalette::COUNT + Device::ALL.len(),
        "a shortcut value must come after every fixed, palette and control value"
    );
    for (i, value) in values.iter().enumerate() {
        assert_eq!(value.index(), shortcut_first + i, "{value:?}");
    }
}

#[test]
fn the_network_page_starts_at_the_same_top_as_every_other_page() {
    assert_eq!(
        row_top(QuickRow::Wifi),
        row_top(QuickRow::Screen),
        "the network page does not start level with the main menu"
    );
    assert_eq!(
        row_top(QuickRow::Bluetooth) - row_top(QuickRow::Wifi),
        QUICK_PITCH,
        "the two network rows are not one pitch apart"
    );
    assert_eq!(QUICK_TOP, row_top(QuickRow::Screen));
    assert_eq!(row_top(QuickRow::Web), QUICK_TOP + 2.0 * QUICK_PITCH);
    assert_eq!(row_top(QuickRow::GbaShader), QUICK_TOP);
}

#[test]
fn every_row_has_an_icon_and_every_page_a_title_in_both_languages() {
    for lang in Language::ALL {
        for row in QuickRow::ALL {
            let face = quick_icon_face(row, false, lang);
            assert!(
                face.w > 0 && face.rgba.chunks(4).any(|p| p[3] > 0),
                "no icon for {row:?} in {lang:?}"
            );
            assert_eq!((face.w, face.h), (34, 34), "{row:?} has the wrong icon box");
        }
        for index in 0..QuickRow::QUICK_PAGES {
            assert!(
                !QuickRow::page_title_at(index, lang).is_empty(),
                "page {index} has no title in {lang:?}"
            );
            let face = quick_title_face(index, lang);
            assert!(face.w > 0, "no title face for page {index} in {lang:?}");
        }
    }
}

/// True for a character a Chinese-only label would use.  A handful of rows are
/// single ASCII letters in both languages, so this only asks that nothing CJK
/// survives in English.
fn is_cjk(c: char) -> bool {
    ('\u{3000}'..='\u{303f}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)
}

#[test]
fn every_label_reads_in_both_languages_and_english_is_not_chinese() {
    for lang in Language::ALL {
        for row in QuickRow::ALL {
            assert!(!row.label(lang).is_empty(), "{row:?} has no label in {lang:?}");
            assert!(
                !row.page_title(lang).is_empty(),
                "{row:?} sits on a page with no title"
            );
        }
    }
    for row in QuickRow::ALL {
        assert!(
            !row.label(Language::EnUs).chars().any(is_cjk),
            "{row:?} is still Chinese in English"
        );
    }
    for index in 0..QuickRow::QUICK_PAGES {
        assert!(
            !QuickRow::page_title_at(index, Language::EnUs)
                .chars()
                .any(is_cjk),
            "page {index} is still Chinese in English"
        );
    }
}

#[test]
fn the_values_read_in_both_languages() {
    for value in QuickValue::ALL {
        assert!(!value.text(Language::ZhCn).is_empty(), "{value:?}");
        assert!(!value.text(Language::EnUs).is_empty(), "{value:?}");
        // The two language names are deliberately native in both tables.
        if matches!(value, QuickValue::LanguageZh | QuickValue::LanguageEn) {
            continue;
        }
        assert!(
            !value.text(Language::EnUs).chars().any(is_cjk),
            "{value:?} is still Chinese in English: {}",
            value.text(Language::EnUs)
        );
    }
    // The words people read on every visit.
    assert_eq!(QuickValue::On.text(Language::ZhCn), "开启");
    assert_eq!(QuickValue::On.text(Language::EnUs), "On");
    assert_eq!(QuickValue::Off.text(Language::EnUs), "Off");
    assert_eq!(QuickValue::Never.text(Language::EnUs), "Never");
    assert_eq!(QuickValue::SyncState.text(Language::EnUs), "States only");
    assert_eq!(QuickValue::Reflective.text(Language::ZhCn), "反射屏");
    assert_eq!(QuickValue::Reflective.text(Language::EnUs), "Reflective Screen");
    for value in [QuickValue::Halftone, QuickValue::Reflective] {
        assert_eq!(QuickValue::ALL[value.index()], value, "{value:?} 缺少贴图槽");
    }
    assert_ne!(
        QuickValue::On.text(Language::ZhCn),
        QuickValue::On.text(Language::EnUs)
    );
}

/// The footer hints must all read the same: the old M face painted a near-black
/// keycap and dim warm-grey text, which vanished on the charcoal ground.
#[test]
fn the_close_hint_is_as_legible_as_the_other_footer_hints() {
    use slot_i18n::Language;
    use slot_ui::quick_legend_faces;

    let faces = quick_legend_faces(Language::ZhCn);
    let brightest = |face: &slot_ui::UndoFace, from_x: u32| -> u8 {
        let mut best = 0u8;
        for y in 0..face.h {
            for x in from_x..face.w {
                let at = ((y * face.w + x) * 4) as usize;
                let px = &face.rgba[at..at + 4];
                best = best.max(px[0]).max(px[1]).max(px[2]);
            }
        }
        best
    };

    // The keycap sits on the left: it must be filled with bright ink (the old
    // one was #2A2420 on a #1B1B1E ground).
    let back = &faces[0];
    let close = &faces[2];
    assert!(close.w > 0 && close.h > 0, "the close hint was not rasterised");
    // The cap half must be a filled capsule, not a dark square with a bright
    // letter: count the bright pixels instead of probing one spot (the middle of
    // the cap is the dark "M" glyph).
    let bright_left = (0..close.h)
        .flat_map(|y| (0..close.w / 2).map(move |x| (x, y)))
        .filter(|(x, y)| {
            let at = ((y * close.w + x) * 4) as usize;
            close.rgba[at] >= 0xC0
        })
        .count();
    assert!(
        bright_left >= 150,
        "the close keycap is not filled with bright ink: only {bright_left} bright pixels"
    );
    let mid = (((close.h / 2) * close.w) * 4) as usize;
    assert_eq!(close.rgba[mid + 3], 255, "the close keycap is not opaque");

    // The label type must reach the same brightest ink as the B 返回 hint.
    let label_from = close.w / 2;
    assert_eq!(
        brightest(close, label_from),
        brightest(back, back.w / 2),
        "the close label is dimmer than the other hints"
    );
    assert!(
        brightest(close, label_from) >= 0xE0,
        "the close label is too dim: {}",
        brightest(close, label_from)
    );
}

#[test]
fn the_values_read_as_the_menu_prints_them() {
    assert_eq!(
        QuickValue::ALL.map(|value| value.text(Language::ZhCn)),
        [
            "2×",
            "3×",
            "4×",
            "6×",
            "开启",
            "关闭",
            "0",
            "1",
            "2",
            "3",
            "4",
            "5",
            "6",
            "7",
            "8",
            "9",
            "10",
            "11",
            "12",
            "13",
            "14",
            "15",
            "16",
            "17",
            "18",
            "19",
            "LCD3x",
            "网格",
            "点阵",
            "网点",
            "纸感",
            "四级 LCD",
            "反射屏",
            "交换R1L1和R2L2",
            "XY替代LR",
            "同时启用",
            "3分钟",
            "10分钟",
            "30分钟",
            "永不",
            "全部",
            "仅即时存档",
            "仅电池存档",
            "默认",
            "自定义",
            "正转",
            "翻转",
            "无",
            "省电",
            "均衡",
            "去抖·轻",
            "去抖·强",
            "4向·先按",
            "4向·后按",
            "文件夹循环",
            "单曲循环",
            "随机播放",
            "跟随系统",
            "性能",
            "满血",
            "当前",
            "选择",
            "中文",
            "English",
            "P1–P4",
        ]
    );
    assert_eq!(QuickValue::flag(true), QuickValue::On);
    assert_eq!(QuickValue::flag(false), QuickValue::Off);
}

#[test]
fn sync_content_is_the_fifth_network_row_and_cycles_three_modes() {
    assert_eq!(
        QuickRow::NETWORK.map(|row| row.label(Language::ZhCn)),
        [
            "WiFi 连接",
            "蓝牙",
            "启动网络服务器",
            "连 WiFi 自动开 Web",
            "同步方式",
            "云同步内容",
            "联机与传输",
        ]
    );
    let row = QuickRow::SyncContent;
    assert_eq!(row.page(), &QuickRow::NETWORK[..]);
    assert_eq!(row.position(), 5, "云同步内容 should be the 6th network row");
    assert_eq!(row.parent(), Some(QuickRow::Network));
    assert_eq!(row.child(), None);
    assert!(
        !row.opens(),
        "云同步内容只由左右键切换，A 没有子页面"
    );
    let values = [
        QuickValue::SyncAll,
        QuickValue::SyncState,
        QuickValue::SyncSav,
    ];
    assert_eq!(
        values.map(|value| value.text(Language::ZhCn)),
        ["全部", "仅即时存档", "仅电池存档"]
    );
    for (at, value) in values.iter().enumerate() {
        assert_eq!(value.index(), QuickValue::SyncAll.index() + at);
    }
}

#[test]
fn the_date_and_time_read_as_a_month_a_day_and_the_carousels_24_hour_clock() {
    let at = |stamp: &str| date_time_text(parse_stamp(stamp).expect("a stamp"), Language::ZhCn);
    assert_eq!(at("2026-09-15_16-35-00"), "9月15日 16:35");
    assert_eq!(at("2027-01-05_04-07-59"), "1月5日 04:07");
}

#[test]
fn a_picker_for_a_set_clock_starts_at_the_local_time_and_its_offset() {
    let utc = parse_stamp("2026-09-15_21-35-42").expect("a stamp");
    let p = ClockPicker::local(utc, -300);
    assert_eq!(p.offset_min(), -300);
    assert_eq!(
        p.secs(),
        utc - 42,
        "the picker does not show the minute it was opened in"
    );
    assert!(p.text().starts_with("2026-09-15 16:35"), "{}", p.text());
}

#[test]
fn a_value_is_grey_until_its_row_is_in_hand() {
    let inkiest = |lit| {
        let f = quick_value_face("4×", lit);
        f.rgba
            .chunks(4)
            .max_by_key(|p| p[3])
            .map(|p| [p[0], p[1], p[2]])
            .expect("an empty face")
    };
    let lit = [0x3A, 0x3A, 0x40];
    let dim = [0xA6, 0xA6, 0xAD];
    assert_eq!(inkiest(true), lit);
    assert_eq!(inkiest(false), dim);
}

#[test]
fn the_arrows_are_faces_the_height_of_a_menu_row() {
    for right in [false, true] {
        let caret = quick_caret_face(right);
        assert!(
            caret.w > 0 && caret.rgba.chunks(4).any(|p| p[3] > 0),
            "an empty arrow"
        );
        // The caret shares the label's line box so both centre on the row.
        assert_eq!(caret.h, quick_label_face(QuickRow::Rumble, Language::ZhCn).h);
    }
}

#[test]
fn the_two_carets_point_different_ways() {
    assert_ne!(
        slot_ui::quick_caret_face(false).rgba,
        slot_ui::quick_caret_face(true).rgba,
        "a caret glyph is missing from the symbols font"
    );
}

#[test]
fn the_save_page_hangs_off_the_game_page() {
    assert_eq!(QuickRow::SaveSettings.page(), &QuickRow::GAME[..]);
    assert_eq!(QuickRow::SaveSettings.parent(), Some(QuickRow::Game));
    assert!(QuickRow::SaveSettings.opens());
    assert_eq!(QuickRow::SaveSettings.child(), Some(QuickRow::DefaultLoad));
    assert_eq!(QuickRow::SaveSettings.resume(), None);

    for row in QuickRow::SAVES {
        assert_eq!(row.page(), &QuickRow::SAVES[..], "{row:?}");
        assert_eq!(row.parent(), Some(QuickRow::SaveSettings), "{row:?}");
    }
    for row in [QuickRow::DefaultLoad, QuickRow::DefaultSave] {
        assert!(
            row.resume_default().is_some(),
            "{row:?}"
        );
        assert!(row.is_adjust_only(), "{row:?}");
        assert!(!row.opens(), "{row:?}");
    }
    assert_eq!(
        QuickRow::SAVES.map(|row| row.resume()),
        [None, None, None]
    );
    assert_eq!(
        QuickRow::SAVES.map(|row| row.resume_default().is_some()),
        [true, true, false]
    );
    assert!(QuickRow::SavePlatforms.opens());
    assert_eq!(
        QuickRow::SavePlatforms.child(),
        Some(QuickRow::SavePlatformGba)
    );

    assert_eq!(
        QuickRow::SAVE_PLATFORMS.map(|row| row.label(Language::ZhCn)),
        ["GBA", "GB", "GBC", "FC", "SFC", "MD"]
    );
    for (row, child) in [
        (QuickRow::SavePlatformGba, QuickRow::LoadGba),
        (QuickRow::SavePlatformGb, QuickRow::LoadGb),
        (QuickRow::SavePlatformGbc, QuickRow::LoadGbc),
        (QuickRow::SavePlatformFc, QuickRow::LoadFc),
        (QuickRow::SavePlatformSfc, QuickRow::LoadSfc),
        (QuickRow::SavePlatformMd, QuickRow::LoadMd),
    ] {
        assert_eq!(row.page(), &QuickRow::SAVE_PLATFORMS[..], "{row:?}");
        assert_eq!(row.parent(), Some(QuickRow::SavePlatforms), "{row:?}");
        assert!(row.opens(), "{row:?}");
        assert_eq!(row.child(), Some(child), "{row:?}");
        assert_eq!(row.resume(), None, "{row:?}");
    }

    let per_platform: [(&[QuickRow], Platform); 6] = [
        (&QuickRow::SAVE_PLATFORM_GBA, Platform::Gba),
        (&QuickRow::SAVE_PLATFORM_GB, Platform::Gb),
        (&QuickRow::SAVE_PLATFORM_GBC, Platform::Gbc),
        (&QuickRow::SAVE_PLATFORM_FC, Platform::Fc),
        (&QuickRow::SAVE_PLATFORM_SFC, Platform::Sfc),
        (&QuickRow::SAVE_PLATFORM_MD, Platform::Md),
    ];
    for (page, platform) in per_platform {
        assert_eq!(page.len(), 2, "{platform:?}");
        let load = page[0];
        let save = page[1];
        assert_eq!(load.parent(), Some(page_parent(platform)), "{load:?}");
        assert_eq!(save.parent(), Some(page_parent(platform)), "{save:?}");
        assert_eq!(load.resume(), Some((platform, ResumeKind::Load)), "{load:?}");
        assert_eq!(save.resume(), Some((platform, ResumeKind::Save)), "{save:?}");
        assert!(load.is_adjust_only(), "{load:?}");
        assert!(save.is_adjust_only(), "{save:?}");
        assert!(!load.opens(), "{load:?}");
        assert!(!save.opens(), "{save:?}");
    }
}

fn page_parent(platform: Platform) -> QuickRow {
    match platform {
        Platform::Gba => QuickRow::SavePlatformGba,
        Platform::Gb => QuickRow::SavePlatformGb,
        Platform::Gbc => QuickRow::SavePlatformGbc,
        Platform::Fc => QuickRow::SavePlatformFc,
        Platform::Sfc => QuickRow::SavePlatformSfc,
        Platform::Md => QuickRow::SavePlatformMd,
        _ => unreachable!(),
    }
}

/// 连发从一行全局开关拆成「按键 → 连发 → 机种」：一台机器一行，A 只负责
/// 打开这个子页面，左右键改各自机种。
#[test]
fn the_turbo_page_hangs_off_the_button_page_one_row_per_machine() {
    assert_eq!(QuickRow::Turbo.page(), &QuickRow::BUTTON_SETTINGS[..]);
    assert_eq!(QuickRow::Turbo.parent(), Some(QuickRow::ButtonSettings));
    assert!(QuickRow::Turbo.opens());
    assert_eq!(QuickRow::Turbo.child(), Some(QuickRow::TurboGba));
    assert!(
        !QuickRow::Turbo.is_adjust_only(),
        "the parent row must open the page instead of toggling a switch"
    );

    assert_eq!(
        QuickRow::TURBO_PLATFORMS.map(|row| row.label(Language::ZhCn)),
        ["GBA", "GB", "GBC", "FC"]
    );
    for row in QuickRow::TURBO_PLATFORMS {
        assert_eq!(row.page(), &QuickRow::TURBO_PLATFORMS[..], "{row:?}");
        assert_eq!(row.parent(), Some(QuickRow::Turbo), "{row:?}");
        assert!(row.is_adjust_only(), "{row:?}");
        assert!(!row.opens(), "{row:?}");
        assert_eq!(row.child(), None, "{row:?}");
    }
}

#[test]
fn every_page_has_its_own_title_and_index() {
    // Order must match `page_index`; the old 6-title array had three pages
    // sharing/borrowing a title and one with none, so this pins the mapping.
    // Slots 6 and 19 belonged to pages that were merged away (外观与显示,
    // 背景音乐); the new pages were appended at 20.. so no live title moved.
    let pages: [(usize, &[QuickRow]); 29] = [
        (0, &QuickRow::MAIN[..]),
        (1, &QuickRow::DISPLAY[..]),
        (2, &QuickRow::DISPLAY_PANEL[..]),
        (3, &QuickRow::DISPLAY_EFFECTS[..]),
        (4, &QuickRow::MASKS[..]),
        (5, &QuickRow::SHELF[..]),
        (7, &QuickRow::SHELF_KEYS[..]),
        (8, &QuickRow::GAME[..]),
        (9, &QuickRow::BUTTON_SETTINGS[..]),
        (10, &QuickRow::SHORTCUTS[..]),
        (11, &QuickRow::CONTROLS[..]),
        (12, &QuickRow::NETWORK[..]),
        (13, &QuickRow::SYSTEM_SETTINGS[..]),
        (14, &QuickRow::SAVES[..]),
        (15, &QuickRow::THEMES[..]),
        (16, &QuickRow::CONTROL_PLATFORMS[..]),
        (17, &QuickRow::CPU_PERF[..]),
        (18, &QuickRow::TURBO_PLATFORMS[..]),
        (20, &QuickRow::SHELF_SOUND[..]),
        (21, &QuickRow::SAVE_PLATFORMS[..]),
        (22, &QuickRow::SAVE_PLATFORM_GBA[..]),
        (23, &QuickRow::SAVE_PLATFORM_GB[..]),
        (24, &QuickRow::SAVE_PLATFORM_GBC[..]),
        (25, &QuickRow::SAVE_PLATFORM_FC[..]),
        (26, &QuickRow::SAVE_PLATFORM_SFC[..]),
        (27, &QuickRow::SAVE_PLATFORM_MD[..]),
        (28, &QuickRow::LINK_TRANSFER[..]),
        (29, &QuickRow::POWER_MANAGE[..]),
        (30, &QuickRow::MAINTENANCE[..]),
    ];
    let titles = QuickRow::pages(Language::ZhCn);
    let mut seen_titles: HashSet<&str> = HashSet::new();
    let mut seen_indices: HashSet<usize> = HashSet::new();
    for (i, page) in pages {
        assert!(i < QuickRow::QUICK_PAGES, "{i}");
        assert!(seen_indices.insert(i), "page index {i} used twice");
        let row = page[0];
        assert_eq!(row.page_index(), i, "{row:?}");
        for &row in page {
            assert_eq!(row.page_index(), i, "{row:?}");
            assert_eq!(row.page_title(Language::ZhCn), titles[i], "{row:?}");
        }
        assert!(
            seen_titles.insert(titles[i]),
            "two pages share title {}",
            titles[i]
        );
    }
    assert_eq!(titles.len(), QuickRow::QUICK_PAGES);
}

#[test]
fn the_game_page_fits_the_window_without_scrolling() {
    assert!(
        QuickRow::GAME.len() <= 8,
        "GAME would scroll; move a row to a subpage instead"
    );
}
