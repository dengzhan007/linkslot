//! Web API endpoints for the boot intro screen (static logo vs. GBA BIOS
//! animation, Nintendo logo toggle, boot volume, and `BIOS/gba_bios.bin` upload).

use serde_json::json;

use crate::boot_intro::{
    self, BootIntroConfig, BootIntroMode, BootVolumeMode, BIOS_REL,
};
use crate::web::http::{self, Request, Response};
use crate::web::Shared;

fn status_json(shared: &Shared, cfg: BootIntroConfig, baked: bool) -> serde_json::Value {
    json!({
        "ok": true,
        "mode": cfg.mode.as_str(),
        "nintendo": cfg.nintendo,
        "volume_mode": cfg.volume_mode.as_str(),
        "volume": cfg.volume,
        "bios_present": boot_intro::bios_present(&shared.root),
        "bios_path": BIOS_REL,
        "cache_ready": boot_intro::cache_ready(&shared.root),
        "baked": baked,
    })
}

pub(crate) fn info(shared: &Shared, _request: &Request) -> Response {
    let cfg = boot_intro::read_config(&shared.root);
    Response::json(200, status_json(shared, cfg, false))
}

pub(crate) fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|e| Response::error(e.status, e.message))?;
        let prev = boot_intro::read_config(&shared.root);
        let mut next = prev;

        if let Some(raw) = value.get("mode") {
            let s = raw
                .as_str()
                .ok_or_else(|| Response::error(400, "开机画面模式格式错误"))?;
            next.mode = BootIntroMode::parse(s)
                .ok_or_else(|| Response::error(400, "不支持的开机画面模式"))?;
        }
        if let Some(raw) = value.get("nintendo") {
            next.nintendo = raw
                .as_bool()
                .ok_or_else(|| Response::error(400, "Nintendo 字样开关格式错误"))?;
        }
        if let Some(raw) = value.get("volume_mode") {
            let s = raw
                .as_str()
                .ok_or_else(|| Response::error(400, "开机音量模式格式错误"))?;
            next.volume_mode = BootVolumeMode::parse(s)
                .ok_or_else(|| Response::error(400, "不支持的开机音量模式"))?;
        }
        if let Some(raw) = value.get("volume") {
            let v = raw
                .as_u64()
                .ok_or_else(|| Response::error(400, "固定音量必须是 0–100 的整数"))?;
            if v > 100 {
                return Err(Response::error(400, "固定音量必须在 0–100 之间"));
            }
            next.volume = v as u8;
        }

        let mut baked = false;
        if next.mode == BootIntroMode::GbaBios {
            if !boot_intro::bios_present(&shared.root) {
                return Err(Response::error(
                    400,
                    "未检测到 BIOS/gba_bios.bin，请先上传正版 GBA BIOS 文件后再开启 GBA BIOS 开机动画",
                ));
            }
            let need_bake = prev.mode != BootIntroMode::GbaBios
                || prev.nintendo != next.nintendo
                || !boot_intro::cache_ready(&shared.root);
            if need_bake {
                boot_intro::bake_gba_bios(&shared.root, next.nintendo)
                    .map_err(|e| Response::error(500, e))?;
                baked = true;
            }
        }

        boot_intro::write_config(&shared.root, &next)
            .map_err(|e| Response::error(500, e))?;

        // Sync U-Boot bootlogo.bmp immediately (solid black for GBA BIOS, or
        // restore static USER_LOGO/CARD_LOGO when switched back).
        crate::bootlogo::refresh(&shared.root);

        Ok(Response::json(200, status_json(shared, next, baked)))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn upload_bios(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if request.body.is_empty() {
            return Err(Response::error(400, "BIOS 文件为空"));
        }
        boot_intro::save_bios(&shared.root, &request.body)
            .map_err(|e| Response::error(400, e))?;
        let cfg = boot_intro::read_config(&shared.root);
        let mut baked = false;
        if cfg.mode == BootIntroMode::GbaBios {
            if boot_intro::bake_gba_bios(&shared.root, cfg.nintendo).is_ok() {
                baked = true;
                crate::bootlogo::refresh(&shared.root);
            }
        }
        Ok(Response::json(200, status_json(shared, cfg, baked)))
    })();
    handled.unwrap_or_else(|response| response)
}
