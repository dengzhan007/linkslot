//! `/api/apps/**`：应用卡带（`.lsa`）的列表、安装、卸载、日志与封面。
//!
//! 安装体走 [`crate::web::http::read_request_with_spools`] 的 `/api/apps/install`
//! 流式落盘路径（`linkSlot/apps/.incoming/`），[`install`] 直接从临时文件读取 ZIP，
//! 不把整包放进内存。应用运行期间 `slot` 已退出、本 helper 随之停止，所以这里
//! 只需在安装/卸载前确认 `/run/linkslot-app/` 没有存活的会话。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::web::http::{self, Method, Request, Response};
use crate::web::Shared;

/// `GET /api/apps/log` 最多返回的尾部字节数（与设计稿的 64 KB 一致）。
const LOG_TAIL_MAX: u64 = 64 * 1024;
const LOG_TAIL_DEFAULT: u64 = LOG_TAIL_MAX;
/// 应用配置页通过桥接读写单个文件的默认上限（文本或解码后的原始字节）；
/// 实际值可由 `linkSlot/Config/web.toml` 的 `app_file_max_mb` 调整。
const MAX_APP_FILE_LIST: usize = 2000;
/// 单个配置页静态资源上限（避免把大文件整个读进内存）。
const MAX_CONFIG_ASSET_BYTES: u64 = 16 * 1024 * 1024;
static APP_FILE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn max_app_file_bytes(shared: &Shared) -> usize {
    super::settings::app_file_max_bytes(&shared.root)
}

/// 正在运行（或残留）的应用会话：`session.json` 记录的进程组仍存活。
fn active_session() -> Option<slot_apps::handoff::SessionFile> {
    let session = slot_apps::handoff::SessionFile::read(&slot_apps::handoff::session_path())?;
    let pgid = session.pgid?;
    if pgid <= 0 {
        return None;
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(-pgid, 0) };
        let alive = rc == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        alive.then_some(session)
    }
    #[cfg(not(unix))]
    {
        Some(session)
    }
}

fn reject_if_running(shared: &Shared, id: Option<&str>) -> Result<(), Response> {
    let Some(session) = active_session() else {
        return Ok(());
    };
    let same = id.is_none_or(|id| id == session.app_id);
    if !same {
        return Ok(());
    }
    let _ = shared;
    Err(Response::error(
        409,
        format!("应用「{}」正在运行，弹出卡带后再试", session.app_id),
    ))
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

fn encode_url_path(path: &str) -> String {
    let mut out = String::new();
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn app_view(entry: &slot_apps::catalog::AppEntry) -> Value {
    let manifest = &entry.manifest;
    // 清单 version 只允许字母数字与 `._+-`，无需百分号编码。
    let cover = entry
        .cover
        .as_ref()
        .map(|_| format!("/api/apps/cover?id={}&v={}", entry.id, manifest.version));
    let config_url = entry.config_page.as_ref().and_then(|_| {
        manifest.config_page_rel().map(|rel| {
            format!(
                "/app-ui/{}/{}",
                entry.id,
                encode_url_path(rel.strip_prefix("web/").unwrap_or(rel))
            )
        })
    });
    json!({
        "id": entry.id,
        "name": manifest.name,
        "version": manifest.version,
        "author": manifest.author,
        "description": manifest.description,
        "permissions": manifest.permissions.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        "cover": cover,
        "has_config": entry.config_page.is_some(),
        "config_url": config_url,
        "has_data": entry.has_data,
        "compatible": entry.compatible,
        "min_app_version": manifest.min_app_version,
        "launch_budget_ms": manifest.launch_budget_ms(),
        "entry": {
            "program": manifest.entry.program,
            "args": manifest.entry.args,
        },
        "size_bytes": dir_size(&entry.dir),
        "data_bytes": dir_size(&entry.data_dir),
    })
}

/// `GET /api/apps`：已安装应用、坏清单条目与当前版本。
pub(crate) fn list(shared: &Shared, _request: &Request) -> Response {
    let catalog = slot_apps::catalog::scan(&shared.root, crate::PROJECT_VERSION);
    let apps: Vec<Value> = catalog.apps.iter().map(app_view).collect();
    let broken: Vec<Value> = catalog
        .broken
        .iter()
        .map(|item| json!({ "id": item.id, "error": item.error }))
        .collect();
    let running = active_session().map(|session| session.app_id);
    let app_file_max_mb = super::settings::app_file_mb(&shared.root);
    Response::json(
        200,
        json!({
            "apps": apps,
            "broken": broken,
            "current": crate::PROJECT_VERSION,
            "running": running,
            "app_file_max_mb": app_file_max_mb,
            "app_file_max_bytes": app_file_max_mb as usize * 1024 * 1024,
        }),
    )
}

/// `POST /api/apps/install`：body 就是 `.lsa` 本体（生产路径已在 HTTP 层落盘）。
pub(crate) fn install(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        reject_if_running(shared, None)?;
        if request.body_file.is_none() && request.body.is_empty() {
            return Err(Response::error(400, "缺少应用包内容"));
        }
        let outcome = match request.body_file.as_deref() {
            Some(path) => slot_apps::package::install_from_file(
                &shared.root,
                path,
                crate::PROJECT_VERSION,
            ),
            None => slot_apps::package::install_from_reader(
                &shared.root,
                Cursor::new(&request.body[..]),
                crate::PROJECT_VERSION,
            ),
        }
        .map_err(|message| Response::error(400, message))?;
        // 装完立刻重扫：新应用要马上出现在货架的「应用」架与 Web 列表里。
        shared.touch_library_changed();
        let view = slot_apps::catalog::load(&shared.root, &outcome.manifest.id, crate::PROJECT_VERSION)
            .ok()
            .map(|entry| app_view(&entry));
        let elf = match outcome.elf {
            slot_apps::ElfKind::Dynamic => "dynamic",
            slot_apps::ElfKind::Static => "static",
        };
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "id": outcome.manifest.id,
                "updated": outcome.updated,
                "installed_bytes": outcome.installed_bytes,
                "elf": elf,
                "app": view,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `POST /api/apps/uninstall`：`{"id": "...", "delete_data": false}`。
pub(crate) fn uninstall(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = super::mods::json_request(request)?;
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| Response::error(400, "缺少应用 id"))?;
        slot_apps::manifest::validate_id(id).map_err(|message| Response::error(400, message))?;
        let delete_data = match value.get("delete_data") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err(Response::error(400, "delete_data 必须是布尔值")),
        };
        reject_if_running(shared, Some(id))?;
        let outcome = slot_apps::package::uninstall(&shared.root, id, delete_data)
            .map_err(|message| Response::error(400, message))?;
        shared.touch_library_changed();
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "id": outcome.id,
                "removed_app": outcome.removed_app,
                "removed_data": outcome.removed_data,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn query_id(request: &Request) -> Result<String, Response> {
    let raw = http::query_param(request, "id")
        .map_err(|error| Response::error(error.status, error.message))?
        .unwrap_or_default();
    let id = raw.trim().to_string();
    if id.is_empty() {
        return Err(Response::error(400, "缺少应用 id"));
    }
    slot_apps::manifest::validate_id(&id).map_err(|message| Response::error(400, message))?;
    Ok(id)
}

/// 读文件尾部 `tail` 字节；不是 UTF-8 的字节用替换字符。
fn read_tail(path: &Path, tail: u64) -> std::io::Result<(Vec<u8>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(tail);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((len - start).min(tail) as usize);
    file.read_to_end(&mut buf)?;
    Ok((buf, len))
}

/// `GET /api/apps/log?id=&tail=`：`apps-data/<id>/logs/app.log` 尾部。
pub(crate) fn log(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let id = query_id(request)?;
        // 日志属于用户数据：应用本体被删但数据保留时也允许查看。
        if !slot_apps::catalog::app_data_dir(&shared.root, &id).is_dir() {
            return Err(Response::error(404, format!("没有该应用的数据目录：{id}")));
        }
        let tail = match http::query_param(request, "tail") {
            Ok(Some(raw)) => raw.trim().parse::<u64>().unwrap_or(LOG_TAIL_DEFAULT),
            _ => LOG_TAIL_DEFAULT,
        }
        .clamp(1, LOG_TAIL_MAX);
        let path = slot_apps::catalog::log_file(&shared.root, &id);
        match read_tail(&path, tail) {
            Ok((bytes, total)) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                Ok(Response::json(
                    200,
                    json!({
                        "id": id,
                        "exists": true,
                        "size": total,
                        "tail": tail,
                        "log": text,
                    }),
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Response::json(
                200,
                json!({ "id": id, "exists": false, "size": 0, "tail": tail, "log": "" }),
            )),
            Err(error) => Err(Response::error(500, format!("读取应用日志失败：{error}"))),
        }
    })();
    handled.unwrap_or_else(|response| response)
}

fn cover_response(bytes: Vec<u8>) -> Response {
    let is_png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let content_type = if is_png {
        "image/png"
    } else {
        "application/octet-stream"
    };
    Response::new(200, content_type, bytes).with_header("Cache-Control", "no-cache")
}

/// `GET /api/apps/cover?id=`：应用封面（`cover.png`）；没有封面返回 404。
pub(crate) fn cover(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let id = query_id(request)?;
        let entry = slot_apps::catalog::load(&shared.root, &id, crate::PROJECT_VERSION)
            .map_err(|message| Response::error(404, message))?;
        let Some(path) = entry.cover else {
            return Err(Response::error(404, "该应用没有封面"));
        };
        // 复核封面仍在应用目录内（防 symlink 指到目录外）。
        let dir = entry
            .dir
            .canonicalize()
            .map_err(|_| Response::error(404, "应用目录不存在"))?;
        let real = path
            .canonicalize()
            .map_err(|_| Response::error(404, "封面文件不存在"))?;
        if !real.starts_with(&dir) {
            return Err(Response::error(404, "封面文件不在应用目录内"));
        }
        let bytes = std::fs::read(&real)
            .map_err(|error| Response::error(500, format!("读取封面失败：{error}")))?;
        Ok(cover_response(bytes))
    })();
    handled.unwrap_or_else(|response| response)
}

/// 应用数据目录（`linkSlot/apps-data/<id>/`）的规范化真实路径。
/// `create=true` 供写文件时创建目录；读/列目录时不存在返回 404。
fn app_data_base(root: &Path, id: &str, create: bool) -> Result<PathBuf, Response> {
    let base = slot_apps::catalog::app_data_dir(root, id);
    if create {
        std::fs::create_dir_all(&base)
            .map_err(|error| Response::error(500, format!("创建应用数据目录失败：{error}")))?;
    }
    match base.canonicalize() {
        Ok(real) => Ok(real),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(Response::error(404, format!("没有该应用的数据目录：{id}")))
        }
        Err(error) => Err(Response::error(500, format!("读取应用数据目录失败：{error}"))),
    }
}

fn validate_data_path(path: &str) -> Result<String, Response> {
    let path = path.trim();
    if path.is_empty() {
        return Err(Response::error(400, "缺少文件路径"));
    }
    slot_apps::manifest::validate_rel_path(path)
        .map_err(|message| Response::error(400, message))?;
    Ok(path.to_string())
}

/// 解析数据目录内已存在的普通文件或目录；拒绝符号链接与越界路径。
fn existing_data_path(
    root: &Path,
    id: &str,
    rel: &str,
) -> Result<(PathBuf, PathBuf, std::fs::Metadata), Response> {
    let base = app_data_base(root, id, false)?;
    let target = base.join(rel);
    let meta = match std::fs::symlink_metadata(&target) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Response::error(404, format!("文件不存在：{rel}")));
        }
        Err(error) => return Err(Response::error(500, format!("读取文件信息失败：{error}"))),
    };
    if meta.file_type().is_symlink() {
        return Err(Response::error(400, "不允许访问符号链接"));
    }
    let real = target
        .canonicalize()
        .map_err(|error| Response::error(500, format!("解析文件路径失败：{error}")))?;
    if !real.starts_with(&base) {
        return Err(Response::error(400, "路径越出应用数据目录"));
    }
    Ok((base, real, meta))
}

fn parse_value_id(value: &Value) -> Result<&str, Response> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Response::error(400, "缺少应用 id"))?;
    slot_apps::manifest::validate_id(id).map_err(|message| Response::error(400, message))?;
    Ok(id)
}

fn parse_encoding(raw: &str) -> Result<&'static str, Response> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "text" | "utf8" | "utf-8" => Ok("text"),
        "base64" => Ok("base64"),
        _ => Err(Response::error(400, "encoding 只能是 text 或 base64")),
    }
}

fn write_app_file_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = target.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "文件目标没有父目录")
    })?;
    let seq = APP_FILE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(
        ".appfile.{}.{}.tmp",
        std::process::id(),
        seq
    ));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        use std::io::Write as _;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    match std::fs::rename(&temp, target) {
        Ok(()) => Ok(()),
        Err(first_error) => {
            // Windows cannot rename over an existing file; the device is Linux,
            // so this fallback only matters to host-side tests.
            if target.exists()
                && std::fs::remove_file(target).is_ok()
                && std::fs::rename(&temp, target).is_ok()
            {
                return Ok(());
            }
            let _ = std::fs::remove_file(&temp);
            Err(first_error)
        }
    }
}

/// `GET /api/apps/files?id=&dir=`：列出 `apps-data/<id>/` 下某个目录的直接子项。
pub(crate) fn files_list(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let id = query_id(request)?;
        let dir = http::query_param(request, "dir")
            .map_err(|error| Response::error(error.status, error.message))?
            .unwrap_or_default();
        let dir = dir.trim();
        let (target, meta) = if dir.is_empty() {
            let base = match app_data_base(&shared.root, &id, false) {
                Ok(base) => base,
                Err(response) if response.status == 404 => {
                    return Ok(Response::json(
                        200,
                        json!({ "id": id, "dir": "", "entries": [], "truncated": false }),
                    ));
                }
                Err(response) => return Err(response),
            };
            let meta = std::fs::metadata(&base)
                .map_err(|error| Response::error(500, format!("读取应用数据目录失败：{error}")))?;
            (base, meta)
        } else {
            let dir_clean = validate_data_path(dir)?;
            let (_base, real, meta) = existing_data_path(&shared.root, &id, &dir_clean)?;
            (real, meta)
        };
        if !meta.is_dir() {
            return Err(Response::error(400, "目标不是目录"));
        }

        let mut rows: Vec<(bool, String, u64)> = Vec::new();
        let mut truncated = false;
        let read_dir = std::fs::read_dir(&target)
            .map_err(|error| Response::error(500, format!("读取目录失败：{error}")))?;
        for item in read_dir.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let meta = match std::fs::symlink_metadata(item.path()) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            let is_dir = meta.is_dir();
            if !is_dir && !meta.is_file() {
                continue;
            }
            if rows.len() >= MAX_APP_FILE_LIST {
                truncated = true;
                break;
            }
            rows.push((is_dir, name, if is_dir { 0 } else { meta.len() }));
        }
        rows.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                .then_with(|| a.1.cmp(&b.1))
        });
        let entries: Vec<Value> = rows
            .into_iter()
            .map(|(is_dir, name, size)| {
                let path = if dir.is_empty() {
                    name.clone()
                } else {
                    format!("{dir}/{name}")
                };
                json!({
                    "name": name,
                    "path": path,
                    "is_dir": is_dir,
                    "size": size,
                })
            })
            .collect();
        Ok(Response::json(
            200,
            json!({
                "id": id,
                "dir": dir,
                "entries": entries,
                "truncated": truncated,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `GET /api/apps/file?id=&path=&encoding=text|base64`：读取应用数据目录中的文件。
pub(crate) fn file_get(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let id = query_id(request)?;
        let path = http::query_param(request, "path")
            .map_err(|error| Response::error(error.status, error.message))?
            .map(|value| validate_data_path(&value))
            .transpose()?
            .ok_or_else(|| Response::error(400, "缺少文件路径"))?;
        let encoding = http::query_param(request, "encoding")
            .map_err(|error| Response::error(error.status, error.message))?
            .unwrap_or_else(|| "text".to_string());
        let encoding = parse_encoding(&encoding)?;
        let (_base, real, meta) = existing_data_path(&shared.root, &id, &path)?;
        if !meta.is_file() {
            return Err(Response::error(400, "目标不是普通文件"));
        }
        if meta.len() > max_app_file_bytes(shared) as u64 {
            return Err(Response::error(
                413,
                format!(
                    "文件超过 {} MiB 限制",
                    max_app_file_bytes(shared) / (1024 * 1024)
                ),
            ));
        }
        let bytes = std::fs::read(&real)
            .map_err(|error| Response::error(500, format!("读取文件失败：{error}")))?;
        let size = bytes.len();
        let content = if encoding == "base64" {
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        } else {
            String::from_utf8(bytes).map_err(|_| {
                Response::error(400, "文件不是 UTF-8 文本，可用 encoding=base64 读取")
            })?
        };
        Ok(Response::json(
            200,
            json!({
                "id": id,
                "path": path,
                "encoding": encoding,
                "size": size,
                "content": content,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `POST /api/apps/file`：`{"id","path","content","encoding?":"text"|"base64"}`，
/// 写入应用自己的数据目录（自动建父目录、原子替换；应用运行期间拒绝）。
pub(crate) fn file_save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = super::mods::json_request(request)?;
        let id = parse_value_id(&value)?.to_string();
        let path = value
            .get("path")
            .and_then(Value::as_str)
            .map(validate_data_path)
            .transpose()?
            .ok_or_else(|| Response::error(400, "缺少文件路径"))?;
        let content = value
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| Response::error(400, "缺少 content 字符串"))?;
        let encoding = value
            .get("encoding")
            .and_then(Value::as_str)
            .map(parse_encoding)
            .transpose()?
            .unwrap_or("text");
        reject_if_running(shared, Some(&id))?;
        slot_apps::catalog::load(&shared.root, &id, crate::PROJECT_VERSION)
            .map_err(|message| Response::error(404, message))?;
        let bytes = if encoding == "base64" {
            base64::engine::general_purpose::STANDARD
                .decode(content.trim())
                .map_err(|_| Response::error(400, "content 不是有效的 base64"))?
        } else {
            content.as_bytes().to_vec()
        };
        if bytes.len() > max_app_file_bytes(shared) {
            return Err(Response::error(
                413,
                format!(
                    "文件超过 {} MiB 限制",
                    max_app_file_bytes(shared) / (1024 * 1024)
                ),
            ));
        }

        let base = app_data_base(&shared.root, &id, true)?;
        let (parent_rel, name) = match path.rsplit_once('/') {
            Some((parent, name)) => (parent, name),
            None => ("", path.as_str()),
        };
        let parent = if parent_rel.is_empty() {
            base.clone()
        } else {
            base.join(parent_rel)
        };
        std::fs::create_dir_all(&parent)
            .map_err(|error| Response::error(500, format!("创建父目录失败：{error}")))?;
        let parent_real = parent
            .canonicalize()
            .map_err(|error| Response::error(500, format!("解析父目录失败：{error}")))?;
        if !parent_real.starts_with(&base) || !parent_real.is_dir() {
            return Err(Response::error(400, "路径越出应用数据目录"));
        }
        let target = parent_real.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&target) {
            if meta.file_type().is_symlink() || meta.is_dir() {
                return Err(Response::error(400, "目标不是普通文件"));
            }
        }
        write_app_file_atomic(&target, &bytes)
            .map_err(|error| Response::error(500, format!("保存文件失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({ "ok": true, "id": id, "path": path, "bytes": bytes.len() }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `POST /api/apps/file/delete`：`{"id","path"}`，删除应用数据目录内的普通文件。
pub(crate) fn file_delete(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = super::mods::json_request(request)?;
        let id = parse_value_id(&value)?.to_string();
        let path = value
            .get("path")
            .and_then(Value::as_str)
            .map(validate_data_path)
            .transpose()?
            .ok_or_else(|| Response::error(400, "缺少文件路径"))?;
        reject_if_running(shared, Some(&id))?;
        slot_apps::catalog::load(&shared.root, &id, crate::PROJECT_VERSION)
            .map_err(|message| Response::error(404, message))?;
        let (_base, real, meta) = existing_data_path(&shared.root, &id, &path)?;
        if !meta.is_file() {
            return Err(Response::error(400, "只能删除普通文件"));
        }
        std::fs::remove_file(&real)
            .map_err(|error| Response::error(500, format!("删除文件失败：{error}")))?;
        Ok(Response::json(200, json!({ "ok": true, "id": id, "path": path })))
    })();
    handled.unwrap_or_else(|response| response)
}

/// 应用内置 Web 配置页的桥接 SDK（运行在 `sandbox="allow-scripts"` iframe 中）。
const APP_SDK_JS: &str = r#"(function () {
  'use strict';
  var sequence = 0;
  var pending = Object.create(null);
  var resolveReady;
  var ready = new Promise(function (resolve) { resolveReady = resolve; });
  var info = null;

  function finish(id, ok, data, error) {
    var entry = pending[id];
    if (!entry) return;
    delete pending[id];
    if (ok) entry.resolve(data);
    else entry.reject(new Error(error || (info && info.locale === 'en-US' ? 'App API request failed' : '应用配置接口调用失败')));
  }

  window.addEventListener('message', function (event) {
    var message = event.data;
    if (!message || message.source !== 'linkslot-host') return;
    if (message.type === 'init') {
      info = message.info || {};
      if (resolveReady) resolveReady(info);
      resolveReady = null;
      return;
    }
    if (message.type === 'response') finish(message.id, message.ok, message.data, message.error);
  });

  function request(method, params) {
    return new Promise(function (resolve, reject) {
      var id = ++sequence;
      pending[id] = { resolve: resolve, reject: reject };
      try {
        window.parent.postMessage({
          source: 'linkslot-app',
          type: 'request',
          id: id,
          method: method,
          params: params || {}
        }, '*');
      } catch (error) {
        delete pending[id];
        reject(error);
      }
    });
  }

  window.LinkSlotApp = {
    ready: ready,
    info: function () { return info; },
    request: request,
    files: {
      list: function (dir) {
        return request('files.list', { path: dir || '' }).then(function (data) {
          return data || { entries: [], truncated: false };
        });
      },
      read: function (path, options) {
        return request('files.read', {
          path: path,
          encoding: (options && options.encoding) || 'text'
        }).then(function (data) { return data ? data.content : ''; });
      },
      write: function (path, content, options) {
        return request('files.write', {
          path: path,
          content: content,
          encoding: (options && options.encoding) || 'text'
        });
      },
      delete: function (path) {
        return request('files.delete', { path: path });
      }
    }
  };
})();
"#;

/// `/app-ui/<id>/...`：应用目录 `web/` 下的只读配置页资源。
/// 页面由 `/apps` 页以 `sandbox="allow-scripts"` iframe 加载，不能直接访问 `/api/**`。
pub(crate) fn ui_route(shared: &Shared, request: &Request) -> Response {
    if request.method != Method::Get && request.method != Method::Head {
        return Response::error(405, "不支持的请求方法");
    }
    if request.path == "/app-ui/sdk.js" {
        return Response::text(200, "application/javascript; charset=utf-8", APP_SDK_JS)
            .with_header("Cache-Control", "no-store");
    }
    let Some(rest) = request.path.strip_prefix("/app-ui/") else {
        return Response::error(404, "配置页不存在");
    };
    let Some((id, relative)) = rest.split_once('/') else {
        return Response::error(404, "配置页不存在");
    };
    if let Err(message) = slot_apps::manifest::validate_id(id) {
        return Response::error(400, message);
    }
    let entry = match slot_apps::catalog::load(&shared.root, id, crate::PROJECT_VERSION) {
        Ok(entry) => entry,
        Err(message) => return Response::error(404, message),
    };
    let Some(config_rel) = entry.manifest.config_page_rel() else {
        return Response::error(404, "该应用没有配置页");
    };
    let relative = if relative.is_empty() {
        config_rel.strip_prefix("web/").unwrap_or(config_rel).to_string()
    } else {
        relative.to_string()
    };
    if let Err(message) = slot_apps::manifest::validate_rel_path(&relative) {
        return Response::error(400, message);
    }
    let app_real = match entry.dir.canonicalize() {
        Ok(path) => path,
        Err(_) => return Response::error(404, "配置页不存在"),
    };
    let web_dir = match entry.dir.join("web").canonicalize() {
        Ok(dir) => dir,
        Err(_) => return Response::error(404, "配置页不存在"),
    };
    if !web_dir.starts_with(&app_real) {
        return Response::error(404, "配置页不存在");
    }
    let candidate = web_dir.join(&relative);
    let real = match candidate.canonicalize() {
        Ok(path) => path,
        Err(_) => return Response::error(404, "配置页文件不存在"),
    };
    if !real.starts_with(&web_dir) {
        return Response::error(404, "配置页文件不存在");
    }
    let meta = match std::fs::metadata(&real) {
        Ok(meta) if meta.is_file() => meta,
        _ => return Response::error(404, "配置页文件不存在"),
    };
    if meta.len() > MAX_CONFIG_ASSET_BYTES {
        return Response::error(413, "配置页资源超过 16 MiB 限制");
    }
    let bytes = match std::fs::read(&real) {
        Ok(bytes) => bytes,
        Err(error) => return Response::error(500, format!("读取配置页失败：{error}")),
    };
    let content_type = super::modui::content_type(&relative);
    let mut response = Response::new(200, content_type, bytes);
    response = response.with_header("Cache-Control", "no-store");
    let lower = relative.to_ascii_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        response = response.with_header(
            "Content-Security-Policy",
            "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors 'self'",
        );
        response = response.with_header("Referrer-Policy", "no-referrer");
    }
    response
}

/// `/apps` 独立页面的内嵌资源（不走 disk_assets：增量升级只替换 `bin/linkslot`
/// 时页面也不会丢）。`href="/apps"` 与 `/api/apps*` 同源。
const PAGE_HTML: &str = include_str!("static/apps.html");
const PAGE_CSS: &str = include_str!("static/apps.css");
const PAGE_JS: &str = include_str!("static/apps.js");

/// `/apps` 页面与它的 CSS/JS；其他路径返回 `None` 交给 `assets`。
pub(crate) fn static_asset(path: &str) -> Option<Response> {
    let (content_type, body) = match path {
        "/apps" | "/apps/" | "/apps/index.html" => ("text/html; charset=utf-8", PAGE_HTML),
        "/apps/app.css" => ("text/css; charset=utf-8", PAGE_CSS),
        "/apps/app.js" => ("application/javascript; charset=utf-8", PAGE_JS),
        _ => return None,
    };
    Some(Response::text(200, content_type, body).with_header("Cache-Control", "no-cache"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::test_support::{body_json, request, test_shared, with_slot_header};
    use crate::web::http::Method;

    fn lsa_bytes(id: &str) -> Vec<u8> {
        use std::io::Write;
        let mut out = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            let manifest = format!(
                r#"{{"schema":1,"id":"{id}","name":"Echo {id}","version":"1.0.0","author":"tester","description":"demo","permissions":["display","input"],"entry":{{"program":"bin/echo"}}}}"#
            );
            zip.start_file("app.json", opts).unwrap();
            zip.write_all(manifest.as_bytes()).unwrap();
            zip.start_file("bin/echo", opts).unwrap();
            zip.write_all(&elf_aarch64(true)).unwrap();
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    fn elf_aarch64(dynamic: bool) -> Vec<u8> {
        let mut out = vec![0u8; 64 + 56 * 2];
        out[0..4].copy_from_slice(b"\x7fELF");
        out[4] = 2;
        out[5] = 1;
        out[6] = 1;
        out[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
        out[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
        out[20..24].copy_from_slice(&1u32.to_le_bytes());
        out[32..40].copy_from_slice(&(64u64).to_le_bytes()); // e_phoff
        out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
        out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        out[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum
        out[64..68].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        out[64 + 56..64 + 60].copy_from_slice(&3u32.to_le_bytes()); // PT_INTERP
        if !dynamic {
            out[64 + 56..64 + 60].copy_from_slice(&1u32.to_le_bytes()); // second PT_LOAD
        }
        out
    }

    fn install_request(root: &std::path::Path, payload: Vec<u8>) -> Request {
        // 走和 serve_connection 一样的 spool：body 落盘，body_file 指向临时文件。
        let dir = slot_apps::catalog::incoming_dir(root);
        let mut raw = format!(
            "POST /api/apps/install HTTP/1.1\r\nX-Slot-Web: 1\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        )
        .into_bytes();
        raw.extend_from_slice(&payload);
        let routes = [http::SpoolRoute {
            route: "/api/apps/install",
            limit: http::MAX_APP_SPOOL_BYTES,
            dir: &dir,
        }];
        http::read_request_with_spools(&mut Cursor::new(raw), http::PACK_BODY_BYTES, &routes).unwrap()
    }

    #[test]
    fn install_then_list_shows_the_app() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let response = install(&shared, &install_request(card.path(), lsa_bytes("echo")));
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        let body = body_json(&response);
        assert_eq!(body["ok"], true);
        assert_eq!(body["id"], "echo");
        assert_eq!(body["elf"], "dynamic");
        assert_eq!(body["updated"], false);
        assert!(body["installed_bytes"].as_u64().unwrap() > 0);

        let list = body_json(&list(&shared, &request(Method::Get, "/api/apps", "")));
        assert_eq!(list["current"], crate::PROJECT_VERSION);
        assert_eq!(list["apps"].as_array().unwrap().len(), 1);
        assert_eq!(list["apps"][0]["id"], "echo");
        assert_eq!(list["apps"][0]["name"], "Echo echo");
        assert_eq!(list["apps"][0]["permissions"], json!(["display", "input"]));
        assert_eq!(list["apps"][0]["cover"], Value::Null);
        assert_eq!(list["running"], Value::Null);
        // 上传用的 `.incoming` 临时文件已随 Request Drop 删除。
        let leftovers = std::fs::read_dir(slot_apps::catalog::incoming_dir(card.path()))
            .map(|it| it.count())
            .unwrap_or(0);
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn install_requires_write_header_and_writable_device() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let mut req = install_request(card.path(), lsa_bytes("echo"));
        req.headers.remove("x-slot-web");
        assert_eq!(install(&shared, &req).status, 403);

        shared.writable.store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(install(&shared, &install_request(card.path(), lsa_bytes("echo"))).status, 409);
    }

    #[test]
    fn install_accepts_in_memory_body_too() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let mut req = with_slot_header(request(Method::Post, "/api/apps/install", ""));
        req.body = lsa_bytes("tiny");
        let response = install(&shared, &req);
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        assert_eq!(body_json(&response)["elf"], "dynamic");
    }

    #[test]
    fn invalid_package_is_rejected_and_does_not_touch_the_card() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let req = install_request(card.path(), b"not a zip".to_vec());
        let response = install(&shared, &req);
        assert_eq!(response.status, 400);
        assert!(body_json(&response)["error"].as_str().unwrap().contains(".lsa"));
        assert!(!slot_apps::catalog::app_dir(card.path(), "echo").exists());
    }

    #[test]
    fn update_keeps_user_data_and_uninstall_respects_delete_data() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        assert_eq!(install(&shared, &install_request(card.path(), lsa_bytes("echo"))).status, 200);
        let data = slot_apps::catalog::log_file(card.path(), "echo");
        std::fs::create_dir_all(data.parent().unwrap()).unwrap();
        std::fs::write(&data, b"line1\nline2\n").unwrap();

        // 更新：updated=true，数据文件保留。
        let again = body_json(&install(&shared, &install_request(card.path(), lsa_bytes("echo"))));
        assert_eq!(again["updated"], true);
        assert_eq!(std::fs::read_to_string(&data).unwrap(), "line1\nline2\n");
        assert!(body_json(&list(&shared, &request(Method::Get, "/api/apps", "")))["apps"][0]["has_data"] == true);

        // 默认卸载：应用本体删除，数据保留。
        let mut req = with_slot_header(request(Method::Post, "/api/apps/uninstall", ""));
        req.body = serde_json::to_vec(&json!({"id": "echo"})).unwrap();
        let first = uninstall(&shared, &req);
        assert_eq!(first.status, 200, "{}", String::from_utf8_lossy(&first.body));
        let first = body_json(&first);
        assert_eq!(first["removed_app"], true);
        assert_eq!(first["removed_data"], false);
        assert!(!slot_apps::catalog::app_dir(card.path(), "echo").exists());
        assert!(data.exists());

        // 重装后数据原位还在；再带着 delete_data=true 卸载。
        assert_eq!(install(&shared, &install_request(card.path(), lsa_bytes("echo"))).status, 200);
        let mut req = with_slot_header(request(Method::Post, "/api/apps/uninstall", ""));
        req.body = serde_json::to_vec(&json!({"id": "echo", "delete_data": true})).unwrap();
        let second = body_json(&uninstall(&shared, &req));
        assert_eq!(second["removed_app"], true);
        assert_eq!(second["removed_data"], true);
        assert!(!slot_apps::catalog::app_data_dir(card.path(), "echo").exists());
    }

    #[test]
    fn uninstall_validates_id_and_delete_data_type() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        for (body, status) in [
            (json!({}), 400),
            (json!({"id": "../escape"}), 400),
            (json!({"id": "echo", "delete_data": "yes"}), 400),
            (json!({"id": "missing"}), 400),
        ] {
            let mut req = with_slot_header(request(Method::Post, "/api/apps/uninstall", ""));
            req.body = serde_json::to_vec(&body).unwrap();
            assert_eq!(uninstall(&shared, &req).status, status, "{body}");
        }
    }

    #[test]
    fn log_returns_tail_or_empty_when_missing() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        assert_eq!(log(&shared, &request(Method::Get, "/api/apps/log", "id=echo")).status, 404);
        std::fs::create_dir_all(slot_apps::catalog::logs_dir(card.path(), "echo")).unwrap();
        std::fs::write(slot_apps::catalog::log_file(card.path(), "echo"), b"").unwrap();
        let empty = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo")));
        assert_eq!(empty["exists"], true);
        assert_eq!(empty["log"], "");

        let mut text = String::new();
        for i in 0..200 {
            text.push_str(&format!("line {i:03}\n"));
        }
        std::fs::write(slot_apps::catalog::log_file(card.path(), "echo"), text.as_bytes()).unwrap();
        let full = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo")));
        assert_eq!(full["log"], text);
        let tail = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo&tail=20")));
        assert_eq!(tail["log"], text[text.len() - 20..]);
        assert_eq!(tail["size"], text.len());
        // 非法 id 与非法 tail。
        assert_eq!(log(&shared, &request(Method::Get, "/api/apps/log", "id=../x")).status, 400);
        let clamped = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo&tail=999999")));
        assert_eq!(clamped["tail"], LOG_TAIL_MAX);
    }

    fn write_config_app(root: &std::path::Path, id: &str, with_config: bool) {
        let dir = slot_apps::catalog::app_dir(root, id);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let config_field = if with_config {
            r#","config_page":"web/config.html""#
        } else {
            ""
        };
        let manifest = format!(
            r#"{{"schema":1,"id":"{id}","name":"App {id}","version":"1.0.0","entry":{{"program":"bin/run"}}{config_field}}}"#
        );
        std::fs::write(dir.join("app.json"), manifest).unwrap();
        std::fs::write(dir.join("bin/run"), b"\x7fELF fake").unwrap();
        if with_config {
            std::fs::create_dir_all(dir.join("web/assets")).unwrap();
            std::fs::write(
                dir.join("web/config.html"),
                b"<!doctype html><script src=\"/app-ui/sdk.js\"></script><title>cfg</title>",
            )
            .unwrap();
            std::fs::write(dir.join("web/app.js"), b"console.log('config');").unwrap();
            std::fs::write(dir.join("web/assets/style.css"), b"body{}").unwrap();
        }
    }

    fn header_values(response: &Response, name: &str) -> Vec<String> {
        response
            .headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone())
            .collect()
    }

    #[test]
    fn apps_page_and_assets_are_embedded() {
        let page = static_asset("/apps").expect("page");
        assert_eq!(page.status, 200);
        let html = String::from_utf8_lossy(&page.body);
        assert!(html.contains("/apps/app.js"));
        assert!(html.contains("第三方应用以系统权限运行"));
        assert!(html.contains("href=\"/app-docs\""));
        assert!(html.contains("应用卡带开发与配置指南"));
        assert!(PAGE_JS.contains("/api/apps/install"));
        assert!(PAGE_JS.contains("X-Slot-Web"));
        assert!(PAGE_JS.contains("/api/apps/uninstall"));
        assert!(PAGE_JS.contains("/api/apps/log"));
        assert!(PAGE_JS.contains("/api/apps/files"));
        assert!(PAGE_JS.contains("/api/apps/file/delete"));
        assert!(PAGE_JS.contains("has_config"));
        assert!(PAGE_HTML.contains("detailDialog"));
        assert!(PAGE_HTML.contains("sandbox=\"allow-scripts\""));
        assert!(APP_SDK_JS.contains("LinkSlotApp"));
        assert!(APP_SDK_JS.contains("files.list"));
        assert!(APP_SDK_JS.contains("files.read"));
        assert!(APP_SDK_JS.contains("files.write"));
        assert!(APP_SDK_JS.contains("files.delete"));
        assert_eq!(static_asset("/apps/app.css").unwrap().content_type, "text/css; charset=utf-8");
        assert_eq!(static_asset("/apps/app.js").unwrap().content_type, "application/javascript; charset=utf-8");
        assert_eq!(static_asset("/apps/index.html").unwrap().status, 200);
        assert!(static_asset("/apps/other").is_none());
        assert!(static_asset("/").is_none());
    }

    #[test]
    fn cover_serves_png_only_for_installed_apps_with_cover() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        // 手工放一个带封面的应用目录。
        let dir = slot_apps::catalog::app_dir(card.path(), "demo");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(
            dir.join("app.json"),
            r#"{"schema":1,"id":"demo","name":"Demo","version":"1.0.0","entry":{"program":"bin/run"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("bin/run"), elf_aarch64(false)).unwrap();
        assert_eq!(cover(&shared, &request(Method::Get, "/api/apps/cover", "id=demo")).status, 404);
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        std::fs::write(dir.join("cover.png"), &png).unwrap();
        let response = cover(&shared, &request(Method::Get, "/api/apps/cover", "id=demo"));
        assert_eq!(response.status, 200);
        assert_eq!(response.content_type, "image/png");
        assert_eq!(response.body, png);
        assert_eq!(cover(&shared, &request(Method::Get, "/api/apps/cover", "id=nope")).status, 404);
        assert_eq!(cover(&shared, &request(Method::Get, "/api/apps/cover", "")).status, 400);
    }

    #[test]
    fn list_exposes_config_page_and_ui_serves_sandboxed_assets() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        write_config_app(card.path(), "demo", true);
        write_config_app(card.path(), "plain", false);

        let list = body_json(&list(&shared, &request(Method::Get, "/api/apps", "")));
        assert_eq!(list["app_file_max_mb"], 16);
        assert_eq!(list["app_file_max_bytes"], 16 * 1024 * 1024);
        let apps = list["apps"].as_array().unwrap();
        let demo = apps.iter().find(|app| app["id"] == "demo").unwrap();
        assert_eq!(demo["has_config"], true);
        assert_eq!(demo["config_url"], "/app-ui/demo/config.html");
        let plain = apps.iter().find(|app| app["id"] == "plain").unwrap();
        assert_eq!(plain["has_config"], false);
        assert_eq!(plain["config_url"], Value::Null);

        let sdk = ui_route(&shared, &request(Method::Get, "/app-ui/sdk.js", ""));
        assert_eq!(sdk.status, 200);
        assert_eq!(sdk.content_type, "application/javascript; charset=utf-8");
        assert!(String::from_utf8_lossy(&sdk.body).contains("LinkSlotApp"));
        assert_eq!(header_values(&sdk, "cache-control"), vec!["no-store"]);

        let page = ui_route(&shared, &request(Method::Get, "/app-ui/demo/config.html", ""));
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        let csp = header_values(&page, "content-security-policy");
        assert_eq!(csp.len(), 1);
        assert!(csp[0].contains("default-src 'none'"));
        assert!(csp[0].contains("connect-src 'none'"));
        assert!(String::from_utf8_lossy(&page.body).contains("/app-ui/sdk.js"));

        // `/app-ui/<id>/` 默认回落到清单声明的配置页；相对路径资源仍从应用 `web/` 读取。
        let root_page = ui_route(&shared, &request(Method::Get, "/app-ui/demo/", ""));
        assert_eq!(root_page.status, 200);
        assert_eq!(root_page.body, page.body);
        let script = ui_route(&shared, &request(Method::Get, "/app-ui/demo/app.js", ""));
        assert_eq!(script.status, 200);
        assert_eq!(script.content_type, "application/javascript; charset=utf-8");
        assert!(header_values(&script, "content-security-policy").is_empty());
        let css = ui_route(&shared, &request(Method::Get, "/app-ui/demo/assets/style.css", ""));
        assert_eq!(css.status, 200);
        assert_eq!(css.content_type, "text/css; charset=utf-8");

        assert_eq!(ui_route(&shared, &request(Method::Get, "/app-ui/demo/missing.js", "")).status, 404);
        assert_eq!(ui_route(&shared, &request(Method::Get, "/app-ui/demo/../app.json", "")).status, 400);
        assert_eq!(ui_route(&shared, &request(Method::Get, "/app-ui/demo/app.json", "")).status, 404);
        assert_eq!(ui_route(&shared, &request(Method::Get, "/app-ui/plain/config.html", "")).status, 404);
        assert_eq!(ui_route(&shared, &request(Method::Get, "/app-ui/nope/config.html", "")).status, 404);
        assert_eq!(ui_route(&shared, &request(Method::Get, "/app-ui/bad_id/config.html", "")).status, 400);
        assert_eq!(
            ui_route(&shared, &with_slot_header(request(Method::Post, "/app-ui/demo/config.html", ""))).status,
            405
        );
    }

    #[test]
    fn files_api_is_scoped_to_app_data_dir_and_supports_arbitrary_formats() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        write_config_app(card.path(), "demo", true);
        write_config_app(card.path(), "other", true);

        // 应用还没启动过、数据目录尚不存在时：列目录返回空列表而不是错误。
        let empty = body_json(&files_list(&shared, &request(Method::Get, "/api/apps/files", "id=demo")));
        assert_eq!(empty["entries"].as_array().unwrap().len(), 0);
        assert_eq!(empty["truncated"], false);
        assert_eq!(files_list(&shared, &request(Method::Get, "/api/apps/files", "id=../x")).status, 400);
        assert_eq!(files_list(&shared, &request(Method::Get, "/api/apps/files", "")).status, 400);

        // 写文件必须带 X-Slot-Web。
        let mut req = request(Method::Post, "/api/apps/file", "");
        req.body = serde_json::to_vec(&json!({"id": "demo", "path": "settings.toml", "content": "volume = 80\n"}))
            .unwrap();
        assert_eq!(file_save(&shared, &req).status, 403);

        // 任意格式（TOML/INI/文本）都能原样写入并按文本读回。
        let mut req = with_slot_header(request(Method::Post, "/api/apps/file", ""));
        req.body = serde_json::to_vec(&json!({
            "id": "demo",
            "path": "settings.toml",
            "content": "volume = 80\n[display]\nscale = 2\n"
        }))
        .unwrap();
        let saved = file_save(&shared, &req);
        assert_eq!(saved.status, 200, "{}", String::from_utf8_lossy(&saved.body));
        assert_eq!(body_json(&saved)["bytes"], 32);
        let file = slot_apps::catalog::app_data_dir(card.path(), "demo").join("settings.toml");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "volume = 80\n[display]\nscale = 2\n"
        );

        let read = file_get(&shared, &request(Method::Get, "/api/apps/file", "id=demo&path=settings.toml"));
        assert_eq!(read.status, 200);
        let read = body_json(&read);
        assert_eq!(read["encoding"], "text");
        assert_eq!(read["content"], "volume = 80\n[display]\nscale = 2\n");

        // 嵌套路径自动建父目录；base64 原样存取二进制。
        let binary = vec![0u8, 255, 1, 254, 128];
        let encoded = base64::engine::general_purpose::STANDARD.encode(&binary);
        let mut req = with_slot_header(request(Method::Post, "/api/apps/file", ""));
        req.body = serde_json::to_vec(&json!({
            "id": "demo",
            "path": "config/cache.bin",
            "content": encoded,
            "encoding": "base64"
        }))
        .unwrap();
        assert_eq!(file_save(&shared, &req).status, 200);
        assert_eq!(
            std::fs::read(slot_apps::catalog::app_data_dir(card.path(), "demo").join("config/cache.bin")).unwrap(),
            binary
        );
        let bin = body_json(&file_get(
            &shared,
            &request(Method::Get, "/api/apps/file", "id=demo&path=config/cache.bin&encoding=base64"),
        ));
        assert_eq!(bin["encoding"], "base64");
        assert_eq!(bin["content"], encoded);
        let as_text = file_get(
            &shared,
            &request(Method::Get, "/api/apps/file", "id=demo&path=config/cache.bin"),
        );
        assert_eq!(as_text.status, 400);
        assert!(body_json(&as_text)["error"].as_str().unwrap().contains("base64"));

        // 列目录：目录优先，返回相对路径。
        let root_list = body_json(&files_list(&shared, &request(Method::Get, "/api/apps/files", "id=demo")));
        let entries = root_list["entries"].as_array().unwrap();
        assert_eq!(entries[0]["name"], "config");
        assert_eq!(entries[0]["is_dir"], true);
        assert!(entries.iter().any(|entry| entry["name"] == "settings.toml" && entry["is_dir"] == false));
        let config_list = body_json(&files_list(
            &shared,
            &request(Method::Get, "/api/apps/files", "id=demo&dir=config"),
        ));
        assert_eq!(config_list["entries"][0]["path"], "config/cache.bin");
        assert_eq!(config_list["entries"][0]["size"], 5);

        // 其他应用看不到这些文件。
        let other_list = body_json(&files_list(&shared, &request(Method::Get, "/api/apps/files", "id=other")));
        assert_eq!(other_list["entries"].as_array().unwrap().len(), 0);

        // 覆盖已有文件（Windows host 测试也会走 remove+rename 回退）。
        let mut req = with_slot_header(request(Method::Post, "/api/apps/file", ""));
        req.body = serde_json::to_vec(&json!({
            "id": "demo", "path": "settings.toml", "content": "volume = 30\n"
        }))
        .unwrap();
        assert_eq!(file_save(&shared, &req).status, 200);
        let read = body_json(&file_get(
            &shared,
            &request(Method::Get, "/api/apps/file", "id=demo&path=settings.toml"),
        ));
        assert_eq!(read["content"], "volume = 30\n");
        let leftovers = std::fs::read_dir(slot_apps::catalog::app_data_dir(card.path(), "demo"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .count();
        assert_eq!(leftovers, 0);

        // 删除普通文件；目录不能通过 delete 删除。
        let mut req = with_slot_header(request(Method::Post, "/api/apps/file/delete", ""));
        req.body = serde_json::to_vec(&json!({"id": "demo", "path": "settings.toml"})).unwrap();
        assert_eq!(file_delete(&shared, &req).status, 200);
        assert_eq!(
            file_get(&shared, &request(Method::Get, "/api/apps/file", "id=demo&path=settings.toml")).status,
            404
        );
        let mut req = with_slot_header(request(Method::Post, "/api/apps/file/delete", ""));
        req.body = serde_json::to_vec(&json!({"id": "demo", "path": "config"})).unwrap();
        assert_eq!(file_delete(&shared, &req).status, 400);

        // 参数/越界/大小/未知应用校验。
        for (body, status) in [
            (json!({"id": "demo", "path": "../escape.txt", "content": "x"}), 400),
            (json!({"id": "demo", "path": "/abs.txt", "content": "x"}), 400),
            (json!({"id": "demo", "path": ".hidden", "content": "x"}), 400),
            (json!({"id": "demo", "path": "", "content": "x"}), 400),
            (json!({"id": "demo", "path": "ok.txt"}), 400),
            (json!({"id": "demo", "path": "ok.txt", "content": "x", "encoding": "latin1"}), 400),
            (json!({"id": "demo", "path": "ok.txt", "content": "@@@", "encoding": "base64"}), 400),
            (json!({"id": "missing", "path": "ok.txt", "content": "x"}), 404),
        ] {
            let mut req = with_slot_header(request(Method::Post, "/api/apps/file", ""));
            req.body = serde_json::to_vec(&body).unwrap();
            assert_eq!(file_save(&shared, &req).status, status, "{body}");
        }
        // 上限可配置：写入 web.toml 后按配置值生效（此处设为 1 MiB）。
        std::fs::create_dir_all(card.path().join("linkSlot/Config")).unwrap();
        std::fs::write(card.path().join("linkSlot/Config/web.toml"), "app_file_max_mb = 1\n").unwrap();
        let big = "x".repeat(1024 * 1024 + 1);
        let mut req = with_slot_header(request(Method::Post, "/api/apps/file", ""));
        req.body = serde_json::to_vec(&json!({"id": "demo", "path": "big.txt", "content": big})).unwrap();
        assert_eq!(file_save(&shared, &req).status, 413);
        assert!(!slot_apps::catalog::app_data_dir(card.path(), "demo").join("big.txt").exists());
        let data_dir = slot_apps::catalog::app_data_dir(card.path(), "demo");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::write(data_dir.join("big.txt"), vec![b'x'; 1024 * 1024 + 1]).unwrap();
        assert_eq!(
            file_get(&shared, &request(Method::Get, "/api/apps/file", "id=demo&path=big.txt")).status,
            413
        );

        for (query, status) in [
            ("id=demo&path=../escape.txt", 400),
            ("id=demo&path=missing.txt", 404),
            ("id=demo&path=config/cache.bin&encoding=latin1", 400),
            ("id=missing&path=x", 404),
        ] {
            assert_eq!(
                file_get(&shared, &request(Method::Get, "/api/apps/file", query)).status,
                status,
                "{query}"
            );
        }
    }
}