//! `GET /api/achievements`: the persisted achievement state, for the Web page.
//!
//! The handler is read-only: it reads the unlock file and the totals cache but
//! never writes either. Live counts (carts, saves) are recomputed because the
//! page can be opened after a Web upload/delete; playtime totals come from the
//! cache, falling back to a one-off scan when the cache is missing.

use serde_json::json;

use crate::web::http::{Request, Response};
use crate::web::Shared;

use crate::achievements;

pub fn list(shared: &Shared, _request: &Request) -> Response {
    let root = &shared.root;
    let unlocks = achievements::load_unlocks(root);

    let carts = slot_store::scan_quiet(root).unwrap_or_default();
    let mut platforms: Vec<slot_store::Platform> = Vec::new();
    for cart in &carts {
        if !platforms.contains(&cart.platform) {
            platforms.push(cart.platform);
        }
    }
    let carts = carts.len() as u64;
    let platforms = platforms.len().min(6) as u8;

    // The totals cache is the normal path; a first boot or a deleted cache
    // falls back to the same scan the device does once.
    let mut totals = achievements::load_totals(root).unwrap_or_else(|| {
        let (seconds, plays, games) = achievements::scan_playtime(root);
        achievements::Totals {
            schema: achievements::SCHEMA,
            seconds,
            plays,
            games_played: games,
            ..achievements::Totals::default()
        }
    });
    totals.schema = achievements::SCHEMA;
    totals.carts = carts;
    totals.platforms = platforms;
    totals.saves = achievements::count_saves(root);

    let items: Vec<serde_json::Value> = achievements::ACHIEVEMENTS
        .iter()
        .map(|achievement| {
            let unlocked_at = unlocks.unlocks.get(achievement.id).copied();
            let (value, target) = achievements::rule_progress(&achievement.rule, &totals);
            json!({
                "id": achievement.id,
                "name_key": achievement.name_key,
                "desc_key": achievement.desc_key,
                "unit_key": achievements::unit_key(&achievement.rule),
                "points": achievement.points,
                "unlocked": unlocked_at.is_some(),
                "at": unlocked_at,
                "progress": { "value": value, "target": target },
            })
        })
        .collect();

    Response::json(
        200,
        json!({
            "schema": achievements::SCHEMA,
            "summary": {
                "unlocked": achievements::unlocked_count(&unlocks),
                "total": achievements::ACHIEVEMENTS.len(),
                "points": achievements::total_points(&unlocks),
            },
            "totals": {
                "seconds": totals.seconds,
                "plays": totals.plays,
                "games": totals.games_played,
                "carts": totals.carts,
                "saves": totals.saves,
                "platforms": totals.platforms,
            },
            "achievements": items,
        }),
    )
}
