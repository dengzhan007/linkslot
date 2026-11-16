//! Phase 2 achievement data for the Web page.
//!
//! `/api/achievements` lists installed definitions (the game picker);
//! `/api/achievements/game?platform=FC&stem=...` returns one game's rows and
//! unlocks. Both are read-only: definitions are user data and the handlers
//! never create or rewrite them.

use serde_json::json;

use crate::cheevos;
use crate::web::http::{self, Request, Response};
use crate::web::Shared;

pub fn list(shared: &Shared, _request: &Request) -> Response {
    let games: Vec<serde_json::Value> = cheevos::installed_games(&shared.root)
        .into_iter()
        .map(|game| {
            json!({
                "platform": game.platform,
                "stem": game.stem,
                "title": game.title,
                "sha256": game.sha256,
                "total": game.total,
                "unlocked": game.unlocked,
                "points": game.points,
            })
        })
        .collect();
    Response::json(
        200,
        json!({
            "schema": cheevos::SCHEMA,
            "games": games,
        }),
    )
}

pub fn badge(shared: &Shared, request: &Request) -> Response {
    let platform = match query(request, "platform") {
        Ok(Some(value)) => value.to_ascii_uppercase(),
        Ok(None) => return Response::error(400, "缺少 platform 参数"),
        Err(response) => return response,
    };
    let sha256 = match query(request, "sha256") {
        Ok(Some(value)) => value.to_ascii_lowercase(),
        Ok(None) => return Response::error(400, "缺少 sha256 参数"),
        Err(response) => return response,
    };
    let id = match query(request, "id") {
        Ok(Some(value)) => value,
        Ok(None) => return Response::error(400, "缺少 id 参数"),
        Err(response) => return response,
    };
    if platform.is_empty()
        || !platform.chars().all(|character| character.is_ascii_alphanumeric())
        || sha256.len() != 64
        || !sha256.chars().all(|character| character.is_ascii_hexdigit())
        || id.is_empty()
        || id.len() > 10
        || !id.chars().all(|character| character.is_ascii_digit())
    {
        return Response::error(400, "成就图标参数不合法");
    }
    let path = shared
        .root
        .join("linkSlot/Achievements/badges")
        .join(&platform)
        .join(&sha256)
        .join(format!("{id}.png"));
    match std::fs::read(path) {
        Ok(bytes) => Response::new(200, "image/png", bytes)
            .with_header("Cache-Control", "public, max-age=86400"),
        Err(_) => Response::error(404, "没有该成就图标"),
    }
}

pub fn game(shared: &Shared, request: &Request) -> Response {
    let platform = match query(request, "platform") {
        Ok(Some(value)) => value,
        Ok(None) => return Response::error(400, "缺少 platform 参数"),
        Err(response) => return response,
    };
    let sha256 = match query(request, "sha256") {
        Ok(Some(value)) => Some(value),
        Ok(None) => None,
        Err(response) => return response,
    };
    let stem = match query(request, "stem") {
        Ok(Some(value)) => Some(value),
        Ok(None) => None,
        Err(response) => return response,
    };
    let set = if let Some(sha256) = sha256 {
        match cheevos::load_for_sha(&shared.root, &platform, &sha256) {
            Ok(Some(set)) => set,
            Ok(None) => return Response::error(404, "该游戏没有成就定义"),
            Err(error) => return Response::error(400, error),
        }
    } else if let Some(stem) = stem.as_deref() {
        match cheevos::load_for_stem(&shared.root, &platform, stem) {
            Ok(Some(set)) => set,
            Ok(None) => return Response::error(404, "该游戏没有成就定义"),
            Err(error) => return Response::error(400, error),
        }
    } else {
        return Response::error(400, "缺少 sha256 或 stem 参数");
    };
    let unlocks = cheevos::load_unlocks(&shared.root, &set.game.platform, &set.game.sha256);
    let achievements: Vec<serde_json::Value> = set
        .rules
        .iter()
        .map(|rule| {
            let at = unlocks.unlocks.get(&rule.id).copied();
            let badge = rule
                .id
                .rsplit(':')
                .next()
                .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
                .map(|id| {
                    format!(
                        "/api/achievements/badge?platform={}&sha256={}&id={id}",
                        set.game.platform, set.game.sha256
                    )
                });
            json!({
                "id": rule.id,
                "title": rule.title,
                "description": rule.description,
                "points": rule.points,
                "unlocked": at.is_some(),
                "at": at,
                "badge": badge,
            })
        })
        .collect();
    let total = set.rules.len() as u32;
    let unlocked = set
        .rules
        .iter()
        .filter(|rule| unlocks.unlocks.contains_key(&rule.id))
        .count() as u32;
    let points: u32 = set
        .rules
        .iter()
        .filter(|rule| unlocks.unlocks.contains_key(&rule.id))
        .map(|rule| rule.points)
        .sum();
    let stem_label = stem.unwrap_or_else(|| set.game.sha256.clone());
    Response::json(
        200,
        json!({
            "schema": cheevos::SCHEMA,
            "game": {
                "platform": set.game.platform,
                "stem": stem_label,
                "title": set.game.title.unwrap_or_else(|| stem_label.clone()),
                "sha256": set.game.sha256,
            },
            "summary": {
                "unlocked": unlocked,
                "total": total,
                "points": points,
            },
            "achievements": achievements,
        }),
    )
}

fn query(request: &Request, name: &str) -> Result<Option<String>, Response> {
    http::query_param(request, name).map_err(|error| Response::error(error.status, error.message))
}
