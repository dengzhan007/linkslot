//! Card-backed Web assets for the H700 device build.
//!
//! Only fixed build-time routes are accepted; the request path never becomes a
//! filesystem path.  Files are read when the phone/PC requests them, well after
//! linkSlot's boot and first frame.

use std::path::Path;

use crate::web::assets::asset_version;
use crate::web::http::Response;

const CACHE_CONTROL: &str = "no-store";
const CORE_CACHE_CONTROL: &str = "private, max-age=86400";
const INDEX_PLACEHOLDER: &[u8] = b"__SLOT_ASSET_VERSION__";

struct WebAsset {
    relative: &'static str,
    content_type: &'static str,
    core_cache: bool,
}

fn lookup(path: &str) -> Option<WebAsset> {
    let (relative, content_type, core_cache) = match path {
        "/" | "/index.html" => ("static/index.html", "text/html; charset=utf-8", false),
        "/app.css" => ("static/app.css", "text/css; charset=utf-8", false),
        "/app.js" => (
            "static/app.js",
            "application/javascript; charset=utf-8",
            false,
        ),
        "/icon.svg" | "/favicon.svg" | "/favicon.ico" => {
            ("static/icon.svg", "image/svg+xml", false)
        }
        "/play" | "/play/" | "/play/index.html" => {
            ("play_page/play.html", "text/html; charset=utf-8", false)
        }
        "/play/app.css" => ("play_page/play.css", "text/css; charset=utf-8", false),
        "/play/app.js" => (
            "play_page/play.js",
            "application/javascript; charset=utf-8",
            false,
        ),
        "/play/data/loader.js" => (
            "play_data/loader.js",
            "application/javascript; charset=utf-8",
            false,
        ),
        "/play/data/emulator.min.js" => (
            "play_data/emulator.min.js",
            "application/javascript; charset=utf-8",
            false,
        ),
        "/play/data/emulator.min.css" => (
            "play_data/emulator.min.css",
            "text/css; charset=utf-8",
            false,
        ),
        "/play/data/version.json" => (
            "play_data/version.json",
            "application/json; charset=utf-8",
            false,
        ),
        "/play/data/localization/zh-CN.json" => (
            "play_data/localization/zh-CN.json",
            "application/json; charset=utf-8",
            false,
        ),
        "/play/data/compression/extract7z.js" => (
            "play_data/compression/extract7z.js",
            "application/javascript; charset=utf-8",
            false,
        ),
        "/play/data/compression/extractzip.js" => (
            "play_data/compression/extractzip.js",
            "application/javascript; charset=utf-8",
            false,
        ),
        "/play/data/cores/mgba-legacy-wasm.data" => (
            "play_data/cores/mgba-legacy-wasm.data",
            "application/octet-stream",
            true,
        ),
        "/play/data/cores/gambatte-legacy-wasm.data" => (
            "play_data/cores/gambatte-legacy-wasm.data",
            "application/octet-stream",
            true,
        ),
        "/play/data/cores/fceumm-legacy-wasm.data" => (
            "play_data/cores/fceumm-legacy-wasm.data",
            "application/octet-stream",
            true,
        ),
        _ => return None,
    };
    Some(WebAsset {
        relative,
        content_type,
        core_cache,
    })
}

fn replace_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len() + replacement.len());
    let mut rest = haystack;
    while let Some(at) = rest
        .windows(needle.len())
        .position(|window| window == needle)
    {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(replacement);
        rest = &rest[at + needle.len()..];
    }
    out.extend_from_slice(rest);
    out
}

pub(super) fn route(root: &Path, path: &str) -> Response {
    let Some(asset) = lookup(path) else {
        // /mod-docs stays embedded: it contains build-generated documentation
        // and is not on the boot path either way.
        if matches!(path, "/mod-docs" | "/mod-docs/" | "/mod-docs/index.html") {
            return Response::new(
                200,
                "text/html; charset=utf-8",
                super::MOD_DOCS_HTML.as_bytes().to_vec(),
            )
            .with_header("Cache-Control", CACHE_CONTROL);
        }
        if matches!(path, "/app-docs" | "/app-docs/" | "/app-docs/index.html") {
            return Response::new(
                200,
                "text/html; charset=utf-8",
                super::APP_DOCS_HTML.as_bytes().to_vec(),
            )
            .with_header("Cache-Control", CACHE_CONTROL);
        }
        return match path {
            "/mod-docs/app.css" => Response::new(
                200,
                "text/css; charset=utf-8",
                super::MOD_DOCS_CSS.as_bytes().to_vec(),
            ),
            "/mod-docs/app.js" => Response::new(
                200,
                "application/javascript; charset=utf-8",
                super::MOD_DOCS_JS.as_bytes().to_vec(),
            ),
            "/app-docs/app.css" => Response::new(
                200,
                "text/css; charset=utf-8",
                super::APP_DOCS_CSS.as_bytes().to_vec(),
            ),
            "/app-docs/guide.md" => Response::new(
                200,
                "text/markdown; charset=utf-8",
                super::APP_DOCS_MD.as_bytes().to_vec(),
            )
            .with_header(
                "Content-Disposition",
                crate::web::http::content_disposition("attachment", "linkslot-app-dev-guide.md"),
            ),
            _ => Response::text(404, "text/plain; charset=utf-8", "页面不存在"),
        }
        .with_header("Cache-Control", CACHE_CONTROL);
    };
    let file = root.join("System/linkSlot/assets/web").join(asset.relative);
    let mut body = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!(
                "slot-web: 外置 Web 资源缺失或不可读 {}: {error}",
                file.display()
            );
            return Response::text(
                503,
                "text/plain; charset=utf-8",
                "Web 资源缺失，请重新复制完整的 linkSlot 卡包",
            )
            .with_header("Cache-Control", CACHE_CONTROL);
        }
    };
    if asset.relative == "static/index.html" {
        body = replace_bytes(&body, INDEX_PLACEHOLDER, asset_version().as_bytes());
    }
    let cache = if asset.core_cache {
        CORE_CACHE_CONTROL
    } else {
        CACHE_CONTROL
    };
    Response::new(200, asset.content_type, body).with_header("Cache-Control", cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_are_a_fixed_whitelist() {
        assert_eq!(lookup("/app.js").unwrap().relative, "static/app.js");
        assert_eq!(
            lookup("/play/data/cores/mgba-legacy-wasm.data")
                .unwrap()
                .relative,
            "play_data/cores/mgba-legacy-wasm.data"
        );
        assert!(lookup("/../version.json").is_none());
        assert!(lookup("/play/data/nope.js").is_none());
    }

    #[test]
    fn index_rewrite_handles_adjacent_placeholders() {
        let input = b"a__SLOT_ASSET_VERSION__b__SLOT_ASSET_VERSION__c";
        assert_eq!(
            replace_bytes(input, INDEX_PLACEHOLDER, b"abc"),
            b"aabcbabcc".to_vec()
        );
    }

    #[test]
    fn routes_read_the_card_once_requested_and_report_missing_files() {
        let card = tempfile::tempdir().unwrap();
        let web = card.path().join("System/linkSlot/assets/web");
        std::fs::create_dir_all(web.join("static")).unwrap();
        std::fs::write(
            web.join("static/index.html"),
            b"<meta content=\"__SLOT_ASSET_VERSION__\">",
        )
        .unwrap();
        let page = route(card.path(), "/");
        assert_eq!(page.status, 200);
        let html = String::from_utf8(page.body).unwrap();
        assert!(html.contains(&format!("content=\"{}\"", asset_version())));
        assert!(!html.contains("__SLOT_ASSET_VERSION__"));
        assert!(page
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("cache-control")
                && value == CACHE_CONTROL));

        let missing = route(card.path(), "/app.js");
        assert_eq!(missing.status, 503);
        assert_eq!(
            route(card.path(), "/../System/linkSlot/bin/linkslot").status,
            404
        );
    }

    #[test]
    fn every_device_web_route_maps_to_its_shipped_file() {
        let routes = [
            ("/", "static/index.html"),
            ("/app.css", "static/app.css"),
            ("/app.js", "static/app.js"),
            ("/icon.svg", "static/icon.svg"),
            ("/play", "play_page/play.html"),
            ("/play/app.css", "play_page/play.css"),
            ("/play/app.js", "play_page/play.js"),
            ("/play/data/loader.js", "play_data/loader.js"),
            ("/play/data/emulator.min.js", "play_data/emulator.min.js"),
            ("/play/data/emulator.min.css", "play_data/emulator.min.css"),
            ("/play/data/version.json", "play_data/version.json"),
            (
                "/play/data/localization/zh-CN.json",
                "play_data/localization/zh-CN.json",
            ),
            (
                "/play/data/compression/extract7z.js",
                "play_data/compression/extract7z.js",
            ),
            (
                "/play/data/compression/extractzip.js",
                "play_data/compression/extractzip.js",
            ),
            (
                "/play/data/cores/mgba-legacy-wasm.data",
                "play_data/cores/mgba-legacy-wasm.data",
            ),
            (
                "/play/data/cores/gambatte-legacy-wasm.data",
                "play_data/cores/gambatte-legacy-wasm.data",
            ),
            (
                "/play/data/cores/fceumm-legacy-wasm.data",
                "play_data/cores/fceumm-legacy-wasm.data",
            ),
        ];
        let card = tempfile::tempdir().unwrap();
        let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/web");
        let card_root = card.path().join("System/linkSlot/assets/web");
        for (_, relative) in routes {
            let source = source_root.join(relative);
            let target = card_root.join(relative);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::copy(&source, &target).unwrap();
        }
        for (url, relative) in routes {
            let asset = lookup(url).unwrap();
            assert_eq!(asset.relative, relative);
            let response = route(card.path(), url);
            assert_eq!(response.status, 200, "{url}");
            assert_eq!(response.content_type, asset.content_type, "{url}");
            let source = std::fs::read(source_root.join(relative)).unwrap();
            if relative == "static/index.html" {
                let expected =
                    replace_bytes(&source, INDEX_PLACEHOLDER, asset_version().as_bytes());
                assert_eq!(response.body, expected, "{url}");
            } else {
                assert_eq!(response.body, source, "{url}");
            }
            let cache = if asset.core_cache {
                CORE_CACHE_CONTROL
            } else {
                CACHE_CONTROL
            };
            assert!(response
                .headers
                .iter()
                .any(|(name, value)| name.eq_ignore_ascii_case("cache-control") && value == cache));
        }
        for (url, _) in [
            ("/mod-docs", ""),
            ("/mod-docs/app.css", ""),
            ("/mod-docs/app.js", ""),
            ("/app-docs", ""),
            ("/app-docs/", ""),
            ("/app-docs/app.css", ""),
            ("/app-docs/guide.md", ""),
        ] {
            assert_eq!(route(card.path(), url).status, 200, "{url}");
        }
        let guide = route(card.path(), "/app-docs/guide.md");
        assert!(guide.body.starts_with(b"# linkSlot OS"));
        assert!(guide
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("content-disposition")
                && value.contains("linkslot-app-dev-guide.md")));
    }
}
