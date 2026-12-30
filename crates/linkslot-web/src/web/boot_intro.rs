//! Web API endpoints for the boot intro screen (static logo vs. GBA BIOS
//! animation, Nintendo logo toggle, boot volume, mask overlay, and
//! `BIOS/gba_bios.bin` / custom mask PNG upload).

use serde_json::json;

use crate::boot_intro::{
    self, BootIntroConfig, BootIntroMode, BootVolumeMode, BIOS_REL, CUSTOM_MASK_REL,
};
use crate::web::http::{self, Request, Response};
use crate::web::util::png_size;
use crate::web::Shared;

fn status_json(shared: &Shared, cfg: &BootIntroConfig, baked: bool) -> serde_json::Value {
    json!({
        "ok": true,
        "available": true,
        "mode": cfg.mode.as_str(),
        "nintendo": cfg.nintendo,
        "fast_resume_only": cfg.fast_resume_only,
        "color_correction": cfg.color_correction,
        "shader": cfg.shader,
        "volume_mode": cfg.volume_mode.as_str(),
        "volume": cfg.volume,
        "mask": cfg.mask,
        // Effective value: `gba_bios` mode always wins over the OS wave.
        "wave_anim": cfg.wave_anim && cfg.mode != BootIntroMode::GbaBios,
        "wave_supported": true,
        "custom_mask_present": boot_intro::custom_mask_present(&shared.root),
        "custom_mask_path": CUSTOM_MASK_REL,
        "gba_masks": boot_intro::list_gba_masks(&shared.root),
        "active_gba_mask": boot_intro::active_gba_mask(&shared.root),
        "canvas": { "width": shared.canvas.0, "height": shared.canvas.1 },
        "bios_present": boot_intro::bios_present(&shared.root),
        "bios_path": BIOS_REL,
        "cache_ready": boot_intro::cache_ready(&shared.root),
        "baked": baked,
    })
}

pub(crate) fn info(shared: &Shared, _request: &Request) -> Response {
    let cfg = boot_intro::effective_config(&shared.root);
    Response::json(200, status_json(shared, &cfg, false))
}

pub(crate) fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;

        let value = http::json_body(request)
            .map_err(|e| Response::error(e.status, e.message))?;
        let prev = boot_intro::read_config(&shared.root);
        let mut next = prev.clone();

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
        if let Some(raw) = value.get("fast_resume_only") {
            next.fast_resume_only = raw
                .as_bool()
                .ok_or_else(|| Response::error(400, "仅 Fast-Resume 开关格式错误"))?;
        }
        if let Some(raw) = value.get("color_correction") {
            next.color_correction = raw
                .as_bool()
                .ok_or_else(|| Response::error(400, "色彩校正开关格式错误"))?;
        }
        if let Some(raw) = value.get("shader") {
            let s = raw
                .as_str()
                .ok_or_else(|| Response::error(400, "开机画面滤镜格式错误"))?;
            next.shader = boot_intro::normalize_shader_spec(s)
                .ok_or_else(|| Response::error(400, "不支持的开机画面滤镜"))?;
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
        if let Some(raw) = value.get("mask") {
            let s = raw
                .as_str()
                .ok_or_else(|| Response::error(400, "开机动画遮罩格式错误"))?;
            next.mask = boot_intro::normalize_mask_spec(s)
                .ok_or_else(|| Response::error(400, "不支持的开机动画遮罩选项"))?;
        }
        let mut wave_anim = prev.wave_anim;
        if let Some(raw) = value.get("wave_anim") {
            wave_anim = raw
                .as_bool()
                .ok_or_else(|| Response::error(400, "开机动画开关格式错误"))?;
        }
        // GBA BIOS animation and the OS-badge wave are mutually exclusive:
        // `gba_bios` always wins even if a client sends both.  Toggling the
        // wave never invalidates the baked GBA cache (`need_bake` unchanged).
        next.wave_anim = wave_anim && next.mode != BootIntroMode::GbaBios;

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
                || prev.color_correction != next.color_correction
                || !boot_intro::cache_ready(&shared.root);
            if need_bake {
                boot_intro::bake_gba_bios(&shared.root, next.nintendo, next.color_correction)
                    .map_err(|e| Response::error(500, e))?;
                baked = true;
            }
            boot_intro::sync_mask_cache(&shared.root, &next.mask, shared.canvas)
                .map_err(|e| Response::error(400, e))?;
        }

        boot_intro::write_config(&shared.root, &next)
            .map_err(|e| Response::error(500, e))?;


        Ok(Response::json(200, status_json(shared, &next, baked)))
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
            if boot_intro::bake_gba_bios(&shared.root, cfg.nintendo, cfg.color_correction).is_ok() {
                baked = true;
                let _ = boot_intro::sync_mask_cache(&shared.root, &cfg.mask, shared.canvas);
            }
        }
        Ok(Response::json(200, status_json(shared, &cfg, baked)))
    })();
    handled.unwrap_or_else(|response| response)
}

pub(crate) fn upload_mask(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if request.body.is_empty() {
            return Err(Response::error(400, "遮罩图片为空"));
        }
        if request.body.len() > shared.upload_limit() {
            let mb = (shared.upload_limit() / (1024 * 1024)).max(1);
            return Err(Response::error(413, format!("遮罩图片超过 {mb}MB 上限")));
        }
        if png_size(&request.body).is_none() {
            return Err(Response::error(400, "开机遮罩只支持 PNG 图片"));
        }
        boot_intro::save_custom_mask(&shared.root, &request.body)
            .map_err(|e| Response::error(500, e))?;
        boot_intro::sync_mask_cache(&shared.root, "custom", shared.canvas)
            .map_err(|e| Response::error(400, e))?;

        let mut cfg = boot_intro::read_config(&shared.root);
        cfg.mask = "custom".to_string();
        boot_intro::write_config(&shared.root, &cfg)
            .map_err(|e| Response::error(500, e))?;

        Ok(Response::json(200, status_json(shared, &cfg, false)))
    })();
    handled.unwrap_or_else(|response| response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::http::Method;
    use crate::web::test_support::{json_request, request, test_shared, with_slot_header};

    #[test]
    fn paperplane_boot_intro_reports_available_and_accepts_static_config() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let shared = test_shared(root.clone());

        let info = super::info(&shared, &request(Method::Get, "/api/boot-intro", ""));
        assert_eq!(info.status, 200);
        let value: serde_json::Value = serde_json::from_slice(&info.body).unwrap();
        assert_eq!(value["available"], true);
        assert_eq!(value["mode"], "static");

        let save = super::save(
            &shared,
            &with_slot_header(json_request(
                Method::Post,
                "/api/boot-intro",
                serde_json::json!({ "mode": "static", "nintendo": false }),
            )),
        );
        assert_eq!(save.status, 200, "{}", String::from_utf8_lossy(&save.body));
        let stored = boot_intro::read_config(&root);
        assert_eq!(stored.mode, BootIntroMode::Static);
        assert!(!stored.nintendo);

        let mut mask_req = with_slot_header(request(Method::Put, "/api/boot-intro/mask", ""));
        mask_req.body = b"not-a-png".to_vec();
        assert_eq!(super::upload_mask(&shared, &mask_req).status, 400);
        assert!(!root.join(boot_intro::CUSTOM_MASK_REL).exists());
    }

    #[test]
    fn wave_anim_defaults_on_round_trips_and_gives_way_to_gba_bios() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let shared = test_shared(root.clone());

        let info: serde_json::Value = serde_json::from_slice(
            &super::info(&shared, &request(Method::Get, "/api/boot-intro", "")).body,
        )
        .unwrap();
        assert_eq!(info["wave_anim"], true, "wave must default on");
        assert_eq!(info["wave_supported"], true);

        // Explicitly turning the wave off persists as off.
        let save = super::save(
            &shared,
            &with_slot_header(json_request(
                Method::Post,
                "/api/boot-intro",
                serde_json::json!({ "mode": "static", "wave_anim": false }),
            )),
        );
        assert_eq!(save.status, 200, "{}", String::from_utf8_lossy(&save.body));
        let saved: serde_json::Value = serde_json::from_slice(&save.body).unwrap();
        assert_eq!(saved["wave_anim"], false);
        assert!(!boot_intro::read_config(&root).wave_anim);

        // Omitting `wave_anim` keeps the stored value (off).
        let keep = super::save(
            &shared,
            &with_slot_header(json_request(
                Method::Post,
                "/api/boot-intro",
                serde_json::json!({ "mode": "static", "nintendo": true }),
            )),
        );
        assert_eq!(keep.status, 200, "{}", String::from_utf8_lossy(&keep.body));
        assert!(!boot_intro::read_config(&root).wave_anim);

        // Turning it back on round-trips.
        let on = super::save(
            &shared,
            &with_slot_header(json_request(
                Method::Post,
                "/api/boot-intro",
                serde_json::json!({ "mode": "static", "wave_anim": true }),
            )),
        );
        assert_eq!(on.status, 200, "{}", String::from_utf8_lossy(&on.body));
        assert!(boot_intro::read_config(&root).wave_anim);

        let bad = super::save(
            &shared,
            &with_slot_header(json_request(
                Method::Post,
                "/api/boot-intro",
                serde_json::json!({ "mode": "static", "wave_anim": "yes" }),
            )),
        );
        assert_eq!(bad.status, 400);

        // A config hand-edited to `gba_bios` + `wave_anim=1` reports wave off.
        std::fs::write(
            root.join(boot_intro::CONF_REL),
            "mode=gba_bios\nwave_anim=1\n",
        )
        .unwrap();
        let info: serde_json::Value = serde_json::from_slice(
            &super::info(&shared, &request(Method::Get, "/api/boot-intro", "")).body,
        )
        .unwrap();
        assert_eq!(info["mode"], "gba_bios");
        assert_eq!(info["wave_anim"], false);
    }
}
