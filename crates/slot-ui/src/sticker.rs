//! The Switch-style About page: linkSlot credits, the current version, the
//! machine it runs on and where the project lives.

use crate::canvas::{out_h, out_w};
use slot_gfx::{Draw, TexId};
use slot_i18n::Language;

use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

pub fn about_w() -> u32 {
    out_w()
}

pub fn about_h() -> u32 {
    out_h()
}

pub const AUTHOR: &str = "@bilibili 泡面loading";
pub const CONTRIBUTOR: &str = "@Bilibili 仲冬临沧的十一月";
pub const CRAZY_SIX: &str = "@bilibili CrazySix";
pub const QQ_LINZHONG: &str = "@QQ 林中一滴水";
/// 测试人员：帮我反复装机、跑流程的那批人。
pub const TESTER: &str = "@QQ 无聊的乌贼";
pub const THANKS: &[&str] = &[CONTRIBUTOR, CRAZY_SIX, QQ_LINZHONG, TESTER];
pub const PROJECT_URL: &str = "https://github.com/luguiyi/linkslot";
pub const PROJECT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const FREE_USE: &str = "免费使用：本软件完全免费，禁止倒卖；如为付费购买请立即退款。";

/// Which face the About screen is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AboutPage {
    #[default]
    Main,
    Thanks,
}

pub struct AboutFields<'a> {
    pub serial: &'a str,
    pub date: &'a str,
    pub dirty: bool,
    pub device: &'a str,
}

pub fn about_lines(f: &AboutFields, lang: Language) -> Vec<String> {
    vec![
        slot_i18n::t_args(lang, "device.quick.about.author", &[("author", AUTHOR)]),
        slot_i18n::t_args(
            lang,
            "device.quick.about.version",
            &[("version", PROJECT_VERSION)],
        ),
        slot_i18n::t_args(lang, "device.quick.about.device", &[("device", &f.device)]),
        slot_i18n::t(lang, "device.quick.about.free_use").to_string(),
        slot_i18n::t(lang, "device.quick.about.project_title").to_string(),
        PROJECT_URL.to_string(),
        slot_i18n::t_args(
            lang,
            "device.quick.about.build",
            &[
                ("serial", &f.serial),
                ("dirty", if f.dirty { "*" } else { "" }),
                ("date", &f.date),
            ],
        ),
    ]
}

/// The names shown after choosing `感谢名单` on the About screen.
pub fn thanks_lines(lang: Language) -> Vec<String> {
    vec![
        slot_i18n::t_args(lang, "device.quick.about.author", &[("author", AUTHOR)]),
        slot_i18n::t_args(lang, "device.quick.about.thanks_line", &[("name", CONTRIBUTOR)]),
        slot_i18n::t_args(lang, "device.quick.about.thanks_line", &[("name", CRAZY_SIX)]),
        slot_i18n::t_args(lang, "device.quick.about.thanks_line", &[("name", QQ_LINZHONG)]),
        slot_i18n::t_args(lang, "device.quick.about.tester_line", &[("name", TESTER)]),
        slot_i18n::t(lang, "device.quick.about.thanks_footer").to_string(),
    ]
}

fn fill(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, colour: [u8; 4]) {
    let x0 = x.round().max(0.0) as u32;
    let y0 = y.round().max(0.0) as u32;
    let x1 = (x + w).round().min(face.w as f32) as u32;
    let y1 = (y + h).round().min(face.h as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            let at = ((py * face.w + px) * 4) as usize;
            face.rgba[at..at + 4].copy_from_slice(&colour);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn line(
    face: &mut UndoFace,
    text: &str,
    x: f32,
    y: f32,
    width: f32,
    px: f32,
    min_px: f32,
    colour: [u8; 3],
) {
    kb::draw_left(face, text, px, min_px, width, x, y, px * 1.5, colour);
}


fn rule(face: &mut UndoFace, x: f32, y: f32, width: f32) {
    fill(face, x, y, width, 1.0, sw::surface_border());
}

/// 面板内层宽度：Wide 上 670（外框 672 减 2）。
fn panel_w() -> f32 {
    crate::layout::row_w() - 2.0
}

/// 面板内文字的可用宽度：Wide 上 632。
fn text_w() -> f32 {
    crate::layout::row_w() - 40.0
}

/// 关于/感谢页按 480 高绘制；更高画布上整页下移居中。
fn page_body_h() -> u32 {
    about_h().min(480)
}

fn centred_page(body: UndoFace) -> UndoFace {
    if body.h >= about_h() {
        return body;
    }
    let mut out = UndoFace {
        rgba: vec![0u8; (about_w() * about_h() * 4) as usize],
        w: about_w(),
        h: about_h(),
    };
    let (ow, oh) = (out.w as f32, out.h as f32);
    fill(&mut out, 0.0, 0.0, ow, oh, sw::bg());
    crate::plate::blit(
        &mut out.rgba,
        out.w,
        &body.rgba,
        body.w,
        body.h,
        0,
        crate::layout::tall_offset() as u32,
    );
    out
}

fn draw_panel(face: &mut UndoFace) {
    sw::fill_round(face, 24.0, 88.0, crate::layout::row_w(), 336.0, 12.0, sw::surface_border());
    sw::fill_round(face, 25.0, 89.0, panel_w(), 334.0, 11.0, sw::surface());
}


pub fn about_face(f: &AboutFields, lang: Language) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (about_w() * page_body_h() * 4) as usize],
        w: about_w(),
        h: page_body_h(),
    };
    let (fw, fh) = (face.w as f32, face.h as f32);
    fill(&mut face, 0.0, 0.0, fw, fh, sw::bg());
    fill(&mut face, 28.0, 40.0, about_w() as f32 - 56.0, 1.0, sw::surface_border());
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.title"),
        32.0,
        48.0,
        text_w() - 32.0,
        26.0,
        22.0,
        sw::ink(),
    );
    draw_panel(&mut face);

    // Brand.
    line(
        &mut face,
        "linkSlot",
        44.0,
        102.0,
        text_w() - 132.0,
        24.0,
        18.0,
        sw::ink(),
    );
    line(
        &mut face,
        &slot_i18n::t_args(
            lang,
            "device.quick.about.current_version",
            &[("version", PROJECT_VERSION)],
        ),
        44.0,
        136.0,
        text_w() - 132.0,
        12.0,
        9.0,
        sw::ink_dim(),
    );
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.free_use"),
        44.0,
        162.0,
        text_w(),
        10.0,
        8.0,
        sw::ink_dim(),
    );
    rule(&mut face, 44.0, 188.0, text_w());

    // Author and the actual machine name.
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.label_author"),
        44.0,
        206.0,
        74.0,
        11.0,
        8.0,
        sw::ink_dim(),
    );
    line(&mut face, AUTHOR, 128.0, 200.0, 548.0, 16.0, 12.0, sw::ink());
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.label_device"),
        44.0,
        232.0,
        74.0,
        11.0,
        8.0,
        sw::ink_dim(),
    );
    line(&mut face, f.device, 128.0, 227.0, 548.0, 11.0, 9.0, sw::ink());
    rule(&mut face, 44.0, 250.0, text_w());

    // Thanks list entry.
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.thanks_list"),
        44.0,
        270.0,
        360.0,
        16.0,
        12.0,
        sw::ink(),
    );
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.tap_a"),
        540.0,
        274.0,
        136.0,
        10.0,
        8.0,
        sw::ink_dim(),
    );
    rule(&mut face, 44.0, 292.0, text_w());

    // Where this build lives.
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.project_title"),
        44.0,
        312.0,
        text_w(),
        16.0,
        12.0,
        sw::ink(),
    );
    line(
        &mut face,
        PROJECT_URL,
        44.0,
        336.0,
        text_w(),
        11.0,
        8.0,
        sw::ink_dim(),
    );
    rule(&mut face, 44.0, 352.0, text_w());

    // Build footer and key hints.
    line(
        &mut face,
        &slot_i18n::t_args(
            lang,
            "device.quick.about.build_short",
            &[
                ("serial", f.serial),
                ("dirty", if f.dirty { "*" } else { "" }),
                ("date", f.date),
            ],
        ),
        44.0,
        402.0,
        text_w() - 132.0,
        10.0,
        8.0,
        sw::ink_dim(),
    );
    // B and M close this page: draw them as a real keycap instead of the old
    // grey pill with dim type.
    crate::plate::draw_hint_bar(
        &mut face,
        470.0,
        426.0,
        222.0,
        &[(
            crate::plate::HintCap::Key("B/M"),
            slot_i18n::t(lang, "device.quick.about.back_label"),
        )],
    );
    crate::plate::draw_hint_bar(
        &mut face,
        170.0,
        426.0,
        340.0,
        &[
            (
                crate::plate::HintCap::Key("A"),
                slot_i18n::t(lang, "device.quick.about.key_short"),
            ),
            (
                crate::plate::HintCap::Key("长按 A"),
                slot_i18n::t(lang, "device.quick.about.key_long"),
            ),
        ],
    );

    centred_page(face)
}

pub fn about_thanks_face(f: &AboutFields, lang: Language) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (about_w() * page_body_h() * 4) as usize],
        w: about_w(),
        h: page_body_h(),
    };
    let (fw, fh) = (face.w as f32, face.h as f32);
    fill(&mut face, 0.0, 0.0, fw, fh, sw::bg());
    fill(&mut face, 28.0, 40.0, about_w() as f32 - 56.0, 1.0, sw::surface_border());
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.thanks_list"),
        32.0,
        48.0,
        text_w() - 32.0,
        26.0,
        22.0,
        sw::ink(),
    );
    draw_panel(&mut face);

    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.thanks_note"),
        44.0,
        102.0,
        text_w(),
        10.0,
        8.0,
        sw::ink_dim(),
    );

    // Author.
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.label_author"),
        44.0,
        128.0,
        74.0,
        10.0,
        8.0,
        sw::ink_dim(),
    );
    line(&mut face, AUTHOR, 128.0, 122.0, 548.0, 16.0, 12.0, sw::ink());
    rule(&mut face, 44.0, 146.0, text_w());

    // Contributors.
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.label_thanks"),
        44.0,
        162.0,
        text_w(),
        16.0,
        12.0,
        sw::ink(),
    );
    line(&mut face, CONTRIBUTOR, 44.0, 192.0, text_w(), 16.0, 12.0, sw::ink());
    line(&mut face, CRAZY_SIX, 44.0, 216.0, text_w(), 16.0, 12.0, sw::ink());
    line(&mut face, QQ_LINZHONG, 44.0, 240.0, text_w(), 16.0, 12.0, sw::ink());
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.thanks_footer"),
        44.0,
        272.0,
        text_w(),
        10.0,
        8.0,
        sw::ink_dim(),
    );
    rule(&mut face, 44.0, 296.0, text_w());

    // Testers get their own labelled line under the contributors.
    line(
        &mut face,
        slot_i18n::t(lang, "device.quick.about.label_testers"),
        44.0,
        312.0,
        text_w(),
        16.0,
        12.0,
        sw::ink(),
    );
    line(&mut face, TESTER, 44.0, 342.0, text_w(), 16.0, 12.0, sw::ink());
    rule(&mut face, 44.0, 366.0, text_w());

    line(
        &mut face,
        &slot_i18n::t_args(
            lang,
            "device.quick.about.build_short",
            &[
                ("serial", f.serial),
                ("dirty", if f.dirty { "*" } else { "" }),
                ("date", f.date),
            ],
        ),
        44.0,
        402.0,
        text_w() - 132.0,
        10.0,
        8.0,
        sw::ink_dim(),
    );
    // B and M close this page: draw them as a real keycap instead of the old
    // grey pill with dim type.
    crate::plate::draw_hint_bar(
        &mut face,
        470.0,
        426.0,
        222.0,
        &[(
            crate::plate::HintCap::Key("B/M"),
            slot_i18n::t(lang, "device.quick.about.back_label"),
        )],
    );
    // Only B/M returns from this page; the right-hand key hint already says so.
    centred_page(face)
}

pub fn draw_about(face: Option<TexId>, out: &mut Vec<Draw>) {
    let Some(tex) = face else {
        return;
    };
    out.push(Draw::Tex {
        x: 0.0,
        y: 0.0,
        w: about_w() as f32,
        h: about_h() as f32,
        tex,
        alpha: 1.0,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> AboutFields<'static> {
        AboutFields {
            serial: "ABCDEF0",
            date: "2026-10-22 14:00",
            dirty: false,
            device: "Anbernic RG34XX SP",
        }
    }

    fn rgb(face: &UndoFace, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * face.w + x) * 4) as usize;
        [face.rgba[at], face.rgba[at + 1], face.rgba[at + 2]]
    }

    #[test]
    fn the_about_page_is_full_screen_and_has_the_switch_header() {
        let face = about_face(&fields(), Language::ZhCn);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        let bg = sw::bg();
        assert_eq!(rgb(&face, 10, 10), [bg[0], bg[1], bg[2]]);
        let line = sw::surface_border();
        assert_eq!(rgb(&face, 100, 40), [line[0], line[1], line[2]]);
    }

    #[test]
    fn the_about_panel_starts_below_the_page_title() {
        let bg = sw::bg();
        let border = sw::surface_border();
        for face in [
            about_face(&fields(), Language::ZhCn),
            about_thanks_face(&fields(), Language::ZhCn),
        ] {
            assert_eq!(rgb(&face, 10, 64), [bg[0], bg[1], bg[2]]);
            assert_eq!(rgb(&face, 100, 88), [border[0], border[1], border[2]]);
        }
    }

    #[test]
    fn the_required_credits_and_project_address_are_present() {
        let all = about_lines(&fields(), Language::ZhCn).join("\n");
        for expected in [
            AUTHOR,
            PROJECT_URL,
            PROJECT_VERSION,
            slot_i18n::t(Language::ZhCn, "device.quick.about.project_title"),
            slot_i18n::t(Language::ZhCn, "device.quick.about.free_use"),
            "Anbernic RG34XX SP",
        ] {
            assert!(all.contains(expected), "missing {expected:?} in {all}");
        }
        // The old upstream Slot credits are gone.
        for gone in ["原项目", "BrandonKowalski", "slot-cfw", "GPL-3.0"] {
            assert!(
                !all.contains(gone),
                "old upstream credit {gone:?} is still there"
            );
        }
    }

    #[test]
    fn the_current_version_is_shown_without_a_beta_warning() {
        let f = fields();
        let all = about_lines(&f, Language::ZhCn).join("\n");
        assert!(
            all.contains(&format!("当前项目版本：v{PROJECT_VERSION}")),
            "missing current project version in {all}"
        );
        assert!(
            !all.contains("测试版") && !all.contains("请勿随意分发"),
            "the beta warning must be gone from {all}"
        );
        assert!(
            all.contains("本机名称：Anbernic RG34XX SP"),
            "the actual device name is missing from {all}"
        );
    }

    #[test]
    fn the_free_use_notice_is_shown() {
        let all = about_lines(&fields(), Language::ZhCn).join("\n");
        assert!(all.contains(FREE_USE), "missing free-use notice in {all}");
    }

    #[test]
    fn the_thanks_page_lists_the_author_and_contributors() {
        let all = thanks_lines(Language::ZhCn).join("\n");
        for expected in [AUTHOR, CONTRIBUTOR, CRAZY_SIX, QQ_LINZHONG] {
            assert!(all.contains(expected), "missing {expected:?} in {all}");
        }
        assert!(
            !about_lines(&fields(), Language::ZhCn).join("\n").contains(CONTRIBUTOR),
            "the main About page should only keep the author"
        );
        assert!(
            !all.contains("代码贡献") && !all.contains("特别感谢："),
            "the thanks list should not separate contributor roles"
        );
        let face = about_thanks_face(&fields(), Language::ZhCn);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        let line = sw::surface_border();
        assert_eq!(rgb(&face, 100, 40), [line[0], line[1], line[2]]);
    }

    #[test]
    fn no_barcode_or_old_sticker_content_remains() {
        let all = about_lines(&fields(), Language::ZhCn).join("\n");
        for forbidden in ["AGS-102", "CODE39", "S/LOT-USA", "伊萨卡制造"] {
            assert!(!all.contains(forbidden), "stale sticker text {forbidden:?}");
        }
    }

    #[test]
    fn a_missing_build_date_does_not_panic() {
        let face = about_face(&AboutFields {
            serial: "",
            date: "",
            dirty: true,
            device: "未知设备",
        }, Language::ZhCn);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
    }
}
