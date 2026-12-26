//! Web API endpoints for platform-switch sound effect schemes.
//!
//! - `GET  /api/sfx`         -> returns config, defaults, targets, built-in sounds & uploaded files
//! - `POST /api/sfx`         -> validates & saves full `SwitchSfxConfig`, triggers live reload
//! - `POST /api/sfx/mode`    -> quick-switches `active_profile_id` / `enabled` / `volume`
//! - `PUT  /api/sfx/upload`  -> uploads a custom WAV/OGG/MP3 clip under `linkSlot/Config/switch_sfx/`
//! - `GET  /api/sfx/preview` -> renders a sound spec or (profile, target) as `audio/wav` for browser audition


use serde_json::json;

use crate::switch_sfx::{
    self, SwitchSfxConfig, BUILTIN_SOUNDS, TARGET_KEYS,
};
use crate::web::http::{self, Request, Response};
use crate::web::Shared;

pub fn info(shared: &Shared, _request: &Request) -> Response {
    let config = switch_sfx::read_config(&shared.root);
    let custom_files = switch_sfx::list_custom_files(&shared.root);
    let targets: Vec<_> = TARGET_KEYS
        .iter()
        .map(|(k, label)| json!({ "key": k, "label": label }))
        .collect();
    let builtin_sounds: Vec<_> = BUILTIN_SOUNDS
        .iter()
        .map(|(spec, label)| json!({ "spec": spec, "label": label }))
        .collect();
    Response::json(
        200,
        json!({
            "config": config,
            "defaults": SwitchSfxConfig::default(),
            "targets": targets,
            "builtin_sounds": builtin_sounds,
            "custom_files": custom_files,
        }),
    )
}

pub fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let cfg: SwitchSfxConfig = serde_json::from_value(value)
            .map_err(|error| Response::error(400, format!("音效配置格式无效：{error}")))?;
        let saved = switch_sfx::write_config(&shared.root, &cfg)
            .map_err(|error| Response::error(500, error))?;
        shared
            .bump_sfx_generation()
            .map_err(|error| Response::error(503, format!("通知音效重载失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "config": saved,
                "custom_files": switch_sfx::list_custom_files(&shared.root),
            }),
        ))
    })();
    handled.unwrap_or_else(|r| r)
}

pub fn switch_mode(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let mut cfg = switch_sfx::read_config(&shared.root);
        if let Some(enabled) = value.get("enabled").and_then(|v| v.as_bool()) {
            cfg.enabled = enabled;
        }
        if let Some(volume) = value.get("volume").and_then(|v| v.as_u64()) {
            cfg.volume = (volume as u8).clamp(1, 100);
        }
        if let Some(pid) = value
            .get("profile_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !cfg.profiles.iter().any(|p| p.id == pid) {
                return Err(Response::error(404, "指定的音效方案不存在"));
            }
            cfg.active_profile_id = pid.to_string();
        }
        let saved = switch_sfx::write_config(&shared.root, &cfg)
            .map_err(|error| Response::error(500, error))?;
        shared
            .bump_sfx_generation()
            .map_err(|error| Response::error(503, format!("通知音效重载失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "config": saved,
            }),
        ))
    })();
    handled.unwrap_or_else(|r| r)
}

pub fn upload(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let name = http::query_param(request, "name")
            .map_err(|error| Response::error(error.status, error.message))?
            .unwrap_or_else(|| "custom.wav".to_string());
        let saved_name = switch_sfx::save_custom_file(&shared.root, &name, &request.body)
            .map_err(|error| Response::error(400, error))?;
        shared
            .bump_sfx_generation()
            .map_err(|error| Response::error(503, format!("通知音效重载失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "filename": saved_name,
                "spec": format!("file:{saved_name}"),
                "custom_files": switch_sfx::list_custom_files(&shared.root),
            }),
        ))
    })();
    handled.unwrap_or_else(|r| r)
}

pub fn preview(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let spec_param = http::query_param(request, "spec")
            .map_err(|error| Response::error(error.status, error.message))?;
        let spec = if let Some(s) = spec_param.filter(|s| !s.trim().is_empty()) {
            let trimmed = s.trim().to_string();
            if !switch_sfx::is_valid_spec(&trimmed) {
                return Err(Response::error(400, "无效的音效标识"));
            }
            trimmed
        } else {
            let cfg = switch_sfx::read_config(&shared.root);
            let profile = http::query_param(request, "profile")
                .map_err(|error| Response::error(error.status, error.message))?;
            let target = http::query_param(request, "target")
                .map_err(|error| Response::error(error.status, error.message))?
                .unwrap_or_else(|| "default".to_string());
            switch_sfx::resolve_spec(&cfg, profile.as_deref(), &target)
        };
        let mono = switch_sfx::render_spec_mono_48k(Some(&shared.root), &spec);
        let wav = switch_sfx::encode_wav_mono_48k(&mono);
        Ok(Response::new(200, "audio/wav", wav).with_header("Cache-Control", "no-store"))
    })();
    handled.unwrap_or_else(|r| r)
}
