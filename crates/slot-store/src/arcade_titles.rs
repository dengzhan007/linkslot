//! Chinese display titles for the arcade cabinet marquee.
//!
//! Arcade ROMs have no display-name metadata; the FBNeo DAT title is English.
//! The cabinet marquee gets a separate set/stem → 中文名 table so the carousel
//! and info card can keep the DAT title while only the red-boxed marquee changes.
//! The table is compiled in and can be extended by editing
//! `translations/arcade-marquee.zh-CN.json`.

use std::collections::HashMap;
use std::sync::OnceLock;

static TITLES: OnceLock<HashMap<String, String>> = OnceLock::new();

fn titles() -> &'static HashMap<String, String> {
    TITLES.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../translations/arcade-marquee.zh-CN.json"
        ))
        .unwrap_or_default()
    })
}

/// Short Chinese name for a set/stem, or `None` when this pack has no mapping.
pub fn marquee(stem: &str) -> Option<&'static str> {
    titles()
        .get(&stem.to_ascii_lowercase())
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_arcade_sets_have_short_chinese_names() {
        assert_eq!(marquee("nbbatman"), Some("忍者棒球"));
        assert_eq!(marquee("batcirj"), Some("战斗回路"));
        assert_eq!(marquee("ddtod"), Some("龙与地下城 毁灭之塔"));
        assert_eq!(marquee("ssriders"), Some("落日骑士"));
        assert_eq!(marquee("tmnt2"), Some("忍者神龟 时空神龟"));
        assert_eq!(marquee("NBBATMAN"), Some("忍者棒球"));
        assert_eq!(marquee("not-a-real-set"), None);
    }

    #[test]
    fn the_pack_mapping_is_not_a_tiny_sample() {
        assert!(
            titles().len() >= 200,
            "expected the full front-end pack, got {} sets",
            titles().len()
        );
    }
}
