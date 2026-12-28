//! 截图的 Web 接口：列表、原图、缩略图、删除。
//!
//! 布局（写盘由 `crate::shot` 负责）：
//!
//! ```text
//! Screenshots/<机种>/<stem>/<stamp>.png              整屏原图（公共区）
//! linkSlot/Metadata/shots/<机种>/<stem>/<stamp>.png  半尺寸缩略图（私有缓存）
//! ```
//!
//! 页面拿到的路径一律是相对卡根的 `Screenshots/…`；缩略图接口收同一个路径，
//! 自己映射到缓存目录，所以前端只记一套路径。缓存丢了就退 404，页面回退加载
//! 原图——缩略图永远只是缓存，不是真相。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::web::api::guard_write;
use crate::web::http::{self, Request, Response};
use crate::web::paths;
use crate::web::util;
use crate::web::Shared;

/// 一次列表最多给多少组/多少张：卡里几千张时，手机页面不该被 JSON 拖死。
const MAX_GROUPS: usize = 400;
const MAX_SHOTS: usize = 4000;
/// 一次删除最多几条。
const MAX_DELETE: usize = 200;
/// 单张上限：别的工具塞进来的大图不该把服务的内存吃满。
const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// 文件名唯一、内容不会变，所以浏览器可以一直缓存。
const CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

struct Shot {
    name: String,
    rel: String,
    stamp: String,
    size: u64,
    mtime: u64,
}

struct Group {
    platform: String,
    game: String,
    shots: Vec<Shot>,
}

/// `GET /api/shots`：按 机种/游戏 分组的截图列表。
pub(super) fn list(shared: &Shared, _request: &Request) -> Response {
    let (groups, truncated) = scan(&shared.root);
    let mut total = 0usize;
    let mut bytes = 0u64;
    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let group_bytes: u64 = group.shots.iter().map(|shot| shot.size).sum();
        total += group.shots.len();
        bytes += group_bytes;
        let latest = group
            .shots
            .first()
            .map(|shot| shot.stamp.clone())
            .unwrap_or_default();
        let shots: Vec<Value> = group
            .shots
            .iter()
            .map(|shot| {
                json!({
                    "name": shot.name,
                    "path": shot.rel,
                    "stamp": shot.stamp,
                    "size": shot.size,
                    "mtime": shot.mtime,
                    "url": format!("/api/shots/file?path={}", util::encode_query(&shot.rel)),
                    "thumb": format!("/api/shots/thumb?path={}", util::encode_query(&shot.rel)),
                })
            })
            .collect();
        out.push(json!({
            "platform": group.platform,
            "game": group.game,
            "count": shots.len(),
            "bytes": group_bytes,
            "latest": latest,
            "shots": shots,
        }));
    }
    Response::json(
        200,
        json!({
            "total": total,
            "bytes": bytes,
            "truncated": truncated,
            "groups": out,
        }),
    )
}

/// `GET /api/shots/file?path=Screenshots/…`：整屏原图。
pub(super) fn file(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let safe = requested_path(request)?;
        let path = paths::resolve_read(&shared.root, &safe)
            .map_err(|error| Response::error(error.status, error.message))?;
        Ok(serve_png(&path, request))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `GET /api/shots/thumb?path=Screenshots/…`：半尺寸缩略图（缓存）。
pub(super) fn thumb(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let safe = requested_path(request)?;
        // 先确认原图在：缓存可能落后于手删，路径也必须先过校验。
        paths::resolve_read(&shared.root, &safe)
            .map_err(|error| Response::error(error.status, error.message))?;
        let Some(path) = thumb_path(&shared.root, &safe.rel) else {
            return Err(Response::error(404, "没有缩略图"));
        };
        if !path.is_file() {
            // 缓存没生成或已删：页面会回退加载原图。
            return Err(Response::error(404, "没有缩略图"));
        }
        Ok(serve_png(&path, request))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `POST /api/shots/delete`：批量删图，单条失败不影响其它条。
pub(super) fn delete(shared: &Shared, request: &Request) -> Response {
    if let Err(response) = guard_write(shared, request) {
        return response;
    }
    let body = match http::json_body(request) {
        Ok(body) => body,
        Err(error) => return Response::error(error.status, error.message),
    };
    let Some(items) = body.get("paths").and_then(Value::as_array) else {
        return Response::error(400, "缺少 paths 参数");
    };
    if items.len() > MAX_DELETE {
        return Response::error(413, "一次最多删除 200 张截图");
    }

    let mut deleted = 0u32;
    let mut failed = Vec::new();
    for item in items {
        let Some(raw) = item.as_str() else {
            failed.push(json!({ "path": item, "error": "路径不是字符串" }));
            continue;
        };
        match remove_one(&shared.root, raw) {
            Ok(()) => deleted += 1,
            Err(error) => failed.push(json!({ "path": raw, "error": error })),
        }
    }
    Response::json(200, json!({ "deleted": deleted, "failed": failed }))
}

fn remove_one(root: &Path, raw: &str) -> Result<(), String> {
    let safe = paths::validate_shot(raw).map_err(|error| error.message)?;
    let path = paths::resolve_read(root, &safe).map_err(|error| error.message)?;
    std::fs::remove_file(&path).map_err(|error| format!("删除失败：{error}"))?;
    if let Some(thumb) = thumb_path(root, &safe.rel) {
        let _ = std::fs::remove_file(thumb);
    }
    prune_empty_dirs(root, &safe.rel);
    Ok(())
}

fn requested_path(request: &Request) -> Result<paths::SafePath, Response> {
    let raw = http::query_param(request, "path")
        .map_err(|error| Response::error(error.status, error.message))?
        .ok_or_else(|| Response::error(400, "缺少 path 参数"))?;
    paths::validate_shot(&raw).map_err(|error| Response::error(error.status, error.message))
}

/// `Screenshots/<机种>/<游戏>/<文件>` → 缓存里的同名文件。
fn thumb_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let rest = rel.strip_prefix(crate::shot::DIR)?.trim_start_matches('/');
    (!rest.is_empty()).then(|| root.join(crate::shot::THUMB_DIR).join(rest))
}

/// 删干净之后把空掉的游戏目录/机种目录也收走，卡上不剩一堆空壳。
fn prune_empty_dirs(root: &Path, rel: &str) {
    let segments: Vec<&str> = rel.split('/').filter(|part| !part.is_empty()).collect();
    if segments.len() < 4 {
        return;
    }
    let platform = root.join(segments[0]).join(segments[1]);
    let game = platform.join(segments[2]);
    let _ = std::fs::remove_dir(&game);
    let _ = std::fs::remove_dir(&platform);
    // 缩略图缓存跟着清。
    let cache_platform = root.join(crate::shot::THUMB_DIR).join(segments[1]);
    let _ = std::fs::remove_dir(cache_platform.join(segments[2]));
    let _ = std::fs::remove_dir(&cache_platform);
}

/// ETag/304 + 有界读取，原图和缩略图共用。
fn serve_png(path: &Path, request: &Request) -> Response {
    let Ok(metadata) = std::fs::metadata(path) else {
        return Response::error(404, "截图不存在");
    };
    if !metadata.is_file() {
        return Response::error(404, "截图不存在");
    }
    if metadata.len() > MAX_BYTES {
        return Response::error(413, "截图文件过大");
    }
    let etag = format!("\"{}-{}\"", metadata.len(), util::mtime_secs(&metadata));
    if request
        .header("if-none-match")
        .is_some_and(|value| value == etag)
    {
        return Response::new(304, "image/png", Vec::new())
            .with_header("ETag", etag)
            .with_header("Cache-Control", CACHE_CONTROL);
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Response::error(500, "读取截图失败");
    };
    Response::new(200, "image/png", bytes)
        .with_header("ETag", etag)
        .with_header("Cache-Control", CACHE_CONTROL)
}

/// 走一遍 `Screenshots/<机种>/<游戏>/`，返回按「最新」排好序的分组。
fn scan(root: &Path) -> (Vec<Group>, bool) {
    let mut groups = Vec::new();
    let mut shots = 0usize;
    let mut truncated = false;
    for (platform, platform_dir) in read_dirs(&root.join(crate::shot::DIR)) {
        for (game, game_dir) in read_dirs(&platform_dir) {
            let mut entries: Vec<Shot> = Vec::new();
            for (name, size, mtime) in read_pngs(&game_dir) {
                // `read_pngs` 只放过以 .png 结尾的名字，长度至少是 4。
                let stamp = name[..name.len() - 4].to_string();
                let rel = format!("{}/{platform}/{game}/{name}", crate::shot::DIR);
                entries.push(Shot {
                    name,
                    rel,
                    stamp,
                    size,
                    mtime,
                });
            }
            if entries.is_empty() {
                continue;
            }
            // 文件名就是时间序：倒序 = 最新在前。
            entries.sort_by(|left, right| right.stamp.cmp(&left.stamp));
            shots += entries.len();
            if shots > MAX_SHOTS || groups.len() >= MAX_GROUPS {
                truncated = true;
                break;
            }
            groups.push(Group {
                platform: platform.clone(),
                game,
                shots: entries,
            });
        }
        if truncated {
            break;
        }
    }
    groups.sort_by(|left, right| {
        let left_latest = left.shots.first().map(|shot| &shot.stamp);
        let right_latest = right.shots.first().map(|shot| &shot.stamp);
        right_latest
            .cmp(&left_latest)
            .then_with(|| left.platform.cmp(&right.platform))
            .then_with(|| left.game.cmp(&right.game))
    });
    (groups, truncated)
}

fn read_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            (!name.starts_with('.')).then(|| (name, entry.path()))
        })
        .collect();
    out.sort_by(|left, right| left.0.cmp(&right.0));
    out
}

fn read_pngs(dir: &Path) -> Vec<(String, u64, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, u64, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            if !name.to_ascii_lowercase().ends_with(".png") || name.starts_with('.') {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            Some((name, metadata.len(), util::mtime_secs(&metadata)))
        })
        .collect();
    out.sort_by(|left, right| left.0.cmp(&right.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot_file(root: &Path, platform: &str, game: &str, name: &str) -> PathBuf {
        let path = root
            .join(crate::shot::DIR)
            .join(platform)
            .join(game)
            .join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        path
    }

    #[test]
    fn scans_by_platform_and_game_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        shot_file(dir.path(), "GBA", "Emerald", "2026-12-13_22-31-05.png");
        shot_file(dir.path(), "GBA", "Emerald", "2026-12-13_22-35-05.png");
        shot_file(dir.path(), "FC", "Contra", "2026-12-12_10-00-00.png");
        // 不是 PNG 的文件不进列表。
        let stray = dir.path().join(crate::shot::DIR).join("GBA/Emerald/notes.txt");
        std::fs::write(stray, b"x").unwrap();

        let (groups, truncated) = scan(dir.path());
        assert!(!truncated);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].platform, "GBA");
        assert_eq!(groups[0].shots.len(), 2);
        assert_eq!(groups[0].shots[0].stamp, "2026-12-13_22-35-05");
        assert_eq!(groups[0].shots[0].rel, "Screenshots/GBA/Emerald/2026-12-13_22-35-05.png");
        assert_eq!(groups[1].game, "Contra");
    }

    #[test]
    fn an_empty_card_is_an_empty_list_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (groups, truncated) = scan(dir.path());
        assert!(groups.is_empty());
        assert!(!truncated);
    }

    #[test]
    fn the_thumbnail_lives_under_the_private_cache() {
        let root = Path::new("/card");
        assert_eq!(
            thumb_path(root, "Screenshots/GBA/Emerald/2026-12-13_22-31-05.png"),
            Some(PathBuf::from(
                "/card/linkSlot/Metadata/shots/GBA/Emerald/2026-12-13_22-31-05.png"
            ))
        );
        assert_eq!(thumb_path(root, "Screenshots"), None);
    }
}
