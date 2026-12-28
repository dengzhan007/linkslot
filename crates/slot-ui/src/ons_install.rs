//! Full-screen progress modal for extracting an ONS `.zip` into `Games/ONS`.

use crate::canvas::{out_h, out_w};
use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;
use slot_i18n::Language;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnsInstallView {
    pub stem: String,
    pub phase: &'static str,
    pub fraction: f32,
    pub message: String,
    pub error: Option<String>,
    pub cancelling: bool,
    pub can_cancel: bool,
    pub retryable: bool,
    pub started_ms: u64,
}

fn key(lang: Language, name: &'static str, fallback: &'static str) -> &'static str {
    let text = slot_i18n::t(lang, name);
    if text.is_empty() || text == name {
        fallback
    } else {
        text
    }
}

pub fn face(view: &OnsInstallView, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), [0, 0, 0, 0]);
    kb::fill(
        &mut face,
        0.0,
        0.0,
        out_w() as f32,
        out_h() as f32,
        [0, 0, 0, 184],
    );
    let card_w = 640.0;
    let card_h = 360.0;
    let x = ((out_w() as f32 - card_w) / 2.0).round();
    let y = ((out_h() as f32 - card_h) / 2.0).round();
    sw::fill_round(
        &mut face,
        x,
        y,
        card_w,
        card_h,
        sw::DIALOG_RADIUS,
        sw::surface_border(),
    );
    sw::fill_round(
        &mut face,
        x + 1.0,
        y + 1.0,
        card_w - 2.0,
        card_h - 2.0,
        (sw::DIALOG_RADIUS - 1.0).max(0.0),
        sw::surface(),
    );
    let title = key(lang, "device.app.ons.install.title", "安装 ONS 游戏");
    kb::draw_left(
        &mut face,
        title,
        26.0,
        16.0,
        card_w - 64.0,
        x + 32.0,
        y + 22.0,
        40.0,
        sw::ink(),
    );
    kb::draw_left(
        &mut face,
        &view.stem,
        17.0,
        11.0,
        card_w - 64.0,
        x + 32.0,
        y + 73.0,
        28.0,
        sw::ink_dim(),
    );
    if let Some(error) = &view.error {
        kb::draw_wrapped(
            &mut face,
            error,
            17.0,
            14.0,
            x + 32.0,
            y + 116.0,
            card_w - 64.0,
            110.0,
            4,
            [255, 138, 128],
        );
        let hint = if view.retryable {
            key(lang, "device.app.ons.install.retry", "A 重试   B 返回")
        } else {
            key(lang, "device.app.ons.install.back", "B 返回")
        };
        kb::draw_left(
            &mut face,
            hint,
            15.0,
            10.0,
            card_w - 64.0,
            x + 32.0,
            y + card_h - 48.0,
            24.0,
            sw::ink_dim(),
        );
        return face;
    }
    let phase = match view.phase {
        "extract" => key(lang, "device.app.ons.install.extract", "解压游戏资源…"),
        "verify" => key(lang, "device.app.ons.install.verify", "校验安装文件…"),
        "commit" => key(lang, "device.app.ons.install.commit", "完成安装…"),
        "done" => key(lang, "device.app.ons.install.done", "安装完成"),
        _ => key(lang, "device.app.ons.install.inspect", "检查压缩包…"),
    };
    kb::draw_left(
        &mut face,
        phase,
        18.0,
        12.0,
        card_w - 64.0,
        x + 32.0,
        y + 122.0,
        30.0,
        sw::ink(),
    );
    // Track + fill.
    let track_x = x + 32.0;
    let track_y = y + 174.0;
    let track_w = card_w - 64.0;
    let track_h = 14.0;
    let accent = sw::accent();
    sw::fill_round(
        &mut face,
        track_x,
        track_y,
        track_w,
        track_h,
        track_h / 2.0,
        [46, 48, 56, 255],
    );
    let fraction = if view.fraction.is_finite() {
        view.fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if fraction > 0.0 {
        let fill_w = (track_w * fraction).max(track_h);
        sw::fill_round(
            &mut face,
            track_x,
            track_y,
            fill_w.min(track_w),
            track_h,
            track_h / 2.0,
            [accent[0], accent[1], accent[2], 255],
        );
    }
    let percent = format!("{}%", (fraction * 100.0).round() as u32);
    kb::draw_left(
        &mut face,
        &percent,
        14.0,
        10.0,
        80.0,
        x + card_w - 32.0 - 60.0,
        y + 196.0,
        22.0,
        sw::ink_dim(),
    );
    let message = if view.cancelling {
        key(lang, "device.app.ons.install.cancelling", "正在取消安装…")
    } else if !view.message.is_empty() {
        view.message.as_str()
    } else {
        ""
    };
    kb::draw_left(
        &mut face,
        message,
        15.0,
        10.0,
        card_w - 64.0,
        x + 32.0,
        y + 228.0,
        24.0,
        sw::ink_dim(),
    );
    if view.can_cancel && !view.cancelling {
        kb::draw_left(
            &mut face,
            key(lang, "device.app.ons.install.cancel", "长按 B 取消"),
            14.0,
            10.0,
            card_w - 64.0,
            x + 32.0,
            y + card_h - 48.0,
            24.0,
            sw::ink_dim(),
        );
    }
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_face_renders_progress_and_error() {
        let view = OnsInstallView {
            stem: "CLANNAD".into(),
            phase: "extract",
            fraction: 0.42,
            message: "已解压 100 MB / 240 MB".into(),
            error: None,
            cancelling: false,
            can_cancel: true,
            retryable: false,
            started_ms: 0,
        };
        let rendered = face(&view, Language::ZhCn);
        assert_eq!(rendered.w, out_w());
        assert_eq!(rendered.h, out_h());
        let error = OnsInstallView {
            error: Some("空间不足".into()),
            retryable: true,
            ..view
        };
        let _ = face(&error, Language::ZhCn);
    }
}