//! 上传一个存档到指定的游戏。
//!
//! 页面上的「上传存档」把玩家从别处拿来的存档塞进库里已有的游戏：
//!
//! - **电池存档** → `Saves/<平台>/<stem>.sav`（与掌机自己写的那份同名，读档会先
//!   读它，再退回 `.srm`）；
//! - **即时存档** → `States/<平台>/<核心>/<stem>/<stamp>.state`。核心名必须按
//!   这张卡当前选中的核心走（换过核心的卡带存档在另一个目录里），所以用
//!   `platform_packs`/`core_for_platform` 的同一套判定。
//!
//! 目标游戏必须真的在库里：`stem` 只当作"目录里的文件名主体"用，先按机种的
//! 扩展名在 `Games/<平台>/` 里找一遍，找不到就拒绝——否则一个带 `..` 的 stem
//! 就能把文件写到卡上任意位置。

use std::path::Path;

use serde_json::json;

use crate::web::http::{self, Request, Response};
use crate::web::Shared;

/// 允许上传的存档类型。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 即时存档（`States/…/<stamp>.state`）。
    State,
    /// 电池存档（`Saves/…/<stem>.sav`）。
    Battery,
}

impl Kind {
    fn parse(raw: &str) -> Option<Kind> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "state" => Some(Kind::State),
            "sav" | "battery" => Some(Kind::Battery),
            _ => None,
        }
    }
}

/// `stem` 只允许当成"一个文件名主体"：不含分隔符、不以点开头、不含 `..`。
fn clean_stem(raw: &str) -> Option<&str> {
    let stem = raw.trim();
    if stem.is_empty() || stem.len() > 96 {
        return None;
    }
    if stem.contains(['/', '\\']) || stem.starts_with('.') || stem.contains("..") {
        return None;
    }
    Some(stem)
}

/// 在 `Games/<平台>/` 里找这张 ROM（按机种扩展名）。
///
/// 找到返回 ROM 的相对路径，找不到返回 `None`。大小写不敏感：卡是 FAT，玩家手上
/// 的文件名和库里的显示名不一定同一种大小写。
pub fn rom_path(root: &Path, platform: slot_model::Platform, stem: &str) -> Option<std::path::PathBuf> {
    let dir = root.join("Games").join(platform.dir_name());
    let entries = std::fs::read_dir(&dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.eq_ignore_ascii_case(stem) {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if platform
            .extensions()
            .iter()
            .any(|want| want.eq_ignore_ascii_case(ext))
        {
            return Some(path);
        }
    }
    None
}

pub(crate) fn upload(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if request.body.is_empty() {
            return Err(Response::error(400, "存档内容为空"));
        }
        if request.body.len() > shared.upload_limit() {
            let mb = (shared.upload_limit() / (1024 * 1024)).max(1);
            return Err(Response::error(413, format!("存档超过 {mb}MB 上限")));
        }
        let platform_raw = http::query_param(request, "platform")
            .map_err(|e| Response::error(e.status, e.message))?
            .ok_or_else(|| Response::error(400, "缺少机种"))?;
        let platform = crate::collection::platform(&platform_raw)
            .ok_or_else(|| Response::error(400, "不支持的机种"))?;
        let stem_raw = http::query_param(request, "stem")
            .map_err(|e| Response::error(e.status, e.message))?
            .ok_or_else(|| Response::error(400, "缺少游戏"))?;
        let stem = clean_stem(&stem_raw).ok_or_else(|| Response::error(400, "游戏名不合法"))?;
        let kind_raw = http::query_param(request, "kind")
            .map_err(|e| Response::error(e.status, e.message))?
            .ok_or_else(|| Response::error(400, "缺少存档类型"))?;
        let kind = Kind::parse(&kind_raw).ok_or_else(|| Response::error(400, "未知的存档类型"))?;
        if rom_path(&shared.root, platform, stem).is_none() {
            return Err(Response::error(404, "游戏库里没有这个游戏"));
        }
        match kind {
            Kind::Battery => {
                let path = battery_path(&shared.root, platform, stem);
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| Response::error(500, format!("无法创建存档目录：{e}")))?;
                }
                super::api::guard_write(shared, request)?;
                slot_store::atomic_write(&path, &request.body)
                    .map_err(|e| Response::error(500, format!("写入存档失败：{e}")))?;
                Ok(Response::json(
                    200,
                    json!({
                        "ok": true,
                        "kind": "sav",
                        "path": relative(&shared.root, &path),
                    }),
                ))
            }
            Kind::State => {
                let core = slot_store::core_for_platform(&shared.root, stem, platform);
                let dir = slot_store::state_dir(&shared.root, platform, core, stem);
                std::fs::create_dir_all(&dir)
                    .map_err(|e| Response::error(500, format!("无法创建存档目录：{e}")))?;
                // 目录里的文件必须是 `<stamp>.state`（掌机的即时存档列表按这个
                // 形状找）。时间戳跟掌机即时存档同一口径：卡里记录的本地时区下
                // 的墙钟（不是 UTC，否则在中国时区会比掌机新存的档差 8 小时），
                // 且保证排在相册已有档（含云同步回来的）后面，导入的档才是最新一条。
                let stamp = slot_store::StateRing::new(&shared.root, platform, core, stem)
                    .next_stamp(local_secs(&shared.root));
                let path = dir.join(format!("{stamp}.state"));
                super::api::guard_write(shared, request)?;
                slot_store::atomic_write(&path, &request.body)
                    .map_err(|e| Response::error(500, format!("写入存档失败：{e}")))?;
                Ok(Response::json(
                    200,
                    json!({
                        "ok": true,
                        "kind": "state",
                        "stamp": stamp,
                        "path": relative(&shared.root, &path),
                    }),
                ))
            }
        }
    })();
    match handled {
        Ok(response) => response,
        Err(response) => response,
    }
}

fn battery_path(root: &Path, platform: slot_model::Platform, stem: &str) -> std::path::PathBuf {
    root.join("Saves")
        .join(platform.dir_name())
        .join(format!("{stem}.sav"))
}

/// 卡里记录的本地墙钟秒数（UTC + `slot.state` 的时区偏移，未初始化默认 +480），
/// 与掌机存即时存档用的 `wall_secs()` 同一口径。
fn local_secs(root: &Path) -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let offset = i64::from(slot_store::read_slot_state(root).utc_offset_min);
    secs + offset * 60
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|rest| rest.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stem_may_not_walk_out_of_the_platform_directory() {
        assert_eq!(clean_stem("  Emerald "), Some("Emerald"));
        assert_eq!(clean_stem("../evil"), None);
        assert_eq!(clean_stem("a/b"), None);
        assert_eq!(clean_stem("a\\b"), None);
        assert_eq!(clean_stem(".hidden"), None);
        assert_eq!(clean_stem(""), None);
    }
}
