//! Per-machine screen masks uploaded from the Web settings page.
//!
//! The handheld's 画面 → 遮罩 page lists `Overlay/<machine>/*.png` and the
//! player cycles through them per machine; this module writes into the same
//! directories, so a mask composed in the browser is selectable on the device
//! without a restart (`App::refresh_masks` rescans when the page opens).
//!
//! A mask is drawn over the whole canvas at exactly the canvas size, so the
//! page composes it at that size and the upload is refused unless the PNG
//! matches.  Everything about placement (scale, offset) is baked into the PNG
//! by the browser; the device keeps drawing one image, unchanged.
//!
//! 街机 / NeoGeo 和六台内置主机一样能写，但目录只在装了平台包时才有意义
//! （`platform_packs::active`）——没装包的卡设备端根本扫不到这两台，Web 端
//! 也就不该收它的上传，和 `/api/masks` 列出的机种保持同一道门。

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::web::http::{self, Request, Response};
use crate::web::util::png_size;
use crate::web::Shared;

pub const DIR_REL: &str = "Overlay";

/// Every machine the 遮罩 page can show, in the same order the handheld lists
/// them (the two appended rows last).  The id is also the directory name below
/// `Overlay/`.
pub const PLATFORMS: [&str; 6] = ["FC", "GB", "GBC", "SFC", "GBA", "MD"];

/// 只有装了街机平台包才列出来、也才能写的机种（与 `platform_packs::HOSTED`
/// 同序）。目录名与设备端 `App::mask_dir` 一致。
pub const HOSTED: [(&str, slot_model::Platform); 2] =
    [("ARCADE", slot_model::Platform::Arcade), ("NEOGEO", slot_model::Platform::Neogeo)];

/// A mask name with its extension, safe to append to a machine directory.
///
/// The device lists these names in a menu row, so CJK is welcome; what a name
/// may not do is escape `Overlay/<machine>/` or break a FAT directory entry.
fn clean_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 96 {
        return None;
    }
    // A browser sends a bare file name, but a hand-written request must not be
    // able to walk out of the directory or write a hidden file.
    let name = trimmed.rsplit(['/', '\\']).next()?;
    if name.is_empty() || name.starts_with('.') {
        return None;
    }
    if name
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return None;
    }
    // `to_ascii_lowercase` keeps the byte length, so the slice below is always
    // on a char boundary even when the name is CJK.
    let stem = match name.to_ascii_lowercase().strip_suffix(".png") {
        Some(_) => &name[..name.len() - 4],
        None => name,
    };
    if stem.is_empty() || stem == "." || stem == ".." {
        return None;
    }
    Some(format!("{stem}.png"))
}

/// The canonical id for `platform`, with its directory below `Overlay/`.
///
/// 街机 / NeoGeo 返回 `None` 时还可能是"平台包没装"，[`machine_of`] 会把这
/// 两种情况分开报。
fn machine(shared: &Shared, platform: &str) -> Option<(&'static str, PathBuf)> {
    let wanted = platform.trim();
    let id = PLATFORMS
        .iter()
        .copied()
        .find(|id| id.eq_ignore_ascii_case(wanted))
        .or_else(|| {
            HOSTED
                .iter()
                .find(|(id, machine)| {
                    id.eq_ignore_ascii_case(wanted)
                        && slot_store::platform_packs::active(&shared.root, *machine)
                })
                .map(|(id, _)| *id)
        })?;
    Some((id, shared.root.join(DIR_REL).join(id)))
}

/// 写接口用的机种解析：认得的机种给出目录，否则给一条能直接显示的错误。
fn machine_of(shared: &Shared, platform: &str) -> Result<(&'static str, PathBuf), Response> {
    if let Some(found) = machine(shared, platform) {
        return Ok(found);
    }
    let wanted = platform.trim();
    let hosted = HOSTED.iter().any(|(id, _)| id.eq_ignore_ascii_case(wanted));
    Err(Response::error(
        400,
        if hosted {
            "未安装街机平台包"
        } else {
            "不支持的机种"
        },
    ))
}

/// The masks in one machine's directory, sorted the way the device sorts them.
fn files(dir: &std::path::Path) -> Vec<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut masks: Vec<(String, u64)> = entries
        .flatten()
        .filter(|entry| entry.path().is_file() && !slot_store::is_hidden(&entry.path()))
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            if !name.to_ascii_lowercase().ends_with(".png") {
                return None;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            Some((name, size))
        })
        .collect();
    masks.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    masks
}

/// The stored choice for `platform`; `None` is 无, empty is the legacy "first".
fn stored<'a>(state: &'a slot_store::SlotState, platform: &str) -> Option<&'a str> {
    let chosen = match platform {
        "GBA" => &state.gba_mask,
        "GB" => &state.gb_mask,
        "GBC" => &state.gbc_mask,
        "FC" => &state.fc_mask,
        "SFC" => &state.sfc_mask,
        "MD" => &state.md_mask,
        "ARCADE" => &state.arcade_mask,
        "NEOGEO" => &state.neogeo_mask,
        _ => return None,
    };
    chosen.as_deref()
}

/// The name the handheld would actually draw, resolved against the card.
fn effective<'a>(state: &slot_store::SlotState, platform: &str, masks: &'a [(String, u64)]) -> Option<&'a str> {
    match stored(state, platform) {
        Some("") => masks.first().map(|(name, _)| name.as_str()),
        Some(name) => masks
            .iter()
            .find(|(file, _)| file.eq_ignore_ascii_case(name))
            .map(|(file, _)| file.as_str()),
        None => None,
    }
}

pub(crate) fn list(shared: &Shared, _request: &Request) -> Response {
    let state = slot_store::read_slot_state(&shared.root);
    // 预览里那块"游戏画面"按实机同一套规则算：画幅、主机画面比例（4:3 / 8:7）
    // 和整数倍都在服务端定下来，浏览器只负责画——以前 Web 端自己写死比例表，
    // FC 按 8:7 画虚线、实机按 4:3 出画面，遮罩就对不上了。
    // 画布就按 Web 端拿到的那块尺寸算（预览也是这么大的），画幅按比例推断；
    // 认不出比例时退回 Wide，和实机选画布的兜底一致。
    let canvas = crate::geometry::Class::of_panel(shared.canvas)
        .map(|class| crate::geometry::Canvas::new(shared.canvas.0, shared.canvas.1, class))
        .unwrap_or(crate::geometry::Canvas::WIDE);
    let aspect = crate::picture_aspect::read(&shared.root);
    let platforms: Vec<&str> = PLATFORMS
        .iter()
        .copied()
        .chain(
            HOSTED
                .iter()
                .filter(|(_, machine)| slot_store::platform_packs::active(&shared.root, *machine))
                .map(|(id, _)| *id),
        )
        .collect();
    let rows: Vec<Value> = platforms
        .iter()
        .map(|platform| {
            let masks = files(&shared.root.join(DIR_REL).join(platform));
            let chosen = effective(&state, platform, &masks);
            let game = platform_of(platform).map(|machine| {
                let (x, y, w, h) = crate::geometry::machine_picture_rect(canvas, machine, aspect);
                json!({ "x": x, "y": y, "w": w, "h": h })
            });
            json!({
                "platform": platform,
                "dir": format!("{DIR_REL}/{platform}"),
                "game": game,
                "masks": masks
                    .iter()
                    .map(|(name, size)| json!({ "name": name, "size": size }))
                    .collect::<Vec<Value>>(),
                "selected": chosen,
            })
        })
        .collect();
    Response::json(
        200,
        json!({
            "canvas": { "width": shared.canvas.0, "height": shared.canvas.1 },
            "platforms": rows,
        }),
    )
}

/// `PLATFORMS` 的目录名 → 机种。
fn platform_of(id: &str) -> Option<slot_model::Platform> {
    use slot_model::Platform;
    Some(match id {
        "FC" => Platform::Fc,
        "GB" => Platform::Gb,
        "GBC" => Platform::Gbc,
        "SFC" => Platform::Sfc,
        "GBA" => Platform::Gba,
        "MD" => Platform::Md,
        "ARCADE" => Platform::Arcade,
        "NEOGEO" => Platform::Neogeo,
        _ => return None,
    })
}

pub(crate) fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let platform = http::query_param(request, "platform")
            .map_err(|error| Response::error(error.status, error.message))?
            .ok_or_else(|| Response::error(400, "缺少机种参数"))?;
        let (id, dir) = machine_of(shared, &platform)?;
        let raw = http::query_param(request, "name")
            .map_err(|error| Response::error(error.status, error.message))?
            .ok_or_else(|| Response::error(400, "缺少遮罩名"))?;
        let name = clean_name(&raw).ok_or_else(|| Response::error(400, "遮罩名不可用"))?;
        if request.body.is_empty() {
            return Err(Response::error(400, "遮罩图为空"));
        }
        if request.body.len() > shared.upload_limit() {
            let mb = (shared.upload_limit() / (1024 * 1024)).max(1);
            return Err(Response::error(413, format!("遮罩图超过 {mb}MB 上限")));
        }
        let (width, height) =
            png_size(&request.body).ok_or_else(|| Response::error(400, "遮罩图只支持 PNG"))?;
        if (width, height) != shared.canvas {
            return Err(Response::error(
                400,
                format!(
                    "遮罩图必须是当前画布 {}×{}（收到 {width}×{height}）",
                    shared.canvas.0, shared.canvas.1
                ),
            ));
        }
        std::fs::create_dir_all(&dir)
            .map_err(|error| Response::error(500, format!("创建遮罩目录失败：{error}")))?;
        let temp = dir.join(".upload.png");
        std::fs::write(&temp, &request.body)
            .map_err(|error| Response::error(500, format!("写入遮罩失败：{error}")))?;
        // Decode once before it can be selected, so a malformed PNG cannot
        // leave the handheld with a mask that draws nothing.
        if crate::image::cover(&temp, width, height).is_none() {
            let _ = std::fs::remove_file(&temp);
            return Err(Response::error(400, "遮罩图无法解码"));
        }
        let target = dir.join(&name);
        std::fs::rename(&temp, &target)
            .map_err(|error| Response::error(500, format!("保存遮罩失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "platform": id,
                "name": name,
                "path": format!("{DIR_REL}/{id}/{name}"),
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn delete(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let platform = http::json_string(&value, "platform")
            .ok_or_else(|| Response::error(400, "缺少机种参数"))?;
        let (id, dir) = machine_of(shared, &platform)?;
        let raw = http::json_string(&value, "name")
            .ok_or_else(|| Response::error(400, "缺少遮罩名"))?;
        let name = clean_name(&raw).ok_or_else(|| Response::error(400, "遮罩名不可用"))?;
        match std::fs::remove_file(dir.join(&name)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(Response::error(500, format!("删除遮罩失败：{error}"))),
        }
        Ok(Response::json(200, json!({ "ok": true, "platform": id, "name": name })))
    })();
    handled.unwrap_or_else(|response| response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_their_path_and_gain_an_extension() {
        assert_eq!(clean_name("GBA01.png").as_deref(), Some("GBA01.png"));
        assert_eq!(clean_name("  中文遮罩  ").as_deref(), Some("中文遮罩.png"));
        assert_eq!(
            clean_name("../../etc/passwd").as_deref(),
            Some("passwd.png")
        );
        assert_eq!(clean_name("C:\\cards\\X.PNG").as_deref(), Some("X.png"));
    }

    #[test]
    fn unusable_names_are_refused() {
        assert_eq!(clean_name(""), None);
        assert_eq!(clean_name("   "), None);
        assert_eq!(clean_name("."), None);
        assert_eq!(clean_name(".."), None);
        assert_eq!(clean_name(".hidden.png"), None);
        assert_eq!(clean_name("bad:name.png"), None);
        assert_eq!(clean_name("bad?name.png"), None);
        assert_eq!(clean_name("a\u{7}b.png"), None);
        assert_eq!(clean_name(&"x".repeat(100)), None);
    }

    #[test]
    fn platforms_are_matched_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::new(dir.path().to_path_buf(), "127.0.0.1", 8080, (640, 480));
        assert_eq!(
            machine(&shared, "gba").unwrap(),
            ("GBA", dir.path().join("Overlay").join("GBA"))
        );
        assert!(machine(&shared, "md").is_some());
        // 街机 / NeoGeo 只有装了平台包才能写，没装时和 `/api/masks` 一样不出现。
        assert!(machine(&shared, "arcade").is_none());
        assert!(machine_of(&shared, "arcade").is_err());
    }

    #[test]
    fn hosted_machines_accept_the_pack_directories() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::new(dir.path().to_path_buf(), "127.0.0.1", 8080, (640, 480));
        install_arcade_pack(dir.path());
        assert_eq!(
            machine(&shared, "arcade").unwrap(),
            ("ARCADE", dir.path().join("Overlay").join("ARCADE"))
        );
        assert_eq!(
            machine_of(&shared, "NeoGeo").unwrap(),
            ("NEOGEO", dir.path().join("Overlay").join("NEOGEO"))
        );
        // 不认识的机种仍然拒绝，不会因为街机分支放宽而误收。
        assert!(machine_of(&shared, "SNES").is_err());
    }

    /// 一份最小的街机平台包记录：`kind=platform` 点名两台机种，核心真在卡上。
    fn install_arcade_pack(root: &std::path::Path) {
        let record = root.join("linkSlot/Config/packs");
        std::fs::create_dir_all(&record).unwrap();
        std::fs::write(
            record.join("installed.json"),
            br#"[{"id":"arcade-neogeo","kind":"platform","name":"Arcade","version":"1.0.0",
                 "installed_at":1700000000,"platforms":["arcade","neogeo"],"cores":["fbneo"],"files":[]}]"#,
        )
        .unwrap();
        let core = root.join("System/linkSlot/cores/fbneo/fbneo_libretro.so");
        std::fs::create_dir_all(core.parent().unwrap()).unwrap();
        std::fs::write(core, b"\x7fELF fake").unwrap();
    }

    #[test]
    fn files_are_sorted_case_insensitively_and_png_only() {
        let dir = tempfile::tempdir().unwrap();
        let masks = dir.path().join("Overlay").join("FC");
        std::fs::create_dir_all(&masks).unwrap();
        for name in ["b.png", "A.png", "notes.txt", ".hidden.png"] {
            std::fs::write(masks.join(name), b"x").unwrap();
        }
        let listed: Vec<String> = files(&masks).into_iter().map(|(name, _)| name).collect();
        assert_eq!(listed, vec!["A.png", "b.png"]);
    }

    #[test]
    fn the_saved_choice_resolves_to_a_file_on_the_card() {
        let masks = vec![("GBA01.png".to_string(), 1), ("GBA02.png".to_string(), 1)];
        let mut state = slot_store::SlotState::default();
        assert_eq!(effective(&state, "GBA", &masks), None);
        state.gba_mask = Some(String::new());
        assert_eq!(effective(&state, "GBA", &masks), Some("GBA01.png"));
        state.gba_mask = Some("gba02.PNG".to_string());
        assert_eq!(effective(&state, "GBA", &masks), Some("GBA02.png"));
        // A file the card no longer has is not reported as active.
        state.gba_mask = Some("gone.png".to_string());
        assert_eq!(effective(&state, "GBA", &masks), None);
    }
}
