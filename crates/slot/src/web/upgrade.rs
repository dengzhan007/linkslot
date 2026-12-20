use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::json;

use crate::web::http::{Request, Response};
use crate::web::Shared;

/// Cards currently validating an upgrade.  The guard is keyed by root so two
/// test servers on different temporary cards can upload in parallel; two
/// uploads to the same card still conflict with 409.
static UPGRADE_BUSY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct BusyGuard {
    key: PathBuf,
}

impl BusyGuard {
    fn acquire(root: &Path) -> Option<BusyGuard> {
        let key = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let mut busy = UPGRADE_BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if !busy.insert(key.clone()) {
            return None;
        }
        Some(BusyGuard { key })
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        let mut busy = UPGRADE_BUSY.lock().unwrap_or_else(|e| e.into_inner());
        busy.remove(&self.key);
    }
}

/// Upload and validate a version zip.  Applying it is intentionally not a Web
/// action: the device menu calls `crate::upgrade::apply` after physical input.
pub(super) fn upload(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let Some(_busy) = BusyGuard::acquire(&shared.root) else {
            return Err(Response::error(409, "已有升级包正在校验，请稍后重试"));
        };
        let max_bytes = shared.upload_limit().min(crate::upgrade::MAX_ZIP_BYTES);
        let spooled = request.body_file.as_deref();
        let body_len = match spooled {
            Some(path) => std::fs::metadata(path)
                .map_err(|error| Response::error(500, format!("读取升级包临时文件失败：{error}")))?
                .len(),
            None => request.body.len() as u64,
        };
        if body_len > max_bytes as u64 {
            let mb = (max_bytes / (1024 * 1024)).max(1);
            return Err(Response::error(413, format!("升级包超过 {mb}MB 限制")));
        }
        let status = match spooled {
            Some(path) => crate::upgrade::stage_file(&shared.root, path),
            None => crate::upgrade::stage(&shared.root, &request.body),
        }
        .map_err(|message| Response::error(400, message))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "current": slot_ui::PROJECT_VERSION,
                "target": status.target,
                "files": status.files,
                "bytes": status.bytes,
                "build": status.build,
                "message": status.message,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(super) fn status(shared: &Shared) -> Response {
    Response::json(200, crate::upgrade::status_value(&shared.root))
}
