//! The screen overlay (bezel) uploaded from the Web settings page.
//!
//! The card ships with a set of aspect-matched overlays under
//! `System/linkSlot/assets/bezels`; a file uploaded here lives in
//! `linkSlot/Bezel/` and takes precedence over them.  The frontend picks the
//! overlay by aspect at boot, so a restart applies the new one.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::web::http::{Request, Response};
use crate::web::util::png_size;
use crate::web::Shared;

pub const DIR_REL: &str = "linkSlot/Bezel";

fn user_files(shared: &Shared) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(shared.root.join(DIR_REL)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && !slot_store::is_hidden(path))
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        })
        .collect();
    files.sort();
    files
}

/// The file the frontend would use, with the size encoded in its stem.
fn configured(shared: &Shared) -> Option<(PathBuf, u32, u32)> {
    user_files(shared).into_iter().find_map(|path| {
        let (width, height) = {
            let stem = path.file_stem()?.to_str()?;
            let (width, height) = stem.split_once('x')?;
            (width.parse::<u32>().ok()?, height.parse::<u32>().ok()?)
        };
        Some((path, width, height))
    })
}

fn relative(shared: &Shared, path: &Path) -> String {
    path.strip_prefix(&shared.root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(crate) fn info(shared: &Shared, _request: &Request) -> Response {
    let value = match configured(shared) {
        Some((path, width, height)) => json!({
            "configured": true,
            "width": width,
            "height": height,
            "path": relative(shared, &path),
        }),
        None => json!({ "configured": false }),
    };
    Response::json(200, value)
}

pub(crate) fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if request.body.is_empty() {
            return Err(Response::error(400, "遮罩图为空"));
        }
        if request.body.len() > shared.upload_limit() {
            let mb = (shared.upload_limit() / (1024 * 1024)).max(1);
            return Err(Response::error(413, format!("遮罩图超过 {mb}MB 上限")));
        }
        let (width, height) = png_size(&request.body)
            .ok_or_else(|| Response::error(400, "遮罩图只支持 PNG"))?;
        // The frontend picks an overlay whose aspect matches the panel; with the
        // v1.2.0 canvases that is 4:3 (640×480 / 720×540 / 960×720) or 1:1
        // (720×720).  Accept exactly what the picker would use.
        let ratio_ok = u64::from(width) * 3 == u64::from(height) * 4
            || u64::from(width) == u64::from(height);
        if !ratio_ok {
            return Err(Response::error(
                400,
                "遮罩图必须是 4:3 或 1:1，例如 640×480、960×720、720×720",
            ));
        }
        let dir = shared.root.join(DIR_REL);
        std::fs::create_dir_all(&dir)
            .map_err(|error| Response::error(500, format!("创建遮罩目录失败：{error}")))?;
        let temp = dir.join("upload.png");
        std::fs::write(&temp, &request.body)
            .map_err(|error| Response::error(500, format!("写入遮罩失败：{error}")))?;
        // Decode once before replacing the live file, so a malformed image
        // cannot leave the handheld with a broken overlay.
        if slot_ui::bezel_face(&temp, width, height).is_none() {
            let _ = std::fs::remove_file(&temp);
            return Err(Response::error(400, "遮罩图无法解码"));
        }
        let target = dir.join(format!("{width}x{height}.png"));
        std::fs::rename(&temp, &target)
            .map_err(|error| Response::error(500, format!("保存遮罩失败：{error}")))?;
        for old in user_files(shared) {
            if old != target {
                let _ = std::fs::remove_file(&old);
            }
        }
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "configured": true,
                "width": width,
                "height": height,
                "path": relative(shared, &target),
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn delete(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        for path in user_files(shared) {
            if let Err(error) = std::fs::remove_file(&path) {
                return Err(Response::error(500, format!("删除遮罩失败：{error}")));
            }
        }
        Ok(Response::json(200, json!({ "ok": true, "configured": false })))
    })();
    handled.unwrap_or_else(|response| response)
}
