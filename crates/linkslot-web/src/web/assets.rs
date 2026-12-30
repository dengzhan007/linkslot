//! Web manager assets.
//!
//! Desktop/host builds embed the pages so they remain a single self-contained
//! executable.  The H700 device build (`external-assets`) keeps the large
//! static pages and browser-emulator bundles on the card under
//! `System/linkSlot/assets/web/`; the Web server is opened only on demand, so
//! these bytes are never part of the boot pre-read or first frame.

use crate::web::http::Response;

#[cfg(not(feature = "external-assets"))]
pub const INDEX_HTML: &str = include_str!("static/index.html");
#[cfg(not(feature = "external-assets"))]
pub const APP_CSS: &str = include_str!("static/app.css");
#[cfg(not(feature = "external-assets"))]
pub const APP_JS: &str = include_str!("static/app.js");
#[cfg(not(feature = "external-assets"))]
pub const ICON_SVG: &str = include_str!("static/icon.svg");

/// The browser-play page and its offline emulator runtime.
#[cfg(not(feature = "external-assets"))]
pub const PLAY_HTML: &str = include_str!("play_page/play.html");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_CSS: &str = include_str!("play_page/play.css");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_JS: &str = include_str!("play_page/play.js");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_LOADER_JS: &str = include_str!("play_data/loader.js");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_EMULATOR_JS: &str = include_str!("play_data/emulator.min.js");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_EMULATOR_CSS: &str = include_str!("play_data/emulator.min.css");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_VERSION_JSON: &str = include_str!("play_data/version.json");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_LOCALIZATION_ZH: &str = include_str!("play_data/localization/zh-CN.json");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_EXTRACT_7Z: &str = include_str!("play_data/compression/extract7z.js");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_EXTRACT_ZIP: &str = include_str!("play_data/compression/extractzip.js");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_MGBA_DATA: &[u8] = include_bytes!("play_data/cores/mgba-legacy-wasm.data");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_GAMBATTE_DATA: &[u8] = include_bytes!("play_data/cores/gambatte-legacy-wasm.data");
#[cfg(not(feature = "external-assets"))]
pub const PLAY_FCEUMM_DATA: &[u8] = include_bytes!("play_data/cores/fceumm-legacy-wasm.data");

/// The mod developer reference, kept off the manager page so the mods tab stays
/// a management screen instead of a 600-line documentation wall.
pub const MOD_DOCS_HTML: &str = include_str!(concat!(env!("OUT_DIR"), "/mod-docs.html"));
pub const MOD_DOCS_CSS: &str = include_str!("doc_page/mod-docs.css");
pub const MOD_DOCS_JS: &str = include_str!("doc_page/mod-docs.js");
/// App cartridge developer guide.  The canonical Markdown lives in
/// `doc/app-cart-developer-guide.md`; the build script embeds both its rendered
/// HTML page and the Markdown download.
pub const APP_DOCS_HTML: &str = include_str!(concat!(env!("OUT_DIR"), "/app-docs.html"));
pub const APP_DOCS_MD: &str = include_str!(concat!(env!("OUT_DIR"), "/app-docs.md"));
pub const APP_DOCS_CSS: &str = include_str!("doc_page/app-docs.css");

#[cfg(not(feature = "external-assets"))]
const CACHE_CONTROL: &str = "no-store";
/// The core blob is big and versioned with the firmware; let the browser keep
/// it for a day so a second visit does not re-download a megabyte.
#[cfg(not(feature = "external-assets"))]
const CORE_CACHE_CONTROL: &str = "private, max-age=86400";

/// Identity of this build's embedded Web manager scripts.  Dirty local builds get a suffix so
/// editing the importer without committing never reuses the previous clean build's URL.
pub(crate) fn asset_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            let hash = env!("SLOT_GIT_HASH");
            if env!("SLOT_GIT_DIRTY") == "1" {
                format!("{hash}-dirty")
            } else {
                hash.to_string()
            }
        })
        .as_str()
}

/// Version-stamp the manager page's CSS/JS URLs with the build identity.  The
/// plain `/app.js` URL was reused across firmware upgrades, so a stale browser
/// copy of the old mod importer could silently drop newer mod-owned artwork
/// (`sync-pcb-*.png`).  A per-build query makes every upgrade a fresh URL even
/// if an intermediate cache ignored `no-store`.  The same identity is embedded
/// as a meta tag and returned by `/api/status` so an already-open page can
/// notice that the device now serves a newer manager and offer a refresh.
#[cfg(not(feature = "external-assets"))]
fn index_html() -> &'static str {
    static HTML: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HTML.get_or_init(|| INDEX_HTML.replace("__SLOT_ASSET_VERSION__", asset_version()))
        .as_str()
}

/// Serve the manager page.  The Web UI keeps the original cyan SaveContinue
/// style; the device's paper/warm preset only affects the handheld UI.
#[cfg(not(feature = "external-assets"))]
pub fn route_with_theme(path: &str, _theme: &str) -> Response {
    if path != "/" && path != "/index.html" {
        return route(path);
    }
    Response::new(
        200,
        "text/html; charset=utf-8",
        index_html().as_bytes().to_vec(),
    )
    .with_header("Cache-Control", CACHE_CONTROL)
}

#[cfg(not(feature = "external-assets"))]
pub fn route(path: &str) -> Response {
    let response = match path {
        "/" | "/index.html" => text("text/html; charset=utf-8", index_html()),
        "/app.css" => text("text/css; charset=utf-8", APP_CSS),
        "/app.js" => text("application/javascript; charset=utf-8", APP_JS),
        "/icon.svg" | "/favicon.svg" | "/favicon.ico" => text("image/svg+xml", ICON_SVG),
        "/play" | "/play/" | "/play/index.html" => text("text/html; charset=utf-8", PLAY_HTML),
        "/play/app.css" => text("text/css; charset=utf-8", PLAY_CSS),
        "/play/app.js" => text("application/javascript; charset=utf-8", PLAY_JS),
        "/mod-docs" | "/mod-docs/" | "/mod-docs/index.html" => {
            text("text/html; charset=utf-8", MOD_DOCS_HTML)
        }
        "/mod-docs/app.css" => text("text/css; charset=utf-8", MOD_DOCS_CSS),
        "/mod-docs/app.js" => text("application/javascript; charset=utf-8", MOD_DOCS_JS),
        "/app-docs" | "/app-docs/" | "/app-docs/index.html" => {
            text("text/html; charset=utf-8", APP_DOCS_HTML)
        }
        "/app-docs/app.css" => text("text/css; charset=utf-8", APP_DOCS_CSS),
        "/app-docs/guide.md" => Response::new(
            200,
            "text/markdown; charset=utf-8",
            APP_DOCS_MD.as_bytes().to_vec(),
        )
        .with_header(
            "Content-Disposition",
            crate::web::http::content_disposition("attachment", "linkslot-app-dev-guide.md"),
        ),
        "/play/data/loader.js" => text("application/javascript; charset=utf-8", PLAY_LOADER_JS),
        "/play/data/emulator.min.js" => {
            text("application/javascript; charset=utf-8", PLAY_EMULATOR_JS)
        }
        "/play/data/emulator.min.css" => text("text/css; charset=utf-8", PLAY_EMULATOR_CSS),
        "/play/data/version.json" => {
            text("application/json; charset=utf-8", PLAY_VERSION_JSON)
        }
        "/play/data/localization/zh-CN.json" => {
            text("application/json; charset=utf-8", PLAY_LOCALIZATION_ZH)
        }
        "/play/data/compression/extract7z.js" => {
            text("application/javascript; charset=utf-8", PLAY_EXTRACT_7Z)
        }
        "/play/data/compression/extractzip.js" => {
            text("application/javascript; charset=utf-8", PLAY_EXTRACT_ZIP)
        }
        "/play/data/cores/mgba-legacy-wasm.data" => {
            return Response::new(200, "application/octet-stream", PLAY_MGBA_DATA.to_vec())
                .with_header("Cache-Control", CORE_CACHE_CONTROL);
        }
        "/play/data/cores/gambatte-legacy-wasm.data" => {
            return Response::new(200, "application/octet-stream", PLAY_GAMBATTE_DATA.to_vec())
                .with_header("Cache-Control", CORE_CACHE_CONTROL);
        }
        "/play/data/cores/fceumm-legacy-wasm.data" => {
            return Response::new(200, "application/octet-stream", PLAY_FCEUMM_DATA.to_vec())
                .with_header("Cache-Control", CORE_CACHE_CONTROL);
        }
        _ => Response::text(404, "text/plain; charset=utf-8", "页面不存在"),
    };
    response.with_header("Cache-Control", CACHE_CONTROL)
}

#[cfg(not(feature = "external-assets"))]
fn text(content_type: &'static str, body: &'static str) -> Response {
    Response::new(200, content_type, body.as_bytes().to_vec())
}

#[cfg(feature = "external-assets")]
#[path = "disk_assets.rs"]
mod disk_assets;

/// Device entry point: serve card-backed Web resources relative to the card
/// root.  The embedded build ignores `_root` and serves its compiled assets.
pub fn route_from_root(root: &std::path::Path, path: &str, _theme: &str) -> Response {
    #[cfg(feature = "external-assets")]
    {
        return disk_assets::route(root, path);
    }
    #[cfg(not(feature = "external-assets"))]
    {
        let _ = root;
        route_with_theme(path, _theme)
    }
}

#[cfg(all(test, not(feature = "external-assets")))]
mod tests {
    use super::*;

    /// The page has to be able to translate itself: a dictionary loader, the
    /// four tagging attributes and the function that applies them.
    #[test]
    fn the_manager_page_keeps_the_original_cyan_theme() {
        let body = route_with_theme("/", "paper");
        let body = String::from_utf8_lossy(&body.body);
        assert!(body.contains("data-theme=\"cyan\""));
        assert!(body.contains("content=\"#1a1a2e\""));
        assert!(!body.contains("data-theme=\"paper\""));
        assert!(!body.contains("data-theme=\"warm\""));
    }

    #[test]
    fn the_page_carries_its_own_i18n_layer() {
        for needle in [
            "function loadI18n(",
            "function applyI18n(",
            "function t(key, params)",
            "data-i18n=",
            "data-i18n-placeholder=",
            "data-i18n-title=",
            "data-i18n-aria=",
            "/api/i18n",
        ] {
            assert!(
                APP_JS.contains(needle) || INDEX_HTML.contains(needle),
                "the i18n layer is missing {needle}"
            );
        }
        // Translations are text, never markup.
        assert!(!APP_JS.contains("innerHTML = t("), "a translation is injected as HTML");
        // The long developer reference lives on its own page with a hand-written
        // English sibling; the manager page only links to it.
        assert!(MOD_DOCS_HTML.contains("id=\"docsEn\""));
        assert!(MOD_DOCS_JS.contains("docsEn"));
        assert!(INDEX_HTML.contains("href=\"/mod-docs\""));
        // The Chinese page must survive a failed load.
        assert!(INDEX_HTML.contains(">概览<"), "the Chinese fallback markup is gone");
        // The cover editor must not paint a black matte over the uncovered
        // sticker area; the cartridge colour shows through instead.
        assert!(!APP_JS.contains("ctx.fillStyle = '#141424'"));
        assert!(APP_JS.contains("canvas.style.backgroundColor"));
    }

    /// Every `data-i18n` / `t("web.…")` key must exist in both tables, or the
    /// page shows a key name to the user.
    #[test]
    fn every_tagged_key_exists_in_both_languages() {
        use slot_i18n::Language;
        let mut keys: Vec<&str> = Vec::new();
        for attr in ["data-i18n", "data-i18n-placeholder", "data-i18n-title", "data-i18n-aria"] {
            let needle = format!("{attr}=\"");
            let mut rest = INDEX_HTML;
            while let Some(at) = rest.find(&needle) {
                rest = &rest[at + needle.len()..];
                let Some(end) = rest.find('"') else { break };
                keys.push(&rest[..end]);
            }
        }
        assert!(keys.len() > 100, "only {} tagged nodes", keys.len());
        let mut missing = Vec::new();
        for key in keys {
            for lang in Language::ALL {
                if slot_i18n::t_opt(lang, key).is_none() {
                    missing.push(format!("{key} ({})", lang.code()));
                }
            }
        }
        assert!(missing.is_empty(), "missing translations: {missing:?}");
    }

    /// Keys built in `app.js` must resolve too: a missing entry would paint the
    /// raw `web.…` key into a toast, button or table cell.  Scan every quoted
    /// `web.` literal so the explicit `labelKey` fields for mod categories are
    /// covered as well.
    #[test]
    fn every_dynamic_key_exists_in_both_languages() {
        use slot_i18n::Language;
        let mut keys: Vec<&str> = Vec::new();
        let mut rest = APP_JS;
        while let Some(at) = rest.find("'web.") {
            rest = &rest[at + 1..];
            let Some(end) = rest.find('\'') else { break };
            let key = &rest[..end];
            let valid = key
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_');
            if valid && !keys.contains(&key) {
                keys.push(key);
            }
        }
        assert!(keys.len() > 350, "only {} dynamic keys", keys.len());
        let mut missing = Vec::new();
        for key in keys {
            // These are runtime prefixes (for example `shape_` + `rect`);
            // the concrete suffixed keys are checked by the HTML test.
            if key.ends_with('_') {
                continue;
            }
            for lang in Language::ALL {
                if slot_i18n::t_opt(lang, key).is_none() {
                    missing.push(format!("{key} ({})", lang.code()));
                }
            }
        }
        assert!(missing.is_empty(), "missing dynamic translations: {missing:?}");
    }

    #[test]
    fn manager_assets_are_version_stamped_and_never_cached() {
        let version = asset_version();
        let page = route_with_theme("/", "cyan");
        let body = String::from_utf8_lossy(&page.body);
        assert!(body.contains(&format!("/app.css?v={version}")));
        assert!(body.contains(&format!("/app.js?v={version}")));
        assert!(body.contains(&format!(
            "<meta name=\"slot-asset-version\" content=\"{version}\">"
        )));
        assert!(body.contains("id=\"webUpdateNotice\""));
        assert!(body.contains("id=\"webUpdateRefresh\""));
        assert!(APP_JS.contains("meta[name=\"slot-asset-version\"]"));
        assert!(APP_JS.contains("function checkPageUpdate("));
        assert!(APP_JS.contains("status.web.asset_version"));
        assert!(APP_JS.contains("window.location.reload()"));
        assert!(!body.contains("__SLOT_ASSET_VERSION__"));
        let uncached = |response: &Response| {
            response.headers.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("cache-control") && value == "no-store"
            })
        };
        assert!(uncached(&page), "the stamped manager HTML must not be cached");
        for path in ["/app.js", "/app.css"] {
            let asset = route(path);
            assert_eq!(asset.status, 200);
            assert!(uncached(&asset), "{path} must not be cached across upgrades");
        }
        let direct = route("/index.html");
        assert!(String::from_utf8_lossy(&direct.body).contains(&format!("/app.js?v={version}")));
    }

    #[test]
    fn assets_are_embedded() {
        assert!(INDEX_HTML.len() > 1000, "index.html looks empty");
        assert!(APP_CSS.len() > 2000, "app.css looks empty");
        assert!(APP_JS.len() > 2000, "app.js looks empty");
        assert!(ICON_SVG.contains("<svg"), "icon.svg is not SVG");
    }

    #[test]
    fn version_labels_append_the_validated_dev_suffix() {
        assert!(APP_JS.contains("function slotVersionLabel(status, leadingV)"));
        assert!(APP_JS.contains("var dev = status.slot_dev ? '-' + status.slot_dev : '';"));
        assert!(APP_JS.contains("$('aboutSlot').textContent = slotVersionLabel(status, false);"));
        assert!(APP_JS.contains("$('ovVersion').textContent = slotVersionLabel(status, true);"));
        assert!(APP_JS.contains("$('slotVersion').textContent = slotVersionLabel(status, true);"));
        // The two visible formats are 1.4.6-dev-004 (About) and
        // v1.4.6-dev-004 (header/overview); release statuses have no suffix.
        assert!(APP_JS.contains("return prefix + status.slot + dev;"));
    }

    #[test]
    fn the_game_detail_page_shows_a_separate_square_box_front() {
        // Box front artwork is its own asset: it must not replace the wide
        // cartridge-label cover in the detail dialog.
        for needle in [
            "id=\"romDialogBoxFront\"",
            "id=\"romDialogNoBoxFront\"",
            "id=\"romBoxFrontPick\"",
            "id=\"romBoxFrontRemove\"",
            "id=\"romBoxFrontInput\"",
            "id=\"romDialogCover\"",
        ] {
            assert!(INDEX_HTML.contains(needle), "index.html is missing {needle}");
        }
        for needle in [
            "/api/rom/box-front",
            "function renderRomDialogBoxFront",
            "function uploadBoxFront",
            "function removeBoxFront",
        ] {
            assert!(APP_JS.contains(needle), "app.js is missing {needle}");
        }
        assert!(APP_CSS.contains(".rom-box-front-frame"));
        assert!(APP_CSS.contains("aspect-ratio: 1 / 1"));
    }

    /// Adding a game is a platform choice in the library page. Every machine
    /// the shelf scans must be selectable there, and the filter must offer it
    /// too, or a freshly uploaded SFC game would be invisible.
    ///
    /// 遍历 `BUILTIN` 而不是 `ALL`：街机 / NeoGeo 要靠平台包才会被扫描（见
    /// `slot_store::platform_packs`），而 Web 库本阶段既不上传也不筛选它们。
    /// TODO(phase 4): 柜子入口做好后，这里要跟着 `available_platforms` 走。
    #[test]
    fn the_library_page_offers_every_platform() {
        for platform in slot_store::Platform::BUILTIN {
            let name = platform.dir_name();
            assert!(
                INDEX_HTML.contains(&format!("data-platform=\"{name}\"")),
                "the library filter is missing {name}"
            );
            assert!(
                INDEX_HTML.contains(&format!("<option value=\"{name}\"")),
                "the add-game dialog is missing {name}"
            );
            assert!(
                APP_JS.contains(&format!("{name}:")),
                "app.js has no add/extension entry for {name}"
            );
        }
    }

    #[test]
    fn the_play_page_is_embedded_with_its_offline_runtime() {
        assert!(PLAY_HTML.contains("id=\"game\""), "play.html has no stage");
        assert!(PLAY_HTML.contains("/play/app.js"));
        assert!(PLAY_CSS.contains(".stage"));
        assert!(PLAY_JS.contains("/api/play/rom"));
        assert!(PLAY_JS.contains("/api/play/save"));
        assert!(PLAY_JS.contains("/play/data/loader.js"));
        // The battery save is synced silently: no panel, no manual button.
        assert!(!PLAY_HTML.contains("立即写回"), "the save panel came back");
        assert!(!PLAY_HTML.contains("write-back"), "the save button came back");
        assert!(!PLAY_HTML.contains("data-act=\"save\""), "the pause save button came back");
        assert!(PLAY_JS.contains("SAVE_SYNC_MS"), "the silent sweep is gone");
        // The device's stamp is an opaque digest; Number() would turn it into
        // NaN and every write-back into a 409.
        assert!(PLAY_JS.contains("state.saveStamp = response.headers.get('X-Save-Stamp')"));
        assert!(!PLAY_JS.contains("Number(response.headers.get('X-Save-Stamp')"));
        // Two-player Famicom: a second pad mapping and the toggle that swaps
        // the running emulator over to it.
        assert!(PLAY_JS.contains("DEFAULT_P2"));
        assert!(PLAY_JS.contains("TWO_PLAYER_P1"));
        assert!(PLAY_JS.contains("applyTwoPlayer"));
        assert!(PLAY_JS.contains("EJS_defaultControls"));
        assert!(PLAY_JS.contains("value: 'j'"), "1P J is not mapped");
        assert!(PLAY_JS.contains("value: '1'"), "2P 1 is not mapped");
        assert!(PLAY_HTML.contains("P1："), "the 1P WASD/JKL hint is missing");
        assert!(PLAY_HTML.contains("数字 1–6"), "the 2P number hint is missing");
        assert!(PLAY_HTML.contains("id=\"two-player\""));
        assert!(PLAY_HTML.contains("双人同屏（FC）"));
        // Two gamepads: the first is player 1, the second only drives player 2
        // while the two-player mapping exists.
        assert!(PLAY_JS.contains("gamepadconnected"));
        assert!(PLAY_JS.contains("connectedPads"));
        assert!(PLAY_HTML.contains("id=\"pad-state\""));
        assert!(PLAY_HTML.contains("手柄 1 → 1P"));
        // The detail dialog shows the intro text, not just "已上传".
        assert!(INDEX_HTML.contains("id=\"romIntroBody\""));
        assert!(APP_JS.contains("function loadRomIntro"));
        assert!(APP_CSS.contains(".rom-intro-body"));
        // A lost keyup must never leave a direction held down.
        assert!(PLAY_JS.contains("releaseAllInputs"));
        assert!(PLAY_JS.contains("forwardKeyToGame"));
        assert!(PLAY_JS.contains("pointercancel"));
        // The bundle must stay self-contained: no CDN fallbacks.
        for needle in ["emulatorjs cdn", "http://", "https://"] {
            assert!(
                !PLAY_JS.contains(needle),
                "play.js references {needle}"
            );
        }
        assert!(PLAY_EMULATOR_JS.len() > 100_000, "the emulator bundle is missing");
        assert!(PLAY_MGBA_DATA.len() > 500_000, "the mGBA core data is missing");
        assert!(PLAY_GAMBATTE_DATA.len() > 500_000, "the Gambatte core data is missing");
        assert!(PLAY_FCEUMM_DATA.len() > 500_000, "the FCEUmm core data is missing");
        // Core choice follows the platform in Games/<机种>/…
        assert!(PLAY_JS.contains("'GBA' ? 'mgba'"));
        assert!(PLAY_JS.contains("FC"));
        assert!(PLAY_JS.contains("'nes'"));
    }

    #[test]
    fn the_play_page_loads_the_same_i18n_dictionary() {
        for needle in ["function loadI18n(", "function applyI18n(", "'/api/i18n'"] {
            assert!(PLAY_JS.contains(needle), "play.js is missing {needle}");
        }
        let mut keys: Vec<&str> = Vec::new();
        for attr in ["data-i18n", "data-i18n-title"] {
            let needle = format!("{attr}=\"");
            let mut rest = PLAY_HTML;
            while let Some(at) = rest.find(&needle) {
                rest = &rest[at + needle.len()..];
                let Some(end) = rest.find('"') else { break };
                keys.push(&rest[..end]);
            }
        }
        let mut rest = PLAY_JS;
        while let Some(at) = rest.find("t('play.") {
            rest = &rest[at + 3..];
            let Some(end) = rest.find('\'') else { break };
            keys.push(&rest[..end]);
        }
        assert!(keys.len() > 20, "only {} play keys", keys.len());
        for key in keys {
            for lang in slot_i18n::Language::ALL {
                assert!(
                    slot_i18n::t_opt(lang, key).is_some(),
                    "missing {key} for {}",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn play_urls_are_served_from_the_binary() {
        let page = route("/play");
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        assert!(String::from_utf8_lossy(&page.body).contains("在浏览器游玩"));

        let core = route("/play/data/cores/mgba-legacy-wasm.data");
        assert_eq!(core.status, 200);
        assert_eq!(core.content_type, "application/octet-stream");
        assert_eq!(core.body.len(), PLAY_MGBA_DATA.len());

        let gb_core = route("/play/data/cores/gambatte-legacy-wasm.data");
        assert_eq!(gb_core.status, 200);
        assert_eq!(gb_core.body.len(), PLAY_GAMBATTE_DATA.len());

        let fc_core = route("/play/data/cores/fceumm-legacy-wasm.data");
        assert_eq!(fc_core.status, 200);
        assert_eq!(fc_core.body.len(), PLAY_FCEUMM_DATA.len());

        let locale = route("/play/data/localization/zh-CN.json");
        assert_eq!(locale.status, 200);

        let missing = route("/play/data/nope.js");
        assert_eq!(missing.status, 404);
    }

    #[test]
    fn the_game_list_is_not_rescanned_for_every_cover() {
        // The cover handler resolves Labels/… directly; a regression would put
        // `find(shared, request)` (a full library scan) back in it.
        let roms = include_str!("roms.rs");
        let cover = roms
            .split("pub(super) fn cover(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn cover_put(").next())
            .expect("the cover handler is missing");
        assert!(
            !cover.contains("find(shared"),
            "cover() scans the whole library again"
        );
        assert!(
            cover.contains("cart_meta::read"),
            "cover() no longer reads the metadata row"
        );
    }

    #[test]
    fn backdrops_use_the_file_browser_view_endpoint() {
        assert!(
            APP_JS.contains("image.src = '/api/files/view?path=' + encodePath(row.path)"),
            "the backdrop preview bypassed /api/file, which only serves States/Saves"
        );
    }

    #[test]
    fn a_battery_only_save_hides_the_state_upload_choice() {
        assert!(INDEX_HTML.contains("id=\"saveUploadState\""));
        assert!(
            APP_JS.contains("stateUpload.hidden = !hasStateFolder"),
            "the state upload choice is still offered for an empty emulator"
        );
    }

    #[test]
    fn collection_chunks_follow_the_configured_upload_limit() {
        assert!(
            APP_JS.contains("Math.min(8 * 1024 * 1024, MAX_UPLOAD_BYTES)"),
            "a collection chunk can exceed a lowered upload limit"
        );
    }

    #[test]
    fn the_game_dialog_offers_browser_play() {
        assert!(INDEX_HTML.contains("id=\"romPlayWeb\""));
        assert!(APP_JS.contains("function playInBrowser"));
        assert!(APP_JS.contains("/play?rom="));
    }

    #[test]
    fn index_references_the_embedded_assets() {
        let page = index_html();
        let version = asset_version();
        assert!(page.contains(&format!("href=\"/app.css?v={version}\"")));
        assert!(page.contains(&format!("src=\"/app.js?v={version}\"")));
        assert!(!page.contains("__SLOT_ASSET_VERSION__"));
        assert!(INDEX_HTML.contains("/icon.svg"));
        assert!(INDEX_HTML.contains("lang=\"zh-CN\""));
        assert!(INDEX_HTML.contains("viewport"));
        // No third-party resources: everything must be same-origin. Outbound
        // `<a>` links are plain navigation and load nothing until clicked.
        for needle in ["//cdn", "googleapis", "unpkg", "jsdelivr", "fonts."] {
            assert!(
                !INDEX_HTML.contains(needle),
                "index.html references {needle}"
            );
        }
        assert!(
            !INDEX_HTML.contains("src=\"http"),
            "index.html loads a remote script"
        );
        let remote_resource_href = INDEX_HTML.match_indices("href=\"http").any(|(at, _)| {
            let tag_start = INDEX_HTML[..at].rfind('<').unwrap_or(0);
            !INDEX_HTML[tag_start..].starts_with("<a ")
        });
        assert!(
            !remote_resource_href,
            "index.html loads a remote resource"
        );
        // Play-time overview card (task-7) is wired to app.js via this id.
        assert!(INDEX_HTML.contains("id=\"ovPlaytime\""));
        // System upgrade upload (the actual install is device-side only).
        assert!(INDEX_HTML.contains("id=\"upgradeFile\""));
        assert!(INDEX_HTML.contains("id=\"upgradeUpload\""));
        assert!(INDEX_HTML.contains("id=\"upgradeStatus\""));
        // Cloud sync: the low-frequency options (CA / insecure / keep_remote /
        // clear password) stay collapsed behind the advanced-settings toggle,
        // so the normal form only shows name / type / URL / root / credentials.
        assert!(INDEX_HTML.contains("id=\"toggleAdvanced\""));
        assert!(INDEX_HTML.contains("id=\"advancedFields\""));
        assert!(APP_JS.contains("function setAdvanced"));
        assert!(APP_JS.contains("web.sync.advancedHide"));
        // Deleting a sync method asks for confirmation; the active method may
        // switch under the user, and the list is only saved on "保存设置".
        assert!(APP_JS.contains("web.sync.deleteConfirm"));
        // The upload reports progress: a bar the script fills while the bytes
        // go out, then the verify shimmer once they are in.
        assert!(INDEX_HTML.contains("id=\"upgradeProgress\""));
        assert!(INDEX_HTML.contains("id=\"upgradeProgressBar\""));
        assert!(APP_JS.contains("/api/log/level"));
        assert!(INDEX_HTML.contains("id=\"logLevel\""));
        assert!(INDEX_HTML.contains("id=\"saveLogLevel\""));
        assert!(INDEX_HTML.contains("id=\"logLevelStatus\""));
        assert!(APP_JS.contains("logLevelStatus"));
        // Log export: one button that downloads Logs/ plus its crash records.
        assert!(INDEX_HTML.contains("id=\"exportLogs\""));
        assert!(INDEX_HTML.contains("id=\"exportLogsStatus\""));
        assert!(APP_JS.contains("/api/logs/export"));
        // Batch delete: a toolbar button, one picker dialog with its own filter
        // and search, and a second dialog that lists what will go.
        for needle in [
            "id=\"bulkDelete\"",
            "id=\"bulkDeleteDialog\"",
            "id=\"bulkDeletePlatform\"",
            "id=\"bulkDeleteSearch\"",
            "id=\"bulkDeleteList\"",
            "id=\"bulkDeleteConfirmDialog\"",
            "id=\"bulkDeleteDo\"",
        ] {
            assert!(INDEX_HTML.contains(needle), "the batch delete markup lost {needle}");
        }
        assert!(APP_JS.contains("/api/roms/delete"));
        assert!(APP_JS.contains("function openBulkDeleteConfirm"));
        assert!(APP_CSS.contains(".bulk-delete-search"));

        // The add-game dialog has to offer the arcade machines as well: their
        // sets are plain ZIPs that live in Games/Arcade and Games/NeoGeo.
        for platform in ["Arcade", "NeoGeo"] {
            assert!(
                INDEX_HTML.contains(&format!("value=\"{platform}\""))
                    && APP_JS.contains(&format!("{platform}: {{ accept: '.zip'")),
                "the add-game dialog does not offer {platform}"
            );
        }

        // Log cleanup sits beside the export, before the long service-log view.
        assert!(INDEX_HTML.contains("id=\"clearLogs\""));
        assert!(INDEX_HTML.contains("id=\"clearLogsStatus\""));
        assert!(APP_JS.contains("/api/logs/clear"));
        assert!(
            INDEX_HTML.find("id=\"exportLogs\"").unwrap()
                < INDEX_HTML.find("id=\"clearLogs\"").unwrap(),
            "log cleanup should follow the export button"
        );
        // Users look for the one-click export before the long service-log view.
        assert!(
            INDEX_HTML.find("id=\"exportLogs\"").unwrap()
                < INDEX_HTML.find("id=\"syncLog\"").unwrap(),
            "log export should precede the service log"
        );
        assert!(
            INDEX_HTML.find("id=\"clearLogs\"").unwrap()
                < INDEX_HTML.find("id=\"syncLog\"").unwrap(),
            "log cleanup should precede the service log"
        );
        assert!(INDEX_HTML.contains("id=\"upgradeProgressText\""));
        for id in [
            "uploadProgressOverlay",
            "uploadProgressTitle",
            "uploadProgressFile",
            "uploadProgressBar",
            "uploadProgressText",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(APP_JS.contains("beginUpload"));
        assert!(APP_JS.contains("endUpload"));
        assert!(APP_JS.contains("uploadWithProgress"));
        assert!(APP_CSS.contains(".upload-overlay"));
        assert!(APP_JS.contains("xhr.upload.onprogress"));
        assert!(APP_CSS.contains(".upload-progress-bar"));
        assert!(APP_JS.contains("/api/upgrade"));
        assert!(!APP_JS.contains("/api/upgrade/apply"));

        // ROM library and its two edit dialogs.
        assert!(INDEX_HTML.contains("data-tab=\"roms\""));
        assert!(INDEX_HTML.contains("data-page=\"roms\""));
        assert!(INDEX_HTML.contains("data-tab=\"files\""));
        assert!(INDEX_HTML.contains("data-page=\"files\""));
        for id in [
            "fileBreadcrumb",
            "fileHint",
            "fileList",
            "fileUpload",
            "fileUploadInput",
            "fileNewFolder",
            "filePreviewDialog",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(APP_JS.contains("/api/files"));
        assert!(APP_JS.contains("function bindFileBrowser"));
        assert!(APP_JS.contains("web.files.hintDeveloper"));
        // Directory search/sort and the folder picker that replaced the old
        // "type the destination path" prompt.
        for id in [
            "fileSearch",
            "fileSort",
            "fileMoveDialog",
            "fileMoveTitle",
            "fileMoveSource",
            "fileMoveBreadcrumb",
            "fileMoveUp",
            "fileMoveNewFolder",
            "fileMoveSummary",
            "fileMoveList",
            "fileMoveConfirm",
            "fileMoveCancel",
            "fileMoveHint",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(APP_JS.contains("function loadMoveDir"));
        assert!(APP_JS.contains("function confirmMove"));
        assert!(APP_JS.contains("function createMoveFolder"));
        assert!(APP_JS.contains("function copyPlainText"));
        assert!(APP_JS.contains("moveIsInvalid"));
        for id in [
            "fileActionDialog",
            "fileActionTitle",
            "fileActionSource",
            "fileActionClose",
            "fileActionOpen",
            "fileActionPreview",
            "fileActionDownload",
            "fileActionCopy",
            "fileActionRename",
            "fileActionMove",
            "fileActionDelete",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(APP_JS.contains("function openFileAction"));
        assert!(APP_JS.contains("function runFileAction"));
        assert!(APP_JS.contains("data-file-menu"));
        assert!(APP_JS.contains("pack-files"));
        for id in ["refreshSaves", "savesSearch", "savesSort", "savesSummary"] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(APP_JS.contains("function filteredSaves"));
        assert!(APP_JS.contains("function saveActivity"));
        for id in [
            "romList",
            "romsSummary",
            "refreshRoms",
            "romDialog",
            "romReplaceCover",
            "romReplaceRom",
            "coverDialog",
            "coverCanvas",
            "coverSave",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(INDEX_HTML.contains("data-tab=\"settings\""));
        assert!(INDEX_HTML.contains("data-page=\"settings\""));
        for id in [
            "webSettingsForm",
            "webUploadMb",
            "saveWebSettings",
            "resetWebSettings",
            "webSettingsStatus",
            "webClockNow",
            "webClockZone",
            "syncWebClock",
            "webAutoTime",
            "webForceTimeField",
            "webForceTime",
            "settingsSound",
            "webBgmCard",
            "webBgmEnabled",
            "webBgmMode",
            "webBgmVolume",
            "webBgmSave",
            "webBgmInput",
            "webBgmTracks",
            "webBgmPlayer",
            "aboutSlot",
            "aboutLinkSlot",
            "aboutPaperPlane",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(APP_JS.contains("/api/settings"));
        assert!(INDEX_HTML.contains("id=\"webFastRomCache\""));
        assert!(APP_JS.contains("fastrom_cache"));
        // The version row reports the bundled LinkSave sync engine.
        assert!(INDEX_HTML.contains("<span>LinkSave</span><b id=\"aboutLinkSlot\">"));
        assert!(!INDEX_HTML.contains("<span>linkSlot CLI</span>"));
        assert!(APP_JS.contains("'LinkSave ' + (status.linkslot"));
        // Web About page carries the same author / thanks credits as the
        // handheld About screen, including the project link and build stamp.
        assert!(INDEX_HTML.contains("id=\"aboutAuthorCard\""));
        assert!(INDEX_HTML.contains("data-i18n=\"web.about.authorFreeUse\""));
        assert!(INDEX_HTML.contains("data-i18n=\"web.about.authorThanksList\""));
        assert!(INDEX_HTML.contains("href=\"https://github.com/luguiyi/linkslot\""));
        for credit in [
            "@bilibili 泡面loading",
            "@Bilibili 仲冬临沧的十一月",
            "@bilibili CrazySix",
            "@QQ 林中一滴水",
            "@QQ 无聊的乌贼",
        ] {
            assert!(INDEX_HTML.contains(credit), "Web About is missing {credit}");
        }
        for id in ["aboutAuthorVersion", "aboutAuthorDevice", "aboutAuthorBuild"] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
            assert!(APP_JS.contains(id), "app.js does not update {id}");
        }
        assert!(APP_JS.contains("status.build"));
        assert!(INDEX_HTML.contains(
            "<a class=\"mono small\" href=\"https://github.com/luguiyi/LinkSave\" target=\"_blank\" rel=\"noopener noreferrer\">"
        ));
        assert!(APP_JS.contains("/api/clock"));
        assert!(APP_JS.contains("function loadClock"));
        assert!(APP_JS.contains("function syncWebClock"));
        assert!(APP_JS.contains("function updateClockControls"));
        assert!(APP_JS.contains("auto_sync_time"));
        assert!(APP_JS.contains("function loadBgm"));
        assert!(APP_JS.contains("function uploadBgmFiles"));
        assert!(APP_JS.contains("/api/bgm/upload"));
        assert!(APP_JS.contains("'sound'"));
        assert!(APP_JS.contains("status.paperplane_build"));
        assert!(APP_JS.contains("web.about.paperplaneUnknown"));
        assert!(APP_JS.contains("function upgradeUploadCap"));
        assert!(APP_JS.contains("upgradeUploadCap()"));
        assert!(APP_JS.contains("upgrade_max_mb"));
        assert!(INDEX_HTML.contains("web.about.upgradeLimitHint"));
        assert!(APP_JS.contains("function refreshClockIfVisible"));
        assert!(APP_JS.contains("loadWebSettings"));
        assert!(APP_JS.contains("bindSettings"));
        assert!(APP_JS.contains("useUploadLimit"));
        assert!(INDEX_HTML.contains("id=\"storageList\""));
        assert!(INDEX_HTML.contains("id=\"addStorage\""));
        assert!(INDEX_HTML.contains("id=\"wdName\""));
        assert!(APP_JS.contains("active_storage"));
        assert!(APP_JS.contains("storageList"));
        assert!(APP_JS.contains("/api/sync/config"));
        // Mod management page: list, detail dialog and the compact docs card
        // that links to the standalone reference page.
        assert!(INDEX_HTML.contains("data-tab=\"mods\""));
        assert!(INDEX_HTML.contains("data-tab=\"mods\" data-i18n=\"web.nav.mods\">插件列表</a>"));
        assert!(INDEX_HTML.contains("data-page=\"mods\""));
        for id in [
            "modsRuntimeBanner",
            "refreshMods",
            "modImport",
            "modExport",
            "modImportFile",
            "modsSummary",
            "modList",
            "modDetailDialog",
            "modDetailTitle",
            "modDetailId",
            "modDetailVersion",
            "modDetailAuthor",
            "modDetailStatus",
            "openModUi",
            "uninstallMod",
            "modReadme",
            "closeModDetail",
            "modUiDialog",
            "modUiTitle",
            "modUiHint",
            "modUiFrame",
            "modUiStatus",
            "closeModUi",
            "modsDocsCard",
        ] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        assert!(MOD_DOCS_HTML.contains("API 速查"));
        assert!(MOD_DOCS_HTML.contains("插件开发文档"));
        assert!(MOD_DOCS_HTML.contains("LinkSlotMod"));
        assert!(MOD_DOCS_HTML.contains("复制 AI 提示词"));
        for id in ["doc-ai", "mod-ai-prompt", "mod-api-quick", "doc-web", "doc-limits"] {
            assert!(
                MOD_DOCS_HTML.contains(&format!("id=\"{id}\"")),
                "mod docs is missing {id}"
            );
        }
        assert!(MOD_DOCS_JS.contains("function bindCopy"));
        assert!(MOD_DOCS_JS.contains("function bindToc"));
        assert!(MOD_DOCS_JS.contains("navigator.clipboard"));
        assert!(MOD_DOCS_JS.contains("/api/status"));
        assert!(APP_JS.contains("boot_delay_minutes"));
        assert!(APP_JS.contains("action_id: action.id"));
        assert!(MOD_DOCS_HTML.contains("after_boot"));
        assert!(MOD_DOCS_HTML.contains("boot_delay_minutes"));
        assert!(INDEX_HTML.contains("sandbox=\"allow-scripts allow-forms\""));
        assert!(MOD_DOCS_HTML.contains("X-Slot-Web") || APP_JS.contains("X-Slot-Web"));
    }

    #[test]
    fn the_mod_docs_page_is_served_from_the_binary() {
        assert!(MOD_DOCS_HTML.contains("/mod-docs/app.js"));
        assert!(MOD_DOCS_HTML.contains("/mod-docs/app.css"));
        assert!(MOD_DOCS_HTML.contains("href=\"/#mods\""));
        assert!(MOD_DOCS_HTML.contains("id=\"docsZh\""));
        assert!(MOD_DOCS_HTML.contains("{{version}}"));
        assert!(MOD_DOCS_JS.contains("data-doc-version"));
        let page = route("/mod-docs");
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        let script = route("/mod-docs/app.js");
        assert_eq!(script.status, 200);
        assert_eq!(script.content_type, "application/javascript; charset=utf-8");
        let style = route("/mod-docs/app.css");
        assert_eq!(style.status, 200);
        assert_eq!(style.content_type, "text/css; charset=utf-8");
    }

    #[test]
    fn the_app_docs_page_is_served_from_the_binary() {
        assert!(APP_DOCS_HTML.contains("/app-docs/app.css"));
        assert!(APP_DOCS_HTML.contains("href=\"/apps\""));
        assert!(APP_DOCS_HTML.contains("应用卡带开发与配置指南"));
        assert!(APP_DOCS_HTML.contains("doc-section app-doc-body"));
        assert!(APP_DOCS_HTML.contains("docs-toc"));
        assert!(APP_DOCS_HTML.contains("app-docs/guide.md"));
        assert!(!APP_DOCS_HTML.contains("{{DOC_TOC}}"));
        assert!(!APP_DOCS_HTML.contains("{{DOC_BODY}}"));
        assert!(!APP_DOCS_HTML.contains("{{VERSION}}"));
        for needle in [
            "app.json",
            "config_page",
            "LinkSlotApp.files.read",
            "LinkSlotApp.files.write",
            "SLOT_APP_CTL",
            "first_frame",
            "app_file_max_mb",
            "encoding: 'base64'",
        ] {
            assert!(
                APP_DOCS_HTML.contains(needle),
                "app docs page is missing {needle}"
            );
        }
        assert!(APP_DOCS_MD.contains("# linkSlot OS 应用卡带开发与配置指南"));
        assert!(APP_DOCS_MD.contains("LinkSlotApp.files.list"));
        assert!(APP_DOCS_CSS.contains("@import url(\"/mod-docs/app.css\")"));

        let page = route("/app-docs");
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        assert_eq!(route("/app-docs/").status, 200);
        let style = route("/app-docs/app.css");
        assert_eq!(style.status, 200);
        assert_eq!(style.content_type, "text/css; charset=utf-8");
        let markdown = route("/app-docs/guide.md");
        assert_eq!(markdown.status, 200);
        assert_eq!(markdown.content_type, "text/markdown; charset=utf-8");
        assert_eq!(markdown.body, APP_DOCS_MD.as_bytes());
        assert!(markdown.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("content-disposition")
                && value.contains("linkslot-app-dev-guide.md")
        }));
    }

    #[test]
    fn app_js_uses_the_required_write_header() {
        assert!(APP_JS.contains("X-Slot-Web"));
        assert!(APP_JS.contains("/api/status"));
        assert!(APP_JS.contains("/api/saves"));
        assert!(APP_JS.contains("/api/file"));
        assert!(APP_JS.contains("/api/sync"));
        assert!(APP_JS.contains("/api/network"));
        assert!(APP_JS.contains("/api/roms"));
        assert!(APP_JS.contains("/api/rom/cover"));
        assert!(APP_JS.contains("/api/rom/color"));
        assert!(APP_JS.contains("/api/rom?rom="));
        assert!(APP_JS.contains("function loadRoms"));
        assert!(APP_JS.contains("function saveCover"));
        // The tile and the detail dialog must request the same cover URL, so a
        // cached tile image is reused and a failed second request cannot leave
        // the dialog with an empty cover box.
        assert!(APP_JS.contains("function romCoverUrl"));
        assert!(APP_JS.contains("image.src = romCoverUrl(game)"));
        assert!(!APP_JS.contains("cacheBust(game.cover)"));
        assert!(APP_JS.contains("function saveRomColor"));
        // Play time (task-7): formatter + both API fields consumed.
        assert!(APP_JS.contains("function fmtDuration"));
        assert!(APP_JS.contains("playtime_seconds"));
        assert!(APP_JS.contains("playtime_total_seconds"));
        assert!(APP_JS.contains("ovPlaytime"));
        assert!(APP_JS.contains("unit-playtime"));
        // Lua script page: every documented endpoint is wired, and the page
        // keeps the same apiWrite/X-Slot-Web write path as the other cards.
        for endpoint in [
            "/api/mods",
            "/api/mods/item",
            "/api/mods/toggle",
            "/api/mods/check",
            "/api/mods/uninstall",
            "/api/mods/action",
            "/api/mods/action/toggle",
            "/api/mods/action/delete",
            "/api/mods/files",
            "/api/mods/file",
        ] {
            assert!(APP_JS.contains(endpoint), "app.js is missing {endpoint}");
        }
        for function in [
            "function loadMods",
            "function deleteSave",
            "function openModDetail",
            "function fillModDetail",
            "function loadModDetailViews",
            "function openModUi",
            "function closeModUi",
            "function handleModUiMessage",
            "function dispatchModUiRequest",
            "function uninstallMod",
            "function exportMods",
            "function importMods",
            "function buildStoreZip",
            "function readZipEntries",
        ] {
            assert!(APP_JS.contains(function), "app.js is missing {function}");
        }
        assert!(APP_JS.contains("data-mod-toggle"));
        assert!(APP_JS.contains("modUiFrame"));
        assert!(APP_JS.contains("/mod-ui/"));
        assert!(APP_JS.contains("modVersionProblem"));
        assert!(APP_JS.contains("modDetailVersion"));
        assert!(APP_JS.contains("files.write"));
        assert!(APP_JS.contains("actions.save"));
        assert!(APP_JS.contains("data-action=\"delete-save\""));
        assert!(APP_JS.contains("/api/saves/delete"));
        assert!(APP_JS.contains("linkSlot.mods.zip"));
        assert!(APP_JS.contains("manifest.json"));
        assert!(APP_JS.contains("runtime_hint"));
        assert!(APP_JS.contains("web.mods.runtime_missing"));
        assert!(APP_JS.contains("locale: i18n.lang"));
        // The new cards reuse the existing table/form styles plus a few
        // mods-specific classes for the compatibility rows and Lua editor.
        assert!(APP_CSS.contains(".mods-toolbar"));
        assert!(APP_CSS.contains(".mod-ui-dialog"));
        assert!(APP_CSS.contains(".mod-error"));
        assert!(APP_CSS.contains(".mod-dialog"));
        assert!(APP_CSS.contains("textarea"));
    }

    #[test]
    fn front_creation_entries_are_grouped() {
        for id in [
            "frontAddMore",
            "frontAddDialog",
            "frontAddClose",
            "frontQuickUpload",
            "frontAdd",
            "frontNew",
            "frontImport",
            "frontQuickBatch",
            "frontCardDialog",
            "frontCardClose",
            "frontCardCopy",
            "frontCardExport",
            "frontCardDelete",
            "frontModelRow",
        ] {
            assert_eq!(
                INDEX_HTML.matches(&format!("id=\"{id}\"")).count(),
                1,
                "{id} should appear exactly once in index.html"
            );
        }
        // Uploading a custom sticker is the primary path; the other entries
        // (including "use the current cover") live behind More ways.
        assert!(
            INDEX_HTML.find("id=\"frontQuickUpload\"").unwrap()
                < INDEX_HTML.find("id=\"frontAddMore\"").unwrap(),
            "uploading a sticker should be the primary quick action"
        );
        assert!(INDEX_HTML.contains("class=\"front-add-row\""));
        for function in [
            "function openFrontAddDialog",
            "function closeFrontAddDialog",
            "function openFrontCardDialog",
            "function closeFrontCardDialog",
            "function runFrontCardAction",
        ] {
            assert!(APP_JS.contains(function), "app.js is missing {function}");
        }
    }

    #[test]
    fn front_thumbnails_use_fresh_urls_after_a_save() {
        // Saving an existing project rewrites the PNG under the same face id.
        // Chromium's in-memory image cache can keep serving the old picture for
        // that URL despite `no-store`, so every rebuilt card must use a fresh URL.
        assert!(APP_JS.contains("function frontImageUrl(url)"));
        assert!(APP_JS.contains("state.frontImageSeq = (state.frontImageSeq || 0) + 1"));
        assert!(APP_JS.contains(
            "defaultImage.src = frontImageUrl('/api/rom/front/default?rom=' + encodePath(game.rom))"
        ));
        assert!(APP_JS.contains("image.src = frontImageUrl(face.url)"));
        assert!(!APP_JS.contains("image.src = face.url;"));
    }

    #[test]
    fn cancelling_add_game_aborts_the_active_upload_and_skips_the_queue() {
        assert!(APP_JS.contains("addGameBatch: null,"));
        assert!(APP_JS.contains("function cancelAddGameBatch()"));
        assert!(APP_JS.contains("var batch = { cancelled: false };"));
        assert!(APP_JS.contains("state.addGameBatch = batch;"));
        assert!(APP_JS.contains("xhr.abort();"));
        // A cancelled batch must not count the aborted request as a failure or
        // start the next queued file.
        assert!(APP_JS.contains("if (batch.cancelled) return;"));
        assert!(APP_JS.contains("function closeAddGame() {\n    cancelAddGameBatch();"));
        assert!(APP_JS.contains("closeAddGame();\n      });\n    }\n    var addPlatform"));
        assert!(APP_JS.contains("web.addGame.cancelledPartial"));
        // The add-game dialog has its own inline progress row; finishing or
        // cancelling must not only hide the first [data-upload] in the document.
        assert!(APP_JS.contains("function hideUploadRows()"));
        assert!(APP_JS.contains("var rows = document.querySelectorAll('[data-upload]');"));
        assert!(!APP_JS.contains("var row = document.querySelector('[data-upload]');"));
    }

    #[test]
    fn mod_permissions_offer_a_grant_all_shortcut() {
        assert!(INDEX_HTML.contains("id=\"grantDeclaredPermissions\""));
        assert!(INDEX_HTML.contains("data-i18n=\"web.mod.grantAll\""));
        assert!(APP_JS.contains("function grantDeclaredPermissions"));
        assert!(APP_JS.contains("querySelectorAll('[data-mod-capability]')"));
        assert!(
            INDEX_HTML.find("id=\"grantDeclaredPermissions\"").unwrap()
                < INDEX_HTML.find("id=\"saveModPermissions\"").unwrap(),
            "grant-all should sit next to the save button"
        );
    }

    #[test]
    fn the_cheat_panel_can_upload_a_file() {
        assert!(INDEX_HTML.contains("id=\"romCheatUpload\""));
        assert!(INDEX_HTML.contains("id=\"romCheatFile\""));
        assert!(INDEX_HTML.contains("data-i18n=\"web.rom.uploadCheat\""));
        assert!(APP_JS.contains("function uploadRomCheat"));
        assert!(APP_JS.contains("/api/rom/cheat/upload"));
        assert!(APP_JS.contains("web.rom.uploading_cheat"));
    }

    #[test]
    fn the_game_detail_shows_unlocked_achievement_icons() {
        for id in ["romAchievements", "romAchCount", "romAchIcons"] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        for function in [
            "function loadRomAchievements",
            "function renderRomAchievements",
            "function clearRomAchievements",
        ] {
            assert!(APP_JS.contains(function), "app.js is missing {function}");
        }
        assert!(APP_JS.contains("/api/achievements/game"));
        assert!(APP_JS.contains("rom-ach-icon"));
        assert!(APP_CSS.contains(".rom-ach-icons"));
    }

    #[test]
    fn the_game_detail_shows_the_content_hash() {
        for id in ["romDialogSha256", "romCopySha256"] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "index.html is missing {id}"
            );
        }
        for function in ["function renderRomSha256", "function copyRomSha256"] {
            assert!(APP_JS.contains(function), "app.js is missing {function}");
        }
        assert!(APP_JS.contains("/api/rom/sha256"));
        assert!(INDEX_HTML.contains("data-i18n=\"web.rom.sha256\""));
    }

    #[test]
    fn search_fields_share_one_styled_component() {
        assert_eq!(
            INDEX_HTML
                .matches("class=\"search-field rom-search\"")
                .count(),
            6,
            "every search box should use the shared field wrapper"
        );
        assert_eq!(INDEX_HTML.matches("class=\"search-clear\"").count(), 6);
        for id in ["romSearch", "achGameFilter", "savesSearch", "shotsSearch", "fileSearch", "savePickSearch"] {
            assert!(
                INDEX_HTML.contains(&format!("id=\"{id}\"")),
                "search input {id} is missing"
            );
        }
        assert!(APP_JS.contains("function bindSearchFields"));
        assert!(APP_JS.contains("querySelectorAll('.search-field')"));
        assert!(APP_CSS.contains(".search-field:focus-within"));
        assert!(APP_CSS.contains(":placeholder-shown + .search-clear"));
    }

    #[test]
    fn routes_have_content_types() {
        assert_eq!(route("/").content_type, "text/html; charset=utf-8");
        assert_eq!(route("/app.css").content_type, "text/css; charset=utf-8");
        assert_eq!(
            route("/app.js").content_type,
            "application/javascript; charset=utf-8"
        );
        assert_eq!(route("/icon.svg").content_type, "image/svg+xml");
        assert_eq!(route("/nope").status, 404);
        assert_eq!(route("/").status, 200);
    }

    #[test]
    fn mod_zip_import_and_export_keep_the_action_ui() {
        assert!(
            APP_JS.contains("ui: action.ui || undefined"),
            "the mod importer drops the action's cloud-chip declaration"
        );
        assert!(
            APP_JS.contains("ui: detail.ui || undefined"),
            "the mod exporter drops the action's cloud-chip declaration"
        );
        assert!(
            APP_JS.contains("capabilities: action.capabilities"),
            "the mod importer drops the action's capability declarations"
        );
        assert!(
            APP_JS.contains("/^sync-pcb-[a-z0-9-]+\\.png$/"),
            "the mod importer must keep mod-owned cloud-save QFP artwork"
        );
    }
}

#[cfg(all(test, not(feature = "external-assets")))]
mod toast_layer_tests {
    use super::APP_JS;

    /// 模态弹窗在浏览器的顶层（top layer）里，普通元素的 z-index 压不过它：
    /// 提示必须跟着弹窗进顶层，否则用户要先关掉弹窗才看得到"上传超限"。
    #[test]
    fn the_toast_moves_into_the_open_dialog() {
        assert!(
            APP_JS.contains("function toastHost()"),
            "提示没有跟着弹窗进顶层"
        );
        assert!(
            APP_JS.contains("document.querySelectorAll('dialog[open]')"),
            "提示没有去找当前打开的弹窗"
        );
        assert!(
            APP_JS.contains("host.appendChild(element)"),
            "提示节点没有被挪进顶层"
        );
    }
}
