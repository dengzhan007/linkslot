//! W4 runtime-SVG inventory: deterministic call-site pixel baselines.
//!
//! Every face rendered through the runtime resvg/usvg/tiny-skia stack has a
//! stable FNV-1a 64 fingerprint here, covering all SVG templates and the
//! variant axes that make them dynamic (board platform/shell colour, picker
//! frame geometry, canvas width, language).  This is the baseline any
//! build-time preraster replacement must match byte-for-byte (or within an
//! explicitly documented tolerance), and the evidence for the W4 decision.
//!
//! Re-bless: `SVG_GOLDEN_BLESS=1 cargo test -p slot-ui --test svg_inventory`

use std::path::Path;

use slot_store::{Cart, Core, Outline, Platform, ShellChoice, ShellFinish};
use slot_ui::{
    board_face, cart_shadow, chip_face_for, gb_cart_shadow, gb_silhouette, gbc_picker, labelled_cart_face,
    link_art, selection_caret_face, silhouette, socket_face, with_canvas, Canvas, CartFace, GbShell,
    Language, CART_H, CART_W, DEFAULT_SHELL, GB_CART_H, GB_CART_W,
};

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn face_line(name: &str, face: &CartFace) -> String {
    format!(
        "{name}\t{}x{}\tbytes={}\t{:016x}",
        face.w,
        face.h,
        face.rgba.len(),
        fnv1a(&face.rgba)
    )
}

fn cart(platform: Platform, shell: Option<ShellChoice>) -> Cart {
    Cart {
        platform,
        stem: "Pokemon - Emerald Version".into(),
        rom: format!("Games/{}/Pokemon.gba", platform.dir_name()).into(),
        label: None,
        title: "POKEMON EMER".into(),
        code: "BPEE".into(),
        shell,
        model: Default::default(),
        front: None,
    }
}

fn all_platforms() -> [Platform; 9] {
    [
        Platform::Gba,
        Platform::Gb,
        Platform::Gbc,
        Platform::Fc,
        Platform::Sfc,
        Platform::Md,
        Platform::Arcade,
        Platform::Neogeo,
        Platform::Ons,
    ]
}

fn manifest() -> Vec<String> {
    let mut out = Vec::new();

    // Silhouette masks (cart.svg, gb_cart.svg, gbc_cart.svg via rasterise_svg).
    for (name, rhs) in [
        ("silhouette.gba", silhouette(CART_W, CART_H)),
        (
            "silhouette.gb.notched",
            gb_silhouette(GbShell::Notched, GB_CART_W, GB_CART_H),
        ),
        (
            "silhouette.gb.rounded",
            gb_silhouette(GbShell::Rounded, GB_CART_W, GB_CART_H),
        ),
        ("shadow.gba", cart_shadow().rgba),
        ("shadow.gb.notched", gb_cart_shadow(GbShell::Notched).rgba),
        ("shadow.gb.rounded", gb_cart_shadow(GbShell::Rounded).rgba),
    ] {
        out.push(format!("{name}\tbytes={}\t{:016x}", rhs.len(), fnv1a(&rhs)));
    }

    // board_face: five board_*.svg templates, every platform, plus two
    // arbitrary RGB shell colours on GBA to exercise the free-colour axis.
    for platform in all_platforms() {
        let face = board_face(&cart(platform, None));
        out.push(face_line(&format!("board.default.{platform:?}"), &face));
    }
    for (key, colour) in [
        ("custom-123456", [0x12u8, 0x34, 0x56]),
        ("custom-ff00ff", [0xff, 0x00, 0xff]),
        ("custom-000000", [0x00, 0x00, 0x00]),
    ] {
        let face = board_face(&cart(
            Platform::Gba,
            Some(ShellChoice {
                outline: Outline::Auto,
                colour,
                finish: ShellFinish::Solid,
            }),
        ));
        out.push(face_line(&format!("board.gba.{key}"), &face));
    }

    // socket_face (socket.svg) and chip_face_for (chip*.svg): platform/x chip axis.
    for core in [Core::Mgba, Core::Gpsp, Core::Arqgba] {
        let face = socket_face(core);
        out.push(face_line(&format!("socket.{core:?}"), &face));
    }
    for platform in all_platforms() {
        for (key, core) in [("none", None), ("mgba", Some(Core::Mgba))] {
            let face = chip_face_for(platform, core);
            out.push(face_line(&format!("chip.{platform:?}.{key}"), &face));
        }
    }

    // gbc_picker generated SVG frames + static caret; FC/MD pass constant
    // geometry (selection_frame_face_for).
    for (name, face) in [
        ("picker.frame.gbc", gbc_picker::selection_frame_face()),
        ("picker.frame.fc", gbc_picker::selection_frame_face_for(168.0, 74.0, 2.1)),
        ("picker.frame.md", gbc_picker::selection_frame_face_for(112.0, 92.0, 2.0)),
        ("picker.caret.gbc", gbc_picker::selection_caret_face()),
        ("picker.caret.gba", selection_caret_face()),
    ] {
        out.push(face_line(name, &face));
    }

    // Cart detail masks are exercised through labelled_cart_face (they are
    // internal to silhouette.rs and use cart_detail*/gb*_detail SVGs).
    for (name, platform, gb_shell) in [
        ("cart.detail.gba", Platform::Gba, None),
        ("cart.detail.fc", Platform::Fc, None),
        ("cart.detail.gb.notched", Platform::Gb, Some(GbShell::Notched)),
        ("cart.detail.gb.rounded", Platform::Gb, Some(GbShell::Rounded)),
    ] {
        let face = labelled_cart_face(platform, gb_shell, DEFAULT_SHELL, "POKEMON EMER");
        out.push(face_line(name, &face));
    }

    // link_art: nine static SVGs, generated shapes/arcs/arrows/clicks, adapter
    // text by language, and port width by canvas (640 vs 720).
    for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
        for lang in Language::ALL {
            let tag = format!("{lang:?}.{}", canvas.w());
            with_canvas(canvas, || {
                let a = link_art(lang);
                let faces: [(&str, &CartFace); 17] = [
                    ("port", &a.port),
                    ("plug_host", &a.plug_host),
                    ("plug_join", &a.plug_join),
                    ("adapter", &a.adapter),
                    ("router", &a.router),
                    ("hotspot_host", &a.hotspot_host),
                    ("hotspot_join", &a.hotspot_join),
                    ("wifi_host", &a.wifi_host),
                    ("wifi_join", &a.wifi_join),
                    ("wifi_line_host", &a.wifi_line_host),
                    ("wifi_line_join", &a.wifi_line_join),
                    ("ring_cyan", &a.ring_cyan),
                    ("ring_amber", &a.ring_amber),
                    ("dot_cyan", &a.dot_cyan),
                    ("dot_amber", &a.dot_amber),
                    ("check", &a.check),
                    ("clicks", &a.clicks),
                ];
                for (name, face) in faces {
                    out.push(face_line(&format!("link.{tag}.{name}"), face));
                }
                for (i, face) in a.hotspot_arcs_cyan.iter().enumerate() {
                    out.push(face_line(&format!("link.{tag}.arcs_cyan.{i}"), face));
                }
                for (i, face) in a.hotspot_arcs_amber.iter().enumerate() {
                    out.push(face_line(&format!("link.{tag}.arcs_amber.{i}"), face));
                }
                for (i, face) in a.hotspot_arcs_amber_solid.iter().enumerate() {
                    out.push(face_line(&format!("link.{tag}.arcs_amber_solid.{i}"), face));
                }
                for (i, face) in a.arcs_right.iter().enumerate() {
                    out.push(face_line(&format!("link.{tag}.arcs_right.{i}"), face));
                }
                for (i, face) in a.arcs_left.iter().enumerate() {
                    out.push(face_line(&format!("link.{tag}.arcs_left.{i}"), face));
                }
                out.push(face_line(&format!("link.{tag}.arrow_left"), &a.arrow_left));
                out.push(face_line(&format!("link.{tag}.arrow_right"), &a.arrow_right));
            });
        }
    }

    out
}

#[test]
fn svg_call_site_pixels_match_the_inventory_baseline() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/svg_faces.txt");
    let seen = manifest().join("\n") + "\n";
    if std::env::var_os("SVG_GOLDEN_BLESS").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        std::fs::write(&golden, &seen).unwrap();
        eprintln!("blessed {} lines -> {}", seen.lines().count(), golden.display());
        return;
    }
    let want = std::fs::read_to_string(&golden).unwrap_or_else(|e| {
        panic!("missing SVG baseline {}: {e}", golden.display());
    });
    if seen != want {
        let seen_lines: Vec<&str> = seen.lines().collect();
        let want_lines: Vec<&str> = want.lines().collect();
        for i in 0..seen_lines.len().max(want_lines.len()) {
            if seen_lines.get(i) != want_lines.get(i) {
                panic!(
                    "SVG inventory drifted at line {}:\n  want: {:?}\n  seen: {:?}",
                    i + 1,
                    want_lines.get(i),
                    seen_lines.get(i)
                );
            }
        }
        panic!("SVG inventory differs in line count");
    }
}
